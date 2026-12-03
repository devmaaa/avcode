//! The first message is saved at its working folder and parent.

use std::io;

use avcode_events::{DriverSpec, ModelChoice, PermissionMode, ThreadId};
use gpui_kit::SharedString;
use serde::{Deserialize, Serialize};

use super::{DraftFile, MAX_DRAFT_BYTES, recovery};

const PREFIX: &str = "\0first:";

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Place(pub(super) String);

impl Place {
    pub(crate) fn new(folder: Option<&str>, parent: Option<&ThreadId>) -> Self {
        // Encode the length so an arbitrary folder cannot collide with another
        // folder and parent. The leading NUL reserves the key from thread ids.
        let parent = parent.map_or("", |id| id.0.as_str());
        let folder = folder.unwrap_or_default();
        Self(format!("{PREFIX}{}:{folder}{parent}", folder.len()))
    }

    pub(super) fn split(key: &str) -> Option<(&str, &str)> {
        let (length, place) = key.strip_prefix(PREFIX)?.split_once(':')?;
        place.split_at_checked(length.parse().ok()?)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Settings {
    pub(crate) driver: Option<DriverSpec>,
    pub(crate) choice: ModelChoice,
    pub(crate) mode: PermissionMode,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Start {
    #[default]
    Ready,
    Starting(ThreadId),
    NotSent,
}

impl Start {
    fn ready(&self) -> bool {
        *self == Self::Ready
    }
}

#[derive(Serialize, Deserialize)]
struct Record {
    #[serde(flatten)]
    settings: Settings,
    #[serde(default, skip_serializing_if = "Start::ready")]
    start: Start,
}

pub(crate) struct First<'a> {
    pub(crate) text: &'a str,
    pub(crate) settings: Settings,
    pub(crate) start: Start,
}

impl DraftFile {
    pub(crate) fn first(&self, place: &Place) -> Option<First<'_>> {
        decode(self.read(&place.0))
    }

    pub(crate) fn set_first(&mut self, place: &Place, text: &str, settings: Settings) {
        if !self.first_locked(place)
            && let Some(record) = encode(text, settings, Start::Ready)
        {
            self.write([(place.0.clone(), record)]);
        }
    }

    pub(crate) fn first_locked(&self, place: &Place) -> bool {
        self.first(place)
            .is_some_and(|first| matches!(first.start, Start::Starting(_)))
    }

    pub(crate) fn move_first(&mut self, from: &Place, to: &Place) -> bool {
        if from == to {
            return true;
        }
        let Some(row) = self.drafts.get(&from.0).cloned() else {
            return true;
        };
        if self.first_locked(from) || !self.read(&to.0).is_empty() {
            return false;
        }
        self.write([(from.0.clone(), "".into()), (to.0.clone(), row)]);
        true
    }

    /// Records that the first message at `place` is about to start
    /// `thread`. The engine must not receive the command until this revision
    /// is durable: the window saves it in the background and then calls
    /// [`Self::start_saved`].
    pub(crate) fn mark_start(&mut self, place: &Place, thread: ThreadId) -> io::Result<()> {
        if self.unreadable() || self.first_locked(place) {
            return Err(io::Error::other("the first draft is not ready"));
        }
        let Some(first) = self.first(place) else {
            return Err(io::Error::other("the first draft is missing"));
        };
        let Some(row) = encode(first.text, first.settings, Start::Starting(thread.clone())) else {
            return Err(io::Error::other("could not record the first draft's start"));
        };
        self.write([(place.0.clone(), row)]);
        // Until its save answers, a thread list must not settle it.
        self.in_flight = Some(thread);
        Ok(())
    }

    /// The save after [`Self::mark_start`] finished (`saved`) or failed or
    /// ran out of time. True: the start is durable and may be sent. Else
    /// the first message is ready to send again.
    pub(crate) fn start_saved(&mut self, place: &Place, thread: &ThreadId, saved: bool) -> bool {
        let marked = self.first(place).is_some_and(
            |first| matches!(&first.start, Start::Starting(recorded) if recorded == thread),
        );
        if saved && marked {
            return true;
        }
        if self.in_flight.as_ref() == Some(thread) {
            self.in_flight = None;
        }
        self.settle_start(place, thread, false);
        false
    }

    /// [`Self::mark_start`] and its save in one call, for the tests.
    #[cfg(test)]
    pub(crate) fn record_start(&mut self, place: &Place, thread: &ThreadId) -> io::Result<()> {
        self.mark_start(place, thread.clone())?;
        let saved = self.flush();
        self.start_saved(place, thread, saved.is_ok());
        saved.map(drop)
    }

    pub(crate) fn finish_start(&mut self, place: &Place, thread: &ThreadId) {
        if self.in_flight.as_ref() == Some(thread) {
            self.in_flight = None;
        }
        self.settle_start(place, thread, true);
    }

    pub(crate) fn reject_start(&mut self, place: &Place) {
        if let Some(thread) = self.in_flight.take() {
            self.settle_start(place, &thread, false);
        }
    }

    pub(crate) fn reconcile_starts(&mut self, exists: impl Fn(&ThreadId) -> bool) {
        let edits: Vec<_> = self
            .drafts
            .range(PREFIX.to_owned()..)
            .take_while(|(key, _)| key.starts_with(PREFIX))
            .chain(recovery::rows(&self.drafts).filter(|(key, _)| {
                recovery::source_key(key).is_some_and(|source| source.starts_with(PREFIX))
            }))
            .filter_map(|(key, row)| {
                let first = decode(row)?;
                let Start::Starting(thread) = &first.start else {
                    return None;
                };
                let created = exists(thread);
                if !created && self.in_flight.as_ref() == Some(thread) {
                    return None;
                }
                settled(first, created).map(|row| (key.clone(), row))
            })
            .collect();
        self.write(edits);
    }

    fn settle_start(&mut self, place: &Place, thread: &ThreadId, created: bool) {
        if let Some(first) = self.first(place)
            && matches!(&first.start, Start::Starting(recorded) if recorded == thread)
            && let Some(row) = settled(first, created)
        {
            self.write([(place.0.clone(), row)]);
        }
    }

    pub(crate) fn recover_first(&mut self, key: &str, place: &Place, settings: Settings) -> bool {
        if !self.read(&place.0).is_empty() {
            return false;
        }
        let Some(draft) = self.recovery(key) else {
            return false;
        };
        let Some(record) = encode(draft.text, draft.settings.unwrap_or(settings), Start::Ready)
        else {
            return false;
        };
        self.write([(key.into(), "".into()), (place.0.clone(), record)]);
        true
    }
}

fn settled(first: First<'_>, created: bool) -> Option<SharedString> {
    if created {
        // The engine committed the opener in the transaction that created
        // the thread. A composer draft would offer the same message again.
        Some("".into())
    } else {
        encode(first.text, first.settings, Start::NotSent)
    }
}

pub(super) fn decode(row: &str) -> Option<First<'_>> {
    let (record, text) = row.split_once('\n')?;
    let Record { settings, start } = serde_json::from_str(record).ok()?;
    Some(First {
        text,
        settings,
        start,
    })
}

fn encode(text: &str, settings: Settings, start: Start) -> Option<SharedString> {
    if text.len() > MAX_DRAFT_BYTES {
        return None;
    }
    if text.is_empty() {
        return Some("".into());
    }
    match serde_json::to_string(&Record { settings, start }) {
        Ok(settings) => Some(format!("{settings}\n{text}").into()),
        Err(error) => {
            log::warn!("Could not encode first draft settings: {error}");
            None
        }
    }
}
