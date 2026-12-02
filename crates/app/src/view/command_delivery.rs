//! Settle outstanding app controls when the engine connection closes.

use avcode_events::Command;

use super::WorkspaceView;
use crate::new_thread::Edit;

impl WorkspaceView {
    pub(super) fn send_command(&mut self, command: Command) -> bool {
        if !self.conversation.disconnected && self.engine.send(command).is_ok() {
            return true;
        }
        self.engine_stopped();
        false
    }

    pub(super) fn check_engine_connection(&mut self) -> bool {
        if self.conversation.disconnected || !self._pump.is_ready() {
            return false;
        }
        self.engine_stopped();
        true
    }

    pub(super) fn engine_stopped(&mut self) {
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
