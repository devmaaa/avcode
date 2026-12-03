use serde::{Deserialize, Serialize};

use crate::{
    ModelChoice, PermissionId, PermissionMode, PermissionOption, QuestionId, Seq, ThreadInfo,
    ToolCallId,
};

/// The information needed to list a thread, without reading its log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSummary {
    #[serde(flatten)]
    pub info: ThreadInfo,
    pub title: String,
    /// The model the harness last reported in use, or the delegated
    /// selection before it reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The reasoning level the harness last reported in use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_level: Option<String>,
    /// The person's choice, as last recorded in the thread log.
    #[serde(default, skip_serializing_if = "ModelChoice::is_harness_default")]
    pub model_choice: ModelChoice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_directory: Option<String>,
    /// The mode in force, as last recorded in the thread log.
    #[serde(default)]
    pub permission_mode: PermissionMode,
    /// When the thread was created, in milliseconds since the Unix epoch.
    pub created_at_ms: u64,
    /// Latest activity reflected in the summary, in milliseconds since the Unix epoch.
    pub updated_at_ms: u64,
    /// Durable ordering for activity, independent of the wall clock.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub activity_order: u64,
    #[serde(default, skip_serializing_if = "ThreadActivity::is_idle")]
    pub activity: ThreadActivity,
    /// A stop was requested for the running turn
    /// ([`crate::ThreadEvent::TurnStopRequested`]). Never set without a
    /// running turn: the turn's end clears it, and a new turn starts
    /// without it.
    #[serde(
        default,
        skip_serializing_if = "is_false",
        deserialize_with = "set_or_not"
    )]
    pub stop_requested: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_permissions: Vec<PendingPermissionSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_questions: Vec<PendingQuestionSummary>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub unread: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub archived: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub title_is_manual: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_started_at_ms: Option<u64>,
    /// One line from the running tool's title, up to 80 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegations: Option<crate::DelegationOverview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_harness: Option<crate::Harness>,
    /// Latest turn end, permission request that needed attention, or manual unread position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_attention_seq: Option<Seq>,
    /// How the last turn ended; `None` while a turn runs, before the first
    /// one ends, and in summaries saved before avcode kept it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_turn_end: Option<crate::TurnEnding>,
}

impl ThreadSummary {
    pub fn new(info: ThreadInfo, title: String, created_at_ms: u64) -> Self {
        Self {
            info,
            title,
            model: None,
            reasoning_level: None,
            model_choice: ModelChoice::default(),
            working_directory: None,
            permission_mode: PermissionMode::default(),
            created_at_ms,
            updated_at_ms: created_at_ms,
            activity_order: 0,
            activity: ThreadActivity::Idle,
            stop_requested: false,
            pending_permissions: Vec::new(),
            pending_questions: Vec::new(),
            unread: false,
            pinned: false,
            archived: false,
            title_is_manual: false,
            turn_started_at_ms: None,
            active_step: None,
            delegations: None,
            delegated_harness: None,
            last_attention_seq: None,
            last_turn_end: None,
        }
    }

    /// The summary once saving the thread's turn failed: the turn is dead,
    /// so nothing in it waits, runs or is stopping. The log is unchanged;
    /// the repair at the next start closes the turn.
    pub fn mark_save_failed(&mut self) {
        self.activity = ThreadActivity::Failed;
        self.stop_requested = false;
        self.pending_permissions.clear();
        self.pending_questions.clear();
        self.turn_started_at_ms = None;
        self.active_step = None;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadActivity {
    #[default]
    Idle,
    Running,
    Stalled,
    WaitingForPermission,
    WaitingForChildren,
    Failed,
    Interrupted,
    WaitingForQuestion,
    #[serde(other)]
    Unknown,
}

impl ThreadActivity {
    fn is_idle(&self) -> bool {
        *self == Self::Idle
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPermissionSummary {
    pub id: PermissionId,
    pub tool_call: ToolCallId,
    pub title: String,
    pub seq: Seq,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    /// The choices that can be passed to [`crate::Command::AnswerPermission`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<PermissionOption>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingQuestionSummary {
    #[serde(default)]
    pub id: QuestionId,
    #[serde(default)]
    pub title: String,
    #[serde(default = "first_seq")]
    pub seq: Seq,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
}

fn first_seq() -> Seq {
    Seq::FIRST
}

/// Reads a flag that only `true` sets: a value a newer avcode wrote in its
/// place reads as not set rather than failing the summary.
fn set_or_not<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Flag {
        Set(bool),
        Other(serde::de::IgnoredAny),
    }
    Ok(matches!(Flag::deserialize(reader)?, Flag::Set(true)))
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}
