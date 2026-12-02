//! Worker output and the per-card state of diff preparation.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;

use avcode_events::{Diff as Change, ThreadId, ToolCallId};
use gpui_kit::component::diff::{DiffFile, DiffState};
#[cfg(feature = "highlighting")]
use gpui_kit::component::{ActiveTheme as _, highlighter::HighlightTheme};
use gpui_kit::{App, AppContext as _, Context, Entity, Global, SharedString, Task, Window};

use super::context::Gap;
use super::handover::Handover;
use super::preview::{self, Contents, Preview};

const CACHE_ENTRIES: usize = 12;
const CACHE_BYTES: usize = 48 * 1024 * 1024;

/// What a prepared diff is known by: one tool content at one revision,
/// drawn against one patch path. Equal keys hold equal text, so finding a
/// preparation never reads the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) thread: ThreadId,
    /// The native subagent whose timeline holds the call, if any.
    pub(crate) native: Option<Arc<str>>,
    pub(crate) tool: ToolCallId,
    /// The diff's place in the tool's content.
    pub(crate) content: usize,
    /// Changes whenever the tool's content is replaced.
    pub(crate) revision: usize,
    pub(crate) patch_path: Arc<str>,
}

#[derive(Default)]
struct Cache {
    entries: VecDeque<Arc<Prepared>>,
    bytes: usize,
}

impl Global for Cache {}

impl Cache {
    fn get(&mut self, key: &Key) -> Option<Arc<Prepared>> {
        let index = self.entries.iter().position(|entry| entry.key == *key)?;
        let entry = self.entries.remove(index)?;
        self.entries.push_back(entry.clone());
        Some(entry)
    }

    fn insert(&mut self, prepared: Arc<Prepared>) {
        if prepared.cost > CACHE_BYTES || self.get(&prepared.key).is_some() {
            return;
        }
        self.bytes += prepared.cost;
        self.entries.push_back(prepared);
        while self.bytes > CACHE_BYTES || self.entries.len() > CACHE_ENTRIES {
            if let Some(entry) = self.entries.pop_front() {
                self.bytes -= entry.cost;
            }
        }
    }
}

pub(crate) struct Card {
    pub(crate) key: Key,
    stage: Stage,
    pub(crate) ready: Option<Ready>,
}

enum Stage {
    /// The source is being copied for the worker, a step per frame.
    Copying(Handover),
    /// The worker prepares it; dropping the task stops it.
    Preparing(#[allow(dead_code)] Task<()>),
    Done,
}

pub(crate) struct Ready {
    pub(crate) prepared: Arc<Prepared>,
    pub(crate) state: Entity<DiffState>,
    pub(crate) context: Option<ContextPage>,
    #[cfg(feature = "highlighting")]
    liquid_theme: Option<Arc<HighlightTheme>>,
}

pub(crate) struct ContextPage {
    pub(crate) range: usize,
    pub(crate) page: usize,
    pub(crate) rows: usize,
    pub(crate) caption: SharedString,
    pub(crate) state: Entity<DiffState>,
}

pub(crate) struct Prepared {
    key: Key,
    pub(crate) source: Arc<Change>,
    files: Vec<DiffFile>,
    cost: usize,
    pub(crate) display_rows: usize,
    pub(crate) contents: Contents,
    pub(crate) patch: SharedString,
    pub(crate) counts: Option<SharedString>,
    pub(crate) notes: Vec<SharedString>,
    pub(crate) sparse: bool,
    pub(crate) gaps: Vec<Gap>,
}

impl Card {
    /// A card for the diff `key` names, ready at once when it was prepared
    /// before. Otherwise nothing of `source` is copied here: [`Self::advance`]
    /// hands it to the worker a bounded step per frame.
    pub(crate) fn new(key: Key, source: &Change, cx: &mut App) -> Self {
        if let Some(prepared) = cx.default_global::<Cache>().get(&key) {
            return Self {
                key,
                ready: Some(Ready::new(prepared, cx)),
                stage: Stage::Done,
            };
        }
        Self {
            key,
            stage: Stage::Copying(Handover::new(source)),
            ready: None,
        }
    }

    /// Copies the next step of `source`, the text the card's key names, and
    /// starts the worker once all of it is copied. Returns whether the card
    /// still needs another frame to finish copying.
    pub(crate) fn advance(
        &mut self,
        source: &Change,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Stage::Copying(handover) = &mut self.stage else {
            return false;
        };
        let Some(copy) = handover.step(source) else {
            return true;
        };
        let key = self.key.clone();
        let worker = cx.background_spawn(async move { Prepared::new(key, Arc::new(copy)) });
        let task = cx.spawn_in(window, async move |card, cx| {
            let prepared = Arc::new(worker.await);
            let _ = cx.update(|_, cx| {
                cx.default_global::<Cache>().insert(prepared.clone());
                let _ = card.update(cx, |card, cx| {
                    if card.key == prepared.key {
                        card.ready = Some(Ready::new(prepared, cx));
                        card.stage = Stage::Done;
                        cx.notify();
                    }
                });
            });
        });
        self.stage = Stage::Preparing(task);
        false
    }
}

impl Ready {
    fn new(prepared: Arc<Prepared>, cx: &mut App) -> Self {
        #[cfg(feature = "highlighting")]
        let liquid_theme = prepared
            .files
            .iter()
            .any(|file| crate::highlight::is_liquid(&file.language()))
            .then(|| cx.theme().highlight_theme.clone());
        let state = cx.new(|cx| {
            let state = DiffState::new(prepared.files.iter().cloned(), cx);
            let state = if prepared.source.unified_patch.is_some() {
                state.with_context_lines(None)
            } else {
                state
            };
            #[cfg(feature = "highlighting")]
            if let Some(theme) = liquid_theme.clone() {
                return state.with_syntax_highlighter(crate::highlight::diff_highlighter(theme));
            }
            state
        });
        Self {
            prepared,
            state,
            context: None,
            #[cfg(feature = "highlighting")]
            liquid_theme,
        }
    }

    pub(crate) fn set_context(&mut self, target: Option<(usize, usize)>, cx: &mut App) {
        self.context = target.and_then(|(range, page)| {
            let before = self.prepared.source.old_text.as_deref()?;
            let (patch, rows, caption) = self.prepared.gaps.get(range)?.page(before, page)?;
            let files = DiffFile::parse(&patch).ok()?;
            let state = cx.new(|cx| DiffState::new(files, cx).with_context_lines(None));
            Some(ContextPage {
                range,
                page,
                rows,
                caption: caption.into(),
                state,
            })
        });
    }

    #[cfg(feature = "highlighting")]
    pub(crate) fn sync_liquid_theme(&mut self, cx: &mut App) {
        let theme = cx.theme().highlight_theme.clone();
        if self
            .liquid_theme
            .as_ref()
            .is_some_and(|previous| !Arc::ptr_eq(previous, &theme))
        {
            self.liquid_theme = Some(theme.clone());
            self.state.update(cx, |state, cx| {
                state.set_syntax_highlighter(crate::highlight::diff_highlighter(theme), cx);
            });
        }
    }
}

impl Prepared {
    fn new(key: Key, source: Arc<Change>) -> Self {
        let patch_path = key.patch_path.clone();
        let preview = match &source.unified_patch {
            Some(patch) => preview::supplied(&patch_path, patch),
            None => preview::prepare(&patch_path, source.old_text.as_deref(), &source.new_text),
        };
        let mut notes = notes(&preview);
        let files = match DiffFile::parse(&preview.display_patch) {
            Ok(files) => files
                .into_iter()
                .map(|file| language(file, &source.path))
                .collect(),
            Err(error) => {
                log::warn!("Generated diff preview could not be parsed: {error}");
                notes.push("Preview unavailable. Copy the diff to see the complete change.".into());
                Vec::new()
            }
        };
        let cost = source.path.len()
            + patch_path.len()
            + source.new_text.len()
            + source.old_text.as_ref().map_or(0, String::len)
            + preview.patch.len()
            + preview.display_patch.len() * 3
            + preview.rows * 256;
        let display_rows = preview.rows
            + if source.unified_patch.is_some() {
                0
            } else {
                ending_rows(&source, &preview)
            };
        Self {
            key,
            source,
            files,
            cost,
            display_rows,
            contents: preview.contents,
            patch: preview.patch.into(),
            counts: preview
                .exact
                .then(|| format!("+{}  −{}", preview.added, preview.removed).into()),
            notes,
            sparse: preview.rows < preview.total_rows,
            gaps: preview.gaps,
        }
    }
}

fn ending_rows(source: &Change, preview: &Preview) -> usize {
    if preview.endings.is_some() {
        return (preview.added + preview.removed).min(8);
    }
    [source.old_text.as_deref(), Some(source.new_text.as_str())]
        .into_iter()
        .flatten()
        .filter(|text| !text.is_empty() && !text.ends_with('\n'))
        .count()
}

fn language(file: DiffFile, path: &str) -> DiffFile {
    match Path::new(path).extension().and_then(|part| part.to_str()) {
        Some(extension) if extension.len() <= 24 && file.language().as_ref() == "text" => {
            file.with_language(extension)
        }
        _ => file,
    }
}

fn notes(preview: &Preview) -> Vec<SharedString> {
    let mut notes = Vec::new();
    if !preview.exact {
        notes.push(
            "Detailed alignment exceeded its work limit. Showing a block replacement.".into(),
        );
    }
    if preview.omitted_changes {
        notes.push(
            "Some changed lines are outside the preview. Copy diff for the complete patch.".into(),
        );
    }
    if preview.clipped_lines {
        notes.push("Long lines are shortened in the preview.".into());
    }
    notes.extend(
        preview
            .endings
            .iter()
            .map(|text| SharedString::from(text.as_str())),
    );
    notes.extend(preview.special_text.map(SharedString::from));
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(revision: usize, patch_path: &str) -> Key {
        Key {
            thread: ThreadId::new("thread"),
            native: None,
            tool: ToolCallId::new("edit"),
            content: 0,
            revision,
            patch_path: patch_path.into(),
        }
    }

    /// The cache answers by key alone: a lookup never reads the diff's text,
    /// so one given other text under the same key still finds the entry.
    #[test]
    fn the_cache_finds_a_preparation_by_its_key_without_reading_the_text() {
        let source = Change {
            operation: None,
            unified_patch: None,
            path: "/workspace/sample.txt".into(),
            old_text: Some("old\n".into()),
            new_text: "new\n".into(),
        };
        let first = Arc::new(Prepared::new(key(3, "sample.txt"), Arc::new(source)));
        let mut cache = Cache::default();
        cache.insert(first.clone());
        let reopened = cache.get(&key(3, "sample.txt")).expect("cached");
        assert!(Arc::ptr_eq(&first, &reopened));
        assert!(cache.get(&key(3, "workspace/sample.txt")).is_none());
        assert!(cache.get(&key(4, "sample.txt")).is_none());
        let other_tool = Key {
            tool: ToolCallId::new("other"),
            ..key(3, "sample.txt")
        };
        assert!(cache.get(&other_tool).is_none());
    }
}
