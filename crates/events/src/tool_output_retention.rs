//! Driver output that the engine uses for settlement outside the thread log.

use std::sync::Arc;

use crate::{ToolCallContent, ToolCallUpdate};

#[derive(Clone, Debug, PartialEq)]
pub enum ToolOutputRetention {
    Terminal(Vec<ToolCallContent>),
    Edit(Arc<ToolCallUpdate>),
}
