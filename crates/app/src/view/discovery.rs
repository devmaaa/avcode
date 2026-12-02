//! Routes discovery requests and applies the result to the open form.

use std::path::PathBuf;
use std::time::Instant;

use avcode_events::{Command, DiscoveryResult, Harness};
use gpui_kit::*;

use super::WorkspaceView;
use crate::discovery::Discovery;
use crate::preferences::Change;

impl WorkspaceView {
    pub(super) fn discovery_finished(
        &mut self,
        result: DiscoveryResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let DiscoveryResult::Completed { harnesses, .. } = &result {
            for found in harnesses {
                if let Some(index) = found.harness.index()
                    && found.cleared_pin.is_some()
                    && self.shell.preferences.value.harness_pins[index] == found.cleared_pin
                {
                    self.shell
                        .preference(Change::HarnessPin(found.harness, None));
                }
            }
        }
        self.discovery_recheck.finished();
        self.discovery.apply(result);
        if !self.first_draft_locked()
            && self
                .new_thread
                .discovery_finished(self.discovery.ready_driver())
        {
            self.persist_first_editor(window, cx);
        }
    }

    pub(in crate::view) fn set_harness_pin(
        &mut self,
        harness: Harness,
        executable: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = harness.index() else { return };
        if !self.discovery.can_refresh()
            || self.shell.preferences.value.harness_pins[index] == executable
            || executable.as_ref().is_some_and(|path| !path.is_absolute())
        {
            return;
        }
        if self.send_command(Command::SetHarnessPin {
            harness,
            executable: executable.clone(),
        }) {
            self.shell
                .preference(Change::HarnessPin(harness, executable));
            self.discovery.refresh();
            self.discovery_recheck.started(Instant::now());
            cx.notify();
        }
    }

    /// The Settings button and a person's Check again action both run an explicit check.
    pub(crate) fn check_harnesses_again(&mut self, cx: &mut Context<Self>) {
        self.refresh_discovery(cx);
    }

    pub(in crate::view) fn refresh_discovery(&mut self, cx: &mut Context<Self>) {
        if self.discovery.refresh() {
            if self.send_command(Command::DiscoverHarnesses) {
                self.discovery_recheck.started(Instant::now());
            } else {
                self.discovery = Discovery::Disabled;
            }
            cx.notify();
        }
    }

    pub(super) fn refresh_discovery_automatically(&mut self, cx: &mut Context<Self>) {
        if self.discovery_recheck.automatic_due(Instant::now()) {
            self.refresh_discovery(cx);
        }
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_discovery_draft_folder(&self) -> Option<&std::path::Path> {
        self.new_thread.folder.as_deref()
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_discovery_last_request(&self) -> Option<Instant> {
        self.discovery_recheck.last_request()
    }

    pub(super) fn discovery_window_activation(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.discovery.can_refresh()
            && self.discovery_recheck.after_focus(active, Instant::now())
        {
            self.discovery_recheck.returned_after_copy();
            self.refresh_discovery(cx);
        }
    }
}
