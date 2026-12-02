//! The first message is saved at its working folder and parent.

use avcode_events::{DriverSpec, ModelChoice, PermissionMode, ThreadId};
use gpui_kit::SharedString;
use serde::{Deserialize, Serialize};

use super::{DraftFile, MAX_DRAFT_BYTES, legacy};

#[derive(PartialEq, Eq)]
pub(crate) struct Place(String);

impl Place {
    pub(crate) fn new(folder: Option<&str>, parent: Option<&ThreadId>) -> Self {
        // Encode the length so an arbitrary folder cannot collide with another
        // folder and parent. The leading NUL reserves the key from thread ids.
        let parent = parent.map_or("", |id| id.0.as_str());
        let folder = folder.unwrap_or_default();
        Self(format!("\0first:{}:{folder}{parent}", folder.len()))
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Settings {
    pub(crate) driver: Option<DriverSpec>,
    pub(crate) choice: ModelChoice,
    pub(crate) mode: PermissionMode,
}

pub(crate) struct First<'a> {
    pub(crate) text: &'a str,
    pub(crate) settings: Settings,
}

impl DraftFile {
    pub(crate) fn first(&self, place: &Place) -> Option<First<'_>> {
        let (settings, text) = self.read(&place.0).split_once('\n')?;
        Some(First {
            text,
            settings: serde_json::from_str(settings).ok()?,
        })
    }

    pub(crate) fn set_first(&mut self, place: &Place, text: &str, settings: &Settings) {
        if let Some(record) = encode(text, settings) {
            self.write([(place.0.clone(), record)]);
        }
    }

    pub(crate) fn move_first(&mut self, from: &Place, to: &Place) -> bool {
        if from == to {
            return true;
        }
        let Some(row) = self.drafts.get(&from.0).cloned() else {
            return true;
        };
        if !self.read(&to.0).is_empty() {
            return false;
        }
        self.write([(from.0.clone(), "".into()), (to.0.clone(), row)]);
        true
    }

    pub(crate) fn start_first(&mut self, place: &Place, thread: &ThreadId, text: SharedString) {
        self.write([(thread.0.clone(), text), (place.0.clone(), "".into())]);
    }

    pub(crate) fn unplaced_first(&self) -> &str {
        self.read(legacy::FIRST_MESSAGE)
    }

    pub(crate) fn recover_first(&mut self, place: &Place, settings: &Settings) -> bool {
        let text = self.unplaced_first();
        if text.is_empty() || !self.read(&place.0).is_empty() {
            return false;
        }
        let Some(record) = encode(text, settings) else {
            return false;
        };
        self.write([
            (legacy::FIRST_MESSAGE.into(), "".into()),
            (place.0.clone(), record),
        ]);
        true
    }
}

fn encode(text: &str, settings: &Settings) -> Option<SharedString> {
    if text.len() > MAX_DRAFT_BYTES {
        return None;
    }
    if text.is_empty() {
        return Some("".into());
    }
    match serde_json::to_string(settings) {
        Ok(settings) => Some(format!("{settings}\n{text}").into()),
        Err(error) => {
            log::warn!("Could not encode first draft settings: {error}");
            None
        }
    }
}
