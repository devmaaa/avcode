//! A deterministic mix of generated thread events. Only the caller supplies I/O.

use avcode_events::{
    DelegationId, DelegationLink, DelegationOutcome, DelegationRequest, DelegationResult,
    DelegationState, DelegationWake, EngineMessageSource, NativeSubagentItem,
    NativeTimelineGapReason, PermissionId, PermissionMode, PermissionModeCause, PermissionOption,
    PermissionOptionId, PermissionOptionKind, PermissionOutcome, PermissionTarget, Question,
    QuestionId, QuestionOutcome, QuestionRequest, Seq, StopReason, SubagentStatus, ThreadEvent,
    ThreadId, ThreadLogEntry, ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind,
    ToolStatus, TurnId, WakeId, WakeState,
};

pub const CLOCK: u64 = 1_800_000_000_000;
pub const SEED: u64 = 0x7eb0_3d14;
pub const NEEDLE: &str = "ambermark";
pub(super) const TURN: usize = 512;
pub(super) const HOLE: usize = 496;

#[derive(Clone, Copy, Debug)]
pub struct Session {
    pub len: usize,
    pub seed: u64,
    pub tool_originals: bool,
}

impl Session {
    pub fn entries(self) -> impl Iterator<Item = ThreadLogEntry> {
        (0..self.len).map(move |index| ThreadLogEntry {
            seq: Seq(index as u64 + 1),
            time_ms: CLOCK + index as u64 * 17,
            event: self.event(index),
        })
    }

    fn event(self, index: usize) -> ThreadEvent {
        if index == 0 {
            return ThreadEvent::PermissionModeChanged {
                requested: PermissionMode::Ask,
                effective: PermissionMode::Ask,
                cause: PermissionModeCause::Person,
            };
        }
        if index + 1 == self.len {
            return ending();
        }
        let turn = index / TURN;
        let slot = index % TURN;
        let context = Turn { turn, slot };
        if let Some(event) = context.boundary() {
            return event;
        }
        if let Some(event) = context.tool(self.tool_originals) {
            return event;
        }
        if let Some(event) = context.decision() {
            return event;
        }
        if let Some(event) = context.native() {
            return event;
        }
        match slot {
            472 if turn.is_multiple_of(17) => context.delegation(),
            473..=480 if turn.is_multiple_of(17) => context.wake(),
            HOLE => ThreadEvent::EngineNotice {
                text: "Generated entry for the saved gap exercise.".into(),
            },
            497 => ThreadEvent::Unknown,
            268..=283 if slot.is_multiple_of(2) => ThreadEvent::ThoughtItem {
                id: format!("reasoning-{turn}-{slot}"),
            },
            268..=283 => ThreadEvent::ThoughtChunk {
                text: "Compare the two generated readings before reporting.".into(),
            },
            499 => ThreadEvent::TurnProgress { stalled: true },
            500 => ThreadEvent::TurnProgress { stalled: false },
            _ if slot >= 8 && slot % 24 == 8 => ThreadEvent::MessageItem {
                id: format!("answer-{turn}-{slot}"),
            },
            _ => chunk(self.seed, index, !(8..32).contains(&slot)),
        }
    }
}

#[derive(Clone, Copy)]
struct Turn {
    turn: usize,
    slot: usize,
}

impl Turn {
    fn id(self) -> TurnId {
        TurnId(Seq((self.turn * TURN + 2) as u64))
    }

    fn boundary(self) -> Option<ThreadEvent> {
        let event = match self.slot {
            0 => ThreadEvent::EngineNotice {
                text: "Ready for the next turn.".into(),
            },
            1 => ThreadEvent::UserMessage {
                text: format!("Read the saved results for part {}.", self.turn),
            },
            2 => ThreadEvent::TurnContext {
                working_directory: None,
                model: None,
            },
            468 => ThreadEvent::MessageCorrected {
                id: format!("answer-{}-8", self.turn),
                text: format!("Updated opening answer with {NEEDLE}."),
                continued: false,
            },
            471 if self.turn.is_multiple_of(17) => ending(),
            511 => ending(),
            _ => return None,
        };
        Some(event)
    }

    fn tool_id(self) -> ToolCallId {
        ToolCallId::new(format!("tool-{}", self.turn))
    }

    fn tool(self, originals: bool) -> Option<ThreadEvent> {
        let background = |index| ToolCallId::new(format!("read-{}-{index}", self.turn));
        let event = match self.slot {
            76..=87 => ThreadEvent::ToolCall(ToolCall::new(
                background(self.slot - 76),
                "Read another generated result",
                ToolKind::Read,
            )),
            350..=361 => ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(background(self.slot - 350)).status(ToolStatus::Completed),
            ),
            33 => ThreadEvent::ToolCall(ToolCall::new(
                self.tool_id(),
                "Read the generated result",
                ToolKind::Read,
            )),
            195 => {
                let mut update = ToolCallUpdate::new(self.tool_id());
                update.progress = Some("Reading the remaining rows".into());
                ThreadEvent::ToolCallUpdate(update)
            }
            462 => {
                let mut update = ToolCallUpdate::new(self.tool_id()).status(ToolStatus::Completed);
                let bytes = match self.turn % 32 {
                    0 if originals => 8 * 1024 * 1024 - 512,
                    11 if originals => 96 * 1024,
                    _ => 1_024,
                };
                update.content = Some(vec![ToolCallContent::Text {
                    text: "x".repeat(bytes),
                }]);
                ThreadEvent::ToolCallUpdate(update)
            }
            _ => return None,
        };
        Some(event)
    }

    fn decision(self) -> Option<ThreadEvent> {
        let permission = || PermissionId::new(format!("permission-{}", self.turn));
        let question = || QuestionId(format!("question-{}", self.turn));
        let event = match self.slot {
            37 if self.turn.is_multiple_of(7) => permission_request(permission(), self.tool_id()),
            39 if self.turn.is_multiple_of(7) => ThreadEvent::PermissionResolved {
                id: permission(),
                outcome: PermissionOutcome::Selected {
                    option: PermissionOptionId::new("reject"),
                },
                by: Default::default(),
            },
            43 if self.turn.is_multiple_of(13) => ThreadEvent::QuestionRequested {
                id: question(),
                question: QuestionRequest {
                    questions: vec![Question {
                        key: "scope".into(),
                        text: "Which result should I read first?".into(),
                        free_text: true,
                        ..Question::default()
                    }],
                    ..QuestionRequest::default()
                },
            },
            45 if self.turn.is_multiple_of(13) => ThreadEvent::QuestionResolved {
                id: question(),
                outcome: QuestionOutcome::Declined,
            },
            _ => return None,
        };
        Some(event)
    }

    fn native(self) -> Option<ThreadEvent> {
        if !self.turn.is_multiple_of(5) {
            return None;
        }
        let id = format!("native-{}", self.turn);
        let event = match self.slot {
            52 | 447 => ThreadEvent::Subagent {
                id,
                status: if self.slot == 52 {
                    SubagentStatus::Started
                } else {
                    SubagentStatus::Completed
                },
                title: Some("Read in parallel".into()),
                parent: None,
                tool_call: None,
            },
            53 => ThreadEvent::NativeSubagentLinked {
                id,
                task: format!("task-{}", self.turn),
                harness_session: "generated".into(),
            },
            54 | 228 => ThreadEvent::NativeSubagentEntry {
                id,
                item: NativeSubagentItem::MessageChunk {
                    text: "A generated native observation.".into(),
                },
                owning_turn_start: Some(self.id().0),
            },
            229 if self.turn.is_multiple_of(25) => ThreadEvent::NativeTimelineGap {
                id,
                reason: NativeTimelineGapReason::MissingTaskHistory,
            },
            _ => return None,
        };
        Some(event)
    }

    fn delegation_id(self) -> DelegationId {
        DelegationId(format!("delegation-{}", self.turn))
    }

    fn delegation(self) -> ThreadEvent {
        ThreadEvent::DelegationRequested(DelegationRequest {
            id: self.delegation_id(),
            turn: self.id(),
            cohort: self.id(),
            client_request_id: format!("request-{}", self.turn),
            tool_call: ToolCallId::new(format!("delegate-{}", self.turn)),
            title: "Read the build log".into(),
            assignment: Some("Read the generated build log and report the result.".into()),
            ..DelegationRequest::default()
        })
    }

    fn wake(self) -> ThreadEvent {
        let wake_id = WakeId(format!("wake-{}", self.turn));
        let delegation = self.delegation_id();
        match self.slot {
            473 => ThreadEvent::DelegatedThreadLinked(DelegationLink {
                delegation,
                child: ThreadId::new(format!("generated-child-{}", self.turn)),
                turn: self.id(),
                effective_mode: PermissionMode::Ask,
            }),
            474 => ThreadEvent::DelegationChanged {
                delegation,
                state: DelegationState::Settled {
                    result: DelegationResult {
                        outcome: DelegationOutcome::Completed,
                        excerpt: "The generated child finished.".into(),
                        ..DelegationResult::default()
                    },
                },
            },
            476 => ThreadEvent::EngineMessage {
                text: "The generated child finished.".into(),
                source: EngineMessageSource::DelegationResults {
                    wake: wake_id,
                    delegations: vec![delegation],
                },
            },
            475 | 477 | 478 => ThreadEvent::DelegationWakeChanged(DelegationWake {
                id: wake_id,
                cohort: self.id(),
                turn: Some(TurnId(Seq((self.turn * TURN + 477) as u64))),
                delegations: vec![delegation],
                state: match self.slot {
                    475 => WakeState::Claimed,
                    477 => WakeState::Dispatched,
                    _ => WakeState::Delivered,
                },
                ..DelegationWake::default()
            }),
            _ => ThreadEvent::EngineNotice {
                text: "The child results were delivered.".into(),
            },
        }
    }
}

pub fn chunk(seed: u64, index: usize, searchable: bool) -> ThreadEvent {
    let marker = if searchable { NEEDLE } else { "opening" };
    let clauses = 15 + mixed(seed, index) as usize % 6;
    ThreadEvent::MessageChunk {
        text: format!(
            "{marker}: {}\n\n",
            "The worker checked the recorded outputs and saved the results. ".repeat(clauses)
        ),
    }
}

pub(super) fn mixed(seed: u64, index: usize) -> u64 {
    let value = (index as u64)
        .wrapping_add(seed)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value ^ (value >> 31)
}

pub(super) fn ending() -> ThreadEvent {
    ThreadEvent::TurnEnd {
        reason: StopReason::Completed,
        failure: None,
        detail: None,
        stop_origin: None,
    }
}

pub(super) fn permission_options() -> Vec<PermissionOption> {
    [
        ("allow", "Allow once", PermissionOptionKind::AllowOnce),
        ("reject", "Refuse", PermissionOptionKind::RejectOnce),
    ]
    .map(|(id, label, kind)| PermissionOption {
        id: PermissionOptionId::new(id),
        label: label.into(),
        kind,
    })
    .into()
}

pub(super) fn permission_request(id: PermissionId, tool_call: ToolCallId) -> ThreadEvent {
    ThreadEvent::PermissionRequest {
        id,
        tool_call,
        options: permission_options(),
        grant: None,
        subagent: None,
        target: Some(PermissionTarget::Path {
            path: "generated.txt".into(),
        }),
    }
}
