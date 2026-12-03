//! Settle outstanding app controls when the engine connection closes.

use avcode_events::{Command, ThreadId};

use super::WorkspaceView;
use crate::new_thread::Edit;

mod queue;
pub(super) use queue::Queue;

impl WorkspaceView {
    pub(super) fn send_command(&mut self, command: Command) -> bool {
        self.send_with_start_id(command, None)
    }

    pub(super) fn send_with_start_id(
        &mut self,
        command: Command,
        start_id: Option<ThreadId>,
    ) -> bool {
        if self.conversation.disconnected {
            return false;
        }
        let shown_page = matches!(&command, Command::ReplayThread { thread, page: Some(_), .. }
            if self.visible_thread_index().is_some_and(|index| self.tabs[index].info.id == *thread));
        let request = command.request_id().unwrap_or_else(|| self.request_id());
        self.commands.push(command, start_id, request);
        if shown_page && let Some(thread) = &self.active {
            self.commands.shown_first(thread);
        }
        self.flush_commands()
    }

    pub(super) fn flush_commands(&mut self) -> bool {
        if self
            .commands
            .flush(|command, start_id| {
                self.engine
                    .send_with_start_id(command.clone(), start_id.cloned())
            })
            .is_err()
        {
            self.engine_stopped();
            return false;
        }
        true
    }

    pub(super) fn check_engine_connection(&mut self) -> bool {
        if self.conversation.disconnected || !self._pump.is_ready() {
            return false;
        }
        self.engine_stopped();
        true
    }

    pub(super) fn engine_stopped(&mut self) {
        self.commands = Queue::default();
        self.shell.deletions.engine_stopped();
        self.conversation.disconnected = true;
        self.dock.model_picks.clear();
        self.pending_list = None;
        self.list_failed = false;
        self.shell.connection_lost();
        self.disconnect_rebind();
        self.loaded_threads.submissions.clear();
        if self.new_thread.pending().is_some() {
            self.new_thread.apply(Edit::Disconnected);
        }
        for tab in &mut self.tabs {
            tab.connection_lost();
            tab.conversation.delegation_commands.disconnect();
        }
    }
}
