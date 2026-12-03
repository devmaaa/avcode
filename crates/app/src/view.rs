//! The desktop window routes commands and applies engine events to its thread copies.

use std::collections::HashMap;

use avcode_engine::{Engine, EngineEvents};
use avcode_events::{Command, DriverSpec, HarnessSet, RequestId, ThreadId};
use gpui_kit::component::input::TextareaState;
use gpui_kit::*;

use crate::data::PreferenceFile;
use crate::discovery::Discovery;
use crate::new_thread::NewThread;
use crate::thread_tab::ThreadTab;
mod command_delivery;
mod composer_editors;
mod conversation_controls;
mod conversation_events;
mod delegations;
mod discovery;
mod dock;
mod draft_saves;
mod events;
mod keyboard;
mod layout;
pub(crate) use layout::reveal::anchor as reveal_anchor;
mod lifecycle;
mod loaded_threads;
mod mode_control;
mod native_timeline;
pub(crate) mod permissions;
pub(crate) mod questions;
mod quitting;
mod retry;
mod shell;
#[cfg(feature = "snapshots")]
pub(crate) use shell::clock::Wakes;
#[cfg(feature = "snapshots")]
pub(crate) use shell::critical_save::State as CriticalState;
#[path = "sidebar.rs"]
mod sidebar;
#[cfg(feature = "snapshots")]
mod snapshot_controls;
mod start_form;
pub(crate) mod thread_copy;
mod thread_setup;

pub(crate) struct WorkspaceView {
    engine: Engine,
    commands: command_delivery::Queue,
    tabs: Vec<ThreadTab>,
    tab_indices: HashMap<ThreadId, usize>,
    preparing_threads: Vec<ThreadId>,
    loaded_threads: loaded_threads::Loaded,
    shell: shell::Shell,
    pending_list: Option<RequestId>,
    list_failed: bool,
    active: Option<ThreadId>,
    next_request: u64,
    new_thread: NewThread,
    draft_input: thread_setup::DraftInput,
    new_thread_focus: FocusHandle,
    new_thread_cancel_focus: FocusHandle,
    new_thread_submit_focus: FocusHandle,
    new_thread_return_focus: Option<FocusHandle>,
    discovery: Discovery,
    discovery_recheck: crate::discovery::Recheck,
    catalogues: crate::catalogues::Catalogues,
    menu: Option<thread_setup::Menu>,
    checked_harnesses: HarnessSet,
    input: Entity<TextareaState>,
    conversation: conversation_controls::ConversationControls,
    permissions: permissions::Permissions,
    questions: questions::Questions,
    cancel_delegation: Option<delegations::Confirmation>,
    dock: dock::Dock,
    panel: bool,
    paint_queued: bool,
    quit_prompt: Option<Task<()>>,
    /// A quit waiting for the drafts to be saved ([`quitting`]).
    quit_wait: Option<RequestId>,
    _pump: Task<()>,
    _input_subscription: Subscription,
    _keys: Subscription,
    _quit: Subscription,
}

impl WorkspaceView {
    pub(crate) fn new(
        engine: Engine,
        mut events: EngineEvents,
        checked_harnesses: HarnessSet,
        preferences: PreferenceFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::theme::caret_policy(window.is_window_active(), cx);
        let input = Self::new_editor(window, cx);
        let input_subscription = Self::watch_editor(&input, window, cx);

        let target = window.window_handle().window_id();
        let view = cx.weak_entity();
        // A virtual row can leave the focus tree while it has a text selection.
        // Window-level routing keeps the composer reachable in that case.
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() == target {
                let _ = view.update(cx, |this, cx| {
                    this.route_keystroke(&event.keystroke, window, cx);
                });
            }
        });

        // Quitting must not leave a harness working on the person's files with
        // nobody watching, and a quit does not reliably drop this view. The
        // platform's own termination cannot be refused: the drafts get the
        // writer's bound, then what is unsaved goes to the recovery file.
        let quit = cx.on_app_quit(|this, _| {
            this.save_at_shutdown();
            this.engine.shutdown();
            async {}
        });

        let pump = cx.spawn_in(window, async move |this, cx| {
            while let Some(batch) = events.recv_batch().await {
                let updated = cx.update(|window, cx| {
                    this.update(cx, |view, cx| view.apply_batch(batch, window, cx))
                });
                if !matches!(updated, Ok(Ok(()))) {
                    break;
                }
            }
            // The engine closed its events: say so now, not on a clock.
            let _ = this.update(cx, |view, cx| {
                if !view.conversation.disconnected {
                    view.engine_stopped();
                    cx.notify();
                }
            });
        });

        let mut discovery_recheck = crate::discovery::Recheck::default();
        if !checked_harnesses.is_empty() {
            discovery_recheck.started(std::time::Instant::now());
        }
        let kept_copy_notice = engine.kept_upgrade_copy_notice().map(Into::into);
        let mut view = Self {
            engine,
            commands: command_delivery::Queue::default(),
            input,
            conversation: conversation_controls::ConversationControls::new(window, cx),
            permissions: permissions::Permissions::default(),
            questions: questions::Questions::default(),
            cancel_delegation: None,
            dock: dock::Dock::new(cx),
            tabs: Vec::new(),
            tab_indices: HashMap::new(),
            preparing_threads: Vec::new(),
            loaded_threads: loaded_threads::Loaded::default(),
            shell: shell::Shell::new(preferences, cx),
            pending_list: None,
            list_failed: false,
            active: None,
            next_request: 0,
            new_thread: NewThread::default(),
            draft_input: thread_setup::DraftInput::new(window, cx),
            new_thread_focus: cx.focus_handle(),
            new_thread_cancel_focus: cx.focus_handle(),
            new_thread_submit_focus: cx.focus_handle(),
            new_thread_return_focus: None,
            discovery: if !checked_harnesses.is_empty() {
                Discovery::Checking
            } else {
                Discovery::Disabled
            },
            discovery_recheck,
            catalogues: crate::catalogues::Catalogues::default(),
            menu: None,
            checked_harnesses,
            panel: false,
            paint_queued: false,
            quit_prompt: None,
            quit_wait: None,
            _pump: pump,
            _input_subscription: input_subscription,
            _keys: keys,
            _quit: quit,
        };
        view.shell.notice = kept_copy_notice;
        view.refresh_threads();
        let request = view.request_id();
        view.send_command(Command::ListHarnessCatalogues { request });
        view.watch_window(window, cx);
        view
    }

    /// The window's clocks, focus and preference failures, watched for the
    /// life of the window.
    fn watch_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_sidebar_clock(shell::now_ms, cx);
        self.clock_focus(window.is_window_active(), cx);
        self.watch_preference_failures(cx);
        cx.observe_window_activation(window, |this, window, cx| {
            crate::theme::caret_policy(window.is_window_active(), cx);
            this.discovery_window_activation(window.is_window_active(), cx);
            this.clock_focus(window.is_window_active(), cx);
            let was_connected = !this.conversation.disconnected;
            this.mark_active_read(window);
            if was_connected && this.conversation.disconnected {
                cx.notify();
            }
        })
        .detach();
    }

    fn request_id(&mut self) -> RequestId {
        self.next_request += 1;
        RequestId(self.next_request)
    }

    fn refresh_threads(&mut self) {
        if self.pending_list.is_none() {
            let request = self.request_id();
            self.pending_list = Some(request);
            // Deletions waiting for a list take this one, which also
            // replaces any list a lag notice superseded.
            self.shell.deletions.list_asked(request);
            self.send_command(Command::ListThreads {
                request,
                include_archived: true,
            });
        }
    }

    fn can_use(&self, driver: &DriverSpec) -> bool {
        matches!(driver, DriverSpec::Scripted { .. })
            || crate::discovery::harness_for(driver)
                .is_some_and(|kind| self.checked_harnesses.contains(kind))
    }

    pub(crate) fn select_thread(
        &mut self,
        id: &ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .new_thread
            .draft
            .as_ref()
            .is_some_and(crate::new_thread::Draft::busy)
        {
            return;
        }
        self.persist_first_editor(window, cx);
        self.park_draft_preview(window, cx);
        self.try_save_drafts(window, cx);
        self.leave_new_thread();
        self.dismiss_cancel_delegation(cx);
        let index = match self.tab_index(id) {
            Some(index) => {
                if self.tabs[index].replay == crate::thread_tab::Replay::Failed {
                    self.request_history(index, crate::thread_tab::PageKind::Newest);
                    cx.notify();
                }
                index
            }
            None => {
                let Some(index) = self.load_saved_tab(id) else {
                    return;
                };
                index
            }
        };
        // The thread shows whether its working folder is still there.
        self.check_working_folders(true, cx);
        if self.active.as_ref() == Some(id) {
            self.thread_selected(id, cx);
            self.recover_thread(index);
            self.load_waiting_decisions(index);
            self.focus_input(window, cx);
            self.mark_active_read(window);
            cx.notify();
            return;
        }
        self.tabs[index].clear_save_failure();
        self.active = Some(id.clone());
        self.thread_selected(id, cx);
        self.select_editor(index, window, cx);
        self.load_search(index, window, cx);
        self.recover_thread(index);
        self.load_waiting_decisions(index);
        self.restore_reading_position(index);
        self.trim_loaded_threads(id, cx);
        base::TextSelection::clear(window, cx);
        self.mark_active_read(window);
        cx.notify();
    }

    pub(crate) fn toggle_item(&mut self, id: &ThreadId, index: usize, cx: &mut Context<Self>) {
        let Some(tab) = self
            .tab_index(id)
            .and_then(|index| self.tabs.get_mut(index))
        else {
            return;
        };
        let mut expanded = tab.expanded.borrow_mut();
        let open = !expanded.remove(&index);
        if open {
            expanded.insert(index);
            // Keep the clicked disclosure in view if its content fills the viewport.
            tab.list.pause_following_tail();
        }
        let shown = tab.conversation_copy();
        let shown = shown.borrow();
        if let Some(seq) = shown.item_seq(index) {
            tab.conversation.open_items.set(seq, open);
        }
        if let Some(row) = shown.timeline.row(index) {
            tab.list.remeasure_items(row..row + 1);
        }
        cx.notify();
    }

    pub(crate) fn copy_message(&self, id: &ThreadId, index: usize, cx: &mut App) {
        let Some(tab) = self.tab_index(id).map(|index| &self.tabs[index]) else {
            return;
        };
        let shown = tab.conversation_copy();
        let copy = shown.borrow();
        if let Some(text) = copy
            .items()
            .get(index)
            .and_then(crate::thread_markdown::message)
        {
            crate::clipboard::write(cx, ClipboardItem::new_string(text.to_owned()));
        }
    }

    fn focus_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self
            .active_index()
            .and_then(|index| self.tabs[index].native.as_ref())
        {
            open.back.focus(window, cx);
            return;
        }
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn input_is_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    pub(crate) fn uses_acp(&self, id: &ThreadId) -> bool {
        self.tab_index(id)
            .is_some_and(|index| self.tabs[index].info.driver == DriverSpec::Antigravity)
    }

    fn tab_index(&self, id: &ThreadId) -> Option<usize> {
        self.tab_indices.get(id).copied()
    }

    fn load_saved_tab(&mut self, id: &ThreadId) -> Option<usize> {
        let summary = self.summary(id)?;
        let mut tab = ThreadTab::new(summary.info.clone(), false);
        tab.update_waiting(summary);
        tab.draft = self.conversation.drafts.get(id).to_owned().into();
        tab.draft_cursor = self.loaded_threads.draft_cursors.remove(id);
        tab.submission = self
            .loaded_threads
            .submissions
            .remove(id)
            .unwrap_or_default();
        let index = self.insert_tab(tab);
        self.request_history(index, crate::thread_tab::PageKind::Newest);
        Some(index)
    }

    fn insert_tab(&mut self, tab: ThreadTab) -> usize {
        let index = self.tabs.len();
        self.tab_indices.insert(tab.info.id.clone(), index);
        self.tabs.push(tab);
        index
    }

    fn unload_tab(&mut self, id: &ThreadId) {
        if let Some(index) = self.tab_indices.remove(id) {
            self.conversation.editors.take(id);
            if self.conversation.editor_owner.as_ref() == Some(id) {
                self.conversation.editor_owner = None;
            }
            self.tabs.swap_remove(index);
            if let Some(moved) = self.tabs.get(index) {
                self.tab_indices.insert(moved.info.id.clone(), index);
            }
        }
    }

    fn active_index(&self) -> Option<usize> {
        self.active.as_ref().and_then(|id| self.tab_index(id))
    }

    fn summary(&self, id: &ThreadId) -> Option<&avcode_events::ThreadSummary> {
        self.shell.summaries.get(id).map(std::rc::Rc::as_ref)
    }

    fn send_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        if !self.can_send(index) {
            return;
        }
        let tab = &self.tabs[index];
        let text = self.input.read(cx).value();
        match crate::composer::return_key::decide(crate::composer::return_key::State {
            has_text: !text.trim().is_empty(),
            ready: tab.ready(),
            sending: tab.sending(),
            running: tab.running() || tab.stopping(),
        }) {
            crate::composer::return_key::Return::Send => {}
            crate::composer::return_key::Return::Ignore => return,
            crate::composer::return_key::Return::TurnRunning => {
                self.tabs[index].return_while_running = true;
                cx.notify();
                return;
            }
        }
        if self.model_pick_waiting(index, cx) {
            return;
        }
        self.changed_draft(window, cx);
        self.try_save_drafts(window, cx);
        let tab = &self.tabs[index];
        let preview = tab.recall.showing(&text);
        let request = self.request_id();
        if let Some(command) = self.tabs[index].prepare_prompt(text.to_string(), Some(request)) {
            if preview {
                self.tabs[index].submission.keep_draft();
            }
            if self.send_command(command) {
                self.tabs[index].list.set_follow_mode(FollowMode::Tail);
            }
        }
        self.focus_input(window, cx);
        cx.notify();
    }

    /// Whether the thread at `index` may take a new message at all: not on
    /// the New Thread screen, on a harness avcode can use, not archived.
    fn can_send(&self, index: usize) -> bool {
        let tab = &self.tabs[index];
        self.new_thread.draft.is_none()
            && self.can_use(&tab.info.driver)
            && !self
                .summary(&tab.info.id)
                .is_some_and(|thread| thread.archived)
    }

    fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        self.panel = !self.panel;
        cx.notify();
    }
}
