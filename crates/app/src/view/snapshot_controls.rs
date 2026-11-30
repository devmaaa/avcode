//! Workspace access used by the off-screen scenes.

use super::WorkspaceView;
use crate::thread_index::ThreadRow;
use crate::thread_tab::ThreadTab;
use avcode_events::{Command, ThreadId};
use gpui_kit::Focusable as _;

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
}
