use serde::{Deserialize, Serialize};

use crate::Seq;

/// The parts of a tool event that exceeded the inline budget.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPayload {
    /// The sequence number holding full structured content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_at: Option<Seq>,
    /// The sequence number holding full raw input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input_at: Option<Seq>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output_bytes: Option<u64>,
    /// Some intermediate replacements for this tool were not saved.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edit_versions_omitted: bool,
}

impl ToolPayload {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}
