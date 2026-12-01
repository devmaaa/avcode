//! Claude Code's permission mode names. Planning has its own tool calls.

use avcode_events::PermissionMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Mode(pub(super) PermissionMode);

#[derive(Clone, Copy, Debug)]
pub(super) enum StartupMode {
    Missing,
    Unrecognized,
    Reported(Mode),
}

impl StartupMode {
    pub(super) fn reported(name: &str) -> Self {
        Mode::reported(name).map_or(Self::Unrecognized, Self::Reported)
    }
}

impl Mode {
    pub(super) fn argument(self) -> &'static str {
        match self.0 {
            PermissionMode::ReadOnly | PermissionMode::Unknown => "dontAsk",
            PermissionMode::Ask => "default",
            PermissionMode::AcceptEdits => "acceptEdits",
            PermissionMode::AutoReview => "auto",
            PermissionMode::FullAccess => "bypassPermissions",
        }
    }

    pub(super) fn reported(mode: &str) -> Option<Self> {
        let mode = match mode {
            "dontAsk" => PermissionMode::ReadOnly,
            "default" | "manual" => PermissionMode::Ask,
            "acceptEdits" => PermissionMode::AcceptEdits,
            "auto" => PermissionMode::AutoReview,
            "bypassPermissions" => PermissionMode::FullAccess,
            _ => return None,
        };
        Some(Self(mode))
    }
}
