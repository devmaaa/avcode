//! The data that crosses the boundary between avcode's app and its engine.
//!
//! The app sends a [`Command`]; the engine answers with [`EngineEvent`]s.
//! Inside an engine event, a [`ThreadEvent`] says one thing that happened in a
//! thread, wrapped in a [`ThreadLogEntry`] that carries its sequence number.
//! Everything here is plain serializable data: nothing in this crate could not
//! cross a socket (ADR 0007).
//!
//! # How these types evolve
//!
//! Thread logs are saved and read back by later versions of avcode, and the
//! engine may one day run in its own process, so a reader can meet data that
//! was written by an older or a newer writer. The rules that keep both working:
//!
//! - **Only add.** A new field gets `#[serde(default)]` (or is an `Option`),
//!   so an older log without it still reads. A field or variant that was ever
//!   written is never renamed or given a new meaning; it is retired by leaving
//!   it in place and no longer writing it.
//! - **Unknown is a value.** Every enum that is read back carries an `Unknown`
//!   variant marked `#[serde(other)]`, so an older avcode reading a newer log
//!   shows "something it does not know" instead of failing on the whole log.
//!   Unknown fields are ignored: no type here denies them.
//! - **Tags are explicit.** Variants are written as `snake_case` strings in a
//!   `type` field, never by position, so reordering a Rust enum changes nothing
//!   on disk.

mod command;
mod engine_event;
mod ids;
mod thread_event;

pub use command::{Command, DriverSpec};
pub use engine_event::{EngineEvent, ThreadInfo, ThreadLogEntry};
pub use ids::{PermissionId, PermissionOptionId, RequestId, Seq, ThreadId, ToolCallId};
pub use thread_event::{
    Diff, Location, PermissionOption, PermissionOptionKind, PermissionOutcome, PlanEntry,
    PlanEntryPriority, PlanEntryStatus, StopReason, SubagentStatus, ThreadEvent, ToolCall,
    ToolCallContent, ToolCallUpdate, ToolKind, ToolStatus, Usage,
};
