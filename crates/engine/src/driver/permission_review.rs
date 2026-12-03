//! Changes to a waiting permission that come from its driver.

use avcode_events::ToolCallId;

use super::{PermissionDetails, Turn, TurnOutput};

#[derive(Debug)]
pub(crate) enum Change {
    Withdraw(String),
    Describe(Box<Described>),
}

#[derive(Debug)]
pub(crate) struct Described {
    pub(crate) key: String,
    pub(crate) tool_call: ToolCallId,
    pub(crate) details: PermissionDetails,
}

impl Turn {
    pub(crate) fn describe_permission(
        &self,
        key: String,
        tool_call: ToolCallId,
        details: PermissionDetails,
    ) {
        let review = Described {
            key,
            tool_call,
            details,
        };
        let _ = self
            .output
            .send(TurnOutput::PermissionChanged(Change::Describe(Box::new(
                review,
            ))));
    }
}
