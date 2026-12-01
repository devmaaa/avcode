//! Worker output and the per-card state of diff preparation.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;

use avcode_events::Diff as Change;
use gpui_kit::component::diff::{DiffFile, DiffState};
#[cfg(feature = "highlighting")]
use gpui_kit::component::{ActiveTheme as _, highlighter::HighlightTheme};
use gpui_kit::{App, AppContext as _, Context, Entity, Global, SharedString, Task, Window};

use super::context::Gap;
use super::preview::{self, Contents, Preview};

const CACHE_ENTRIES: usize = 12;
const CACHE_BYTES: usize = 48 * 1024 * 1024;

#[derive(Default)]
struct Cache {
    entries: VecDeque<Arc<Prepared>>,
    bytes: usize,
}

impl Global for Cache {}

impl Cache {
    fn get(&mut self, source: &Change, patch_path: &str) -> Option<Arc<Prepared>> {
        let index = self.entries.iter().position(|entry| {
            entry.patch_path.as_ref() == patch_path && *entry.source == *source
        })?;
        let entry = self.entries.remove(index)?;
        self.entries.push_back(entry.clone());
        Some(entry)
    }

    fn insert(&mut self, prepared: Arc<Prepared>) {
        if prepared.cost > CACHE_BYTES || self.get(&prepared.source, &prepared.patch_path).is_some()
        {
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
    pub(crate) source: Arc<Change>,
    pub(crate) patch_path: Arc<str>,
    pub(crate) ready: Option<Ready>,
    _task: Option<Task<()>>,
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
    pub(crate) source: Arc<Change>,
    patch_path: Arc<str>,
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
    pub(crate) fn new(
        source: &Change,
        patch_path: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(prepared) = cx.default_global::<Cache>().get(source, patch_path) {
            return Self {
                source: prepared.source.clone(),
                patch_path: prepared.patch_path.clone(),
                ready: Some(Ready::new(prepared, cx)),
                _task: None,
            };
        }

        // Tool call updates can replace the event's strings in place. The
        // worker owns a snapshot, and a later render can compare exact bytes.
        let source = Arc::new(source.clone());
        let work_source = source.clone();
        let patch_path = Arc::<str>::from(patch_path);
        let work_path = patch_path.clone();
        let worker = cx.background_spawn(async move { Prepared::new(work_source, work_path) });
        let task = cx.spawn_in(window, async move |card, cx| {
            let prepared = Arc::new(worker.await);
            let _ = cx.update(|_, cx| {
                cx.default_global::<Cache>().insert(prepared.clone());
                let _ = card.update(cx, |card, cx| {
                    if Arc::ptr_eq(&card.source, &prepared.source) {
                        card.ready = Some(Ready::new(prepared, cx));
                        cx.notify();
                    }
                });
            });
        });
        Self {
            source,
            patch_path,
            ready: None,
            _task: Some(task),
        }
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
    fn new(source: Arc<Change>, patch_path: Arc<str>) -> Self {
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
            source,
            patch_path,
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

    #[test]
    fn cache_reuses_the_preparation_for_the_same_bytes_and_patch_path() {
        let source = Change {
            operation: None,
            unified_patch: None,
            path: "/workspace/sample.txt".into(),
            old_text: Some("old\n".into()),
            new_text: "new\n".into(),
        };
        let first = Arc::new(Prepared::new(Arc::new(source.clone()), "sample.txt".into()));
        let mut cache = Cache::default();
        cache.insert(first.clone());
        let reopened = cache.get(&source, "sample.txt").unwrap();
        assert!(Arc::ptr_eq(&first, &reopened));
        assert!(cache.get(&source, "workspace/sample.txt").is_none());
        let changed = Change {
            new_text: "now\n".into(),
            ..source
        };
        assert!(cache.get(&changed, "sample.txt").is_none());
    }
}
