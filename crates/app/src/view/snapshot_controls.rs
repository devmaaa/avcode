//! Workspace access used by the off-screen scenes.

use super::WorkspaceView;
use crate::thread_index::ThreadRow;
use crate::thread_tab::ThreadTab;
use avcode_events::{Command, ThreadId};
use gpui_kit::Focusable as _;

#[path = "snapshot_controls/decisions.rs"]
mod decisions;

mod stress;
mod writes;

impl WorkspaceView {
    pub(crate) fn active_tab(&self) -> Option<&ThreadTab> {
        self.active_index().map(|index| &self.tabs[index])
    }

    pub(crate) fn thread_rows(&self) -> Option<&[ThreadRow]> {
        self.shell
            .loaded
            .then_some(self.shell.rows.threads.as_slice())
    }

    pub(crate) fn saved_thread(&self, id: &ThreadId) -> bool {
        self.summary(id).is_some()
    }

    pub(crate) fn sidebar_idle(&self) -> bool {
        self.pending_list.is_none() && self.shell.loaded
    }

    pub(crate) fn snapshot_cursor(&self) -> Option<usize> {
        self.shell
            .cursor
            .as_ref()
            .and_then(|cursor| self.shell.cursor_index(cursor))
    }

    /// Waits for the preferences writer, off the window's thread in the
    /// app; checks block on it before reading the file.
    pub(crate) fn snapshot_flush_preferences(&self) -> std::io::Result<()> {
        self.shell
            .preferences
            .ask_flush()
            .and_then(crate::answer::Answer::wait)
            .unwrap_or(Ok(()))
    }

    pub(crate) fn set_snapshot_pref(
        &mut self,
        change: crate::preferences::Change,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        self.change_preference(change, window, cx);
    }

    pub(crate) fn snapshot_draft_value(&self, cx: &gpui_kit::App) -> gpui_kit::SharedString {
        self.draft_input.entity.read(cx).value()
    }

    pub(crate) fn snapshot_editor_value(&self, cx: &gpui_kit::App) -> gpui_kit::SharedString {
        self.input.read(cx).value()
    }

    pub(crate) fn snapshot_open_folder(
        &mut self,
        folder: &str,
        move_current_draft: bool,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        if move_current_draft {
            self.change_first_folder(Some(folder.into()), window, cx);
        } else {
            self.open_in_folder(Some(folder.into()), window, cx);
        }
    }

    pub(crate) fn snapshot_composer_notice(&self) -> Option<gpui_kit::SharedString> {
        self.active_tab().and_then(|tab| self.composer_notice(tab))
    }

    /// Sets the open thread's own composer notice; empty clears it.
    pub(crate) fn snapshot_set_notice(&mut self, notice: &'static str) {
        if let Some(index) = self.active_index() {
            self.tabs[index].notice = (!notice.is_empty()).then(|| notice.into());
        }
    }

    pub(crate) fn snapshot_new_thread_saved(&self) -> &str {
        self.first_message()
    }

    pub(crate) fn snapshot_new_thread_notice(&self) -> Option<&str> {
        self.new_thread.draft.as_ref()?.input_notice.as_deref()
    }

    pub(crate) fn snapshot_draft_focused(
        &self,
        window: &gpui_kit::Window,
        cx: &gpui_kit::App,
    ) -> bool {
        self.draft_input
            .entity
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    }

    pub(crate) fn snapshot_engine_frame_queued(&self) -> bool {
        self.paint_queued
    }

    pub(crate) fn snapshot_attention_count(&self) -> usize {
        self.shell.attention_count
    }

    pub(crate) fn snapshot_sidebar_width(&self) -> Option<u16> {
        self.shell.preferences.value.sidebar_width
    }

    pub(crate) fn new_thread_draft(&self) -> Option<&crate::new_thread::Draft> {
        self.new_thread.draft.as_ref()
    }

    pub(crate) fn unload_active_thread(&mut self) {
        if let Some(id) = self.active.take() {
            self.unload_tab(&id);
        }
    }

    pub(crate) fn replay_for_snapshot_repair(&mut self, thread: ThreadId) -> bool {
        self.send_command(Command::ReplayThread {
            thread,
            after: None,
            page: None,
            request: None,
        })
    }

    pub(crate) fn fail_snapshot_list(
        &mut self,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        let request = self.request_id();
        self.pending_list = Some(request);
        self.apply_batch(
            vec![avcode_events::EngineEvent::CommandRejected {
                thread: None,
                request: Some(request),
                kind: avcode_events::RejectionKind::Storage,
                reason: String::new(),
            }],
            window,
            cx,
        );
    }

    pub(crate) fn snapshot_list_failed(&self) -> bool {
        self.list_failed
    }

    pub(crate) fn snapshot_has_tab(&self, id: &ThreadId) -> bool {
        self.tab_index(id).is_some()
    }

    pub(crate) fn snapshot_tab_count(&self) -> usize {
        self.tabs.len()
    }

    pub(crate) fn open_snapshot_tabs(
        &mut self,
        infos: impl Iterator<Item = avcode_events::ThreadInfo>,
    ) {
        for info in infos {
            self.insert_tab(ThreadTab::new(info, false));
        }
    }

    pub(crate) fn snapshot_composer_focused(
        &self,
        window: &gpui_kit::Window,
        cx: &gpui_kit::App,
    ) -> bool {
        self.input_is_focused(window, cx)
    }

    pub(crate) fn snapshot_rebind(
        &mut self,
        id: &ThreadId,
        path: std::path::PathBuf,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        self.request_rebind(id, path, cx);
    }

    pub(crate) fn mark_snapshot_folder_missing(&mut self, id: &ThreadId) {
        self.folder_rejected(id);
    }

    pub(crate) fn set_snapshot_clock(
        &mut self,
        now_ms: impl Fn() -> u64 + 'static,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        self.start_sidebar_clock(now_ms, cx);
    }
}

impl WorkspaceView {
    pub(crate) fn snapshot_submit_to_stopped_engine(
        &mut self,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        self.engine.shutdown();
        self.send_prompt(window, cx);
    }

    pub(crate) fn snapshot_thread_tab(&self, id: &ThreadId) -> Option<&ThreadTab> {
        self.tab_index(id).map(|index| &self.tabs[index])
    }

    /// Present the open thread as another harness's, for pictures that
    /// match a design whose thread is not a demo. Nothing is sent.
    pub(crate) fn set_snapshot_driver(
        &mut self,
        driver: avcode_events::DriverSpec,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        let placeholder = crate::composer::placeholder(&driver);
        if let Some(index) = self.active_index() {
            self.tabs[index].info.driver = driver;
        }
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
        });
    }
}

impl WorkspaceView {
    /// How many rows the open shelf lists and the highlighted row's id.
    pub(crate) fn snapshot_shelf_highlight(&self) -> (usize, Option<gpui_kit::SharedString>) {
        let Some(open) = self.shown_shelf() else {
            return (0, None);
        };
        let rows = self.shelf_rows(open);
        let id = self
            .dock
            .row
            .and_then(|row| rows.get(row))
            .map(|row| row.id.clone());
        (rows.len(), id)
    }

    /// Gives the open shelf keyboard focus, as a person's Tab into it does.
    pub(crate) fn snapshot_focus_shelf(
        &self,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) {
        self.dock.focus.focus(window, cx);
    }

    /// Gives the harness pill keyboard focus, as a person's Tab to it does.
    pub(crate) fn snapshot_focus_harness_pill(
        &self,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) {
        self.dock.harness_trigger.focus(window, cx);
    }
}

impl WorkspaceView {
    /// The open shelf's row ids, in order.
    pub(crate) fn snapshot_shelf_row_ids(&self) -> Vec<gpui_kit::SharedString> {
        if self.shown_shelf() == Some(crate::composer::dock::shelf::Shelf::Agents) {
            return (0..self.agent_shelf_count())
                .filter_map(|index| self.agent_at(index))
                .map(|id| format!("agent-{}", id.0).into())
                .collect();
        }
        self.shown_shelf()
            .map(|open| {
                self.shelf_rows(open)
                    .into_iter()
                    .map(|row| row.id)
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl WorkspaceView {
    /// The open thread's recorded model choice.
    pub(crate) fn snapshot_pick_model(
        &mut self,
        tab: crate::composer::dock::harness_tab::HarnessTab,
        model: &str,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        // Check the reasoning meter when it follows the chosen model.
        self.dock.row = None;
        self.pick_model(tab, model, cx);
    }

    pub(crate) fn snapshot_model_pick_pending(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|id| self.dock.model_picks.contains_key(id))
    }

    pub(crate) fn snapshot_choice(&self) -> Option<avcode_events::ModelChoice> {
        self.active_tab()
            .and_then(|tab| tab.copy.borrow().models().choice.clone())
    }

    /// The dock's note on the model choice, and whether it tells of a refusal.
    pub(crate) fn snapshot_model_note(&self) -> Option<(String, bool)> {
        self.dock_models().and_then(|place| self.model_note(&place))
    }

    /// The model and level the open thread's control reads.
    pub(crate) fn snapshot_model_control(
        &self,
    ) -> (
        Option<gpui_kit::SharedString>,
        Option<gpui_kit::SharedString>,
    ) {
        self.active_tab().map_or((None, None), |tab| {
            (self.thread_model(tab), self.thread_reasoning(tab))
        })
    }

    /// Send the open thread a choice, as a pick on the shelf does.
    pub(crate) fn snapshot_set_choice(&mut self, choice: avcode_events::ModelChoice) -> bool {
        let Some(thread) = self.active.clone() else {
            return false;
        };
        let request = self.request_id();
        self.send_command(Command::SetModelChoice {
            thread,
            choice,
            request: Some(request),
        })
    }

    /// Apply engine-wide news as if the engine had sent it, such as a
    /// catalogue a harness reported.
    pub(crate) fn snapshot_engine_event(
        &mut self,
        event: avcode_events::EngineEvent,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        self.apply_batch(vec![event], window, cx);
    }

    /// Whether any catalogue is known yet.
    pub(crate) fn snapshot_has_catalogue(&self, key: &avcode_events::CatalogueKey) -> bool {
        self.catalogues.get(key).is_some()
    }

    /// The meter's level ids, lowest first.
    pub(crate) fn snapshot_levels(&self) -> Vec<String> {
        let rows = self.harness_rows();
        match self.harness_meter(&rows).meter {
            crate::composer::dock::meter::Meter::Levels(levels) => {
                levels.into_iter().map(|level| level.id).collect()
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn snapshot_pins(&self) -> crate::composer::dock::models::Pins {
        self.shell.preferences.value.pinned_models.clone()
    }
}
