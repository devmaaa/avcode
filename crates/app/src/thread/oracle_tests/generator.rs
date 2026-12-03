//! Generated thread logs for the single-oracle check: every kind of entry
//! that moves an answer's fence boundary, in random order, root and native,
//! with valid question requests and resolutions, sparse updates of root
//! tools, and native entries owned by a turn that already ended.

use avcode_events::{
    EngineMessageSource, NativeSubagentItem, NativeTimelineGapReason, PermissionId,
    PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionOutcome, Question,
    QuestionId, QuestionOutcome, QuestionRequest, QuestionResponse, Seq, StopReason,
    SubagentStatus, ThreadEvent, ThreadLogEntry, ToolCall, ToolCallContent, ToolCallId,
    ToolCallUpdate, ToolKind, ToolStatus,
};

pub(super) struct Rng(pub(super) u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    pub(super) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

const TEXTS: &[&str] = &[
    "```rust\n",
    "~~~text\n",
    "```\n",
    "~~~\n",
    "code line\n",
    "mid",
    "\n",
    "",
    "**bold**",
    "```",
    "  ```js\n",
    "````\n",
    "\r\n",
    "tail ``` x\n",
    "\n\nparagraph\n",
    "needle\n",
];
const IDS: &[&str] = &["a", "b", "c"];
const NATIVE: &[&str] = &["n1", "n2"];

pub(super) fn permission_options() -> Vec<PermissionOption> {
    vec![
        PermissionOption {
            id: PermissionOptionId::new("allow"),
            label: "Allow".into(),
            kind: PermissionOptionKind::AllowOnce,
        },
        PermissionOption {
            id: PermissionOptionId::new("deny"),
            label: "Deny".into(),
            kind: PermissionOptionKind::RejectOnce,
        },
    ]
}

fn native_item(rng: &mut Rng) -> NativeSubagentItem {
    match rng.below(10) {
        0 | 1 => NativeSubagentItem::MessageItem {
            id: rng.pick(IDS).into(),
        },
        2..=4 => NativeSubagentItem::MessageChunk {
            text: rng.pick(TEXTS).into(),
        },
        5 => NativeSubagentItem::MessageCorrected {
            id: rng.pick(IDS).into(),
            text: rng.pick(TEXTS).into(),
            continued: rng.below(2) == 0,
        },
        6 => NativeSubagentItem::AnswerRetracted {
            id: rng.pick(IDS).into(),
        },
        7 => NativeSubagentItem::ThoughtChunk {
            text: rng.pick(TEXTS).into(),
        },
        8 => NativeSubagentItem::ToolCall(ToolCall::new(
            ToolCallId::new(format!("nt{}", rng.below(4))),
            "Native tool",
            ToolKind::Read,
        )),
        _ => NativeSubagentItem::Unknown,
    }
}

/// What earlier entries made available to later ones.
#[derive(Default)]
struct Seams {
    questions: Vec<String>,
    tools: Vec<ToolCallId>,
    /// Where each turn opened.
    turns: Vec<Seq>,
}

fn event(
    rng: &mut Rng,
    counter: &mut usize,
    open: &mut Vec<String>,
    seams: &mut Seams,
) -> ThreadEvent {
    *counter += 1;
    match rng.below(46) {
        roll @ 0..=21 => answer_event(roll, rng, *counter),
        roll @ 22..=39 => work_event(roll, rng, *counter, open),
        roll => seam_event(roll, rng, *counter, seams),
    }
}

/// Questions, sparse root tool updates and native work of an earlier turn.
fn seam_event(roll: usize, rng: &mut Rng, counter: usize, seams: &mut Seams) -> ThreadEvent {
    match roll {
        40 => {
            let id = format!("q{counter}");
            seams.questions.push(id.clone());
            ThreadEvent::QuestionRequested {
                id: QuestionId(id),
                question: QuestionRequest {
                    questions: vec![Question {
                        key: "name".into(),
                        text: rng.pick(TEXTS).into(),
                        free_text: true,
                        required: true,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            }
        }
        41 => match seams.questions.pop() {
            Some(id) => ThreadEvent::QuestionResolved {
                id: QuestionId(id),
                outcome: if rng.below(2) == 0 {
                    QuestionOutcome::Answered {
                        answers: vec![QuestionResponse {
                            key: "name".into(),
                            text: Some(rng.pick(TEXTS).into()),
                            ..Default::default()
                        }],
                    }
                } else {
                    QuestionOutcome::Declined
                },
            },
            None => ThreadEvent::Unknown,
        },
        42 | 43 => match seams.tools.get(rng.below(seams.tools.len().max(1))) {
            Some(id) if roll == 42 => {
                ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id.clone()).status(
                    [
                        ToolStatus::InProgress,
                        ToolStatus::Completed,
                        ToolStatus::Failed,
                    ][rng.below(3)],
                ))
            }
            Some(id) => ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id.clone()).content(vec![
                ToolCallContent::Text {
                    text: rng.pick(TEXTS).into(),
                },
            ])),
            None => ThreadEvent::Unknown,
        },
        _ => ThreadEvent::NativeSubagentEntry {
            id: rng.pick(NATIVE).into(),
            item: native_item(rng),
            owning_turn_start: seams
                .turns
                .get(rng.below(seams.turns.len().max(1)))
                .copied(),
        },
    }
}

/// Prompts, answers, thoughts and their corrections, withdrawals and tools.
fn answer_event(roll: usize, rng: &mut Rng, counter: usize) -> ThreadEvent {
    match roll {
        0 | 1 => ThreadEvent::UserMessage {
            text: format!("prompt {counter}"),
        },
        2 => ThreadEvent::EngineMessage {
            text: "answer".into(),
            source: EngineMessageSource::AsyncQuestionAnswer,
        },
        3..=5 => ThreadEvent::MessageItem {
            id: rng.pick(IDS).into(),
        },
        6..=12 => ThreadEvent::MessageChunk {
            text: rng.pick(TEXTS).into(),
        },
        13 | 14 => ThreadEvent::MessageCorrected {
            id: rng.pick(IDS).into(),
            text: rng.pick(TEXTS).into(),
            continued: rng.below(3) == 0,
        },
        15 => ThreadEvent::AnswerRetracted {
            id: rng.pick(IDS).into(),
        },
        16 => ThreadEvent::ModelRefusalRetried {
            retracted: vec![rng.pick(IDS).into()],
            continued: rng.below(2) == 0,
        },
        17 => ThreadEvent::ThoughtItem {
            id: rng.pick(IDS).into(),
        },
        18 => ThreadEvent::ThoughtChunk {
            text: rng.pick(TEXTS).into(),
        },
        19 => ThreadEvent::ThoughtCorrected {
            id: rng.pick(IDS).into(),
            text: rng.pick(TEXTS).into(),
            continued: rng.below(2) == 0,
        },
        _ => ThreadEvent::ToolCall(ToolCall::new(
            ToolCallId::new(format!("t{counter}")),
            "Inspect",
            ToolKind::Read,
        )),
    }
}

/// Permissions, notices, endings and native work.
fn work_event(roll: usize, rng: &mut Rng, counter: usize, open: &mut Vec<String>) -> ThreadEvent {
    match roll {
        22 => {
            let id = format!("p{counter}");
            open.push(id.clone());
            ThreadEvent::PermissionRequest {
                id: PermissionId::new(id),
                tool_call: ToolCallId::new(format!("t{counter}")),
                options: permission_options(),
                grant: None,
                subagent: None,
                target: None,
            }
        }
        23 => match open.pop() {
            Some(id) => ThreadEvent::PermissionResolved {
                id: PermissionId::new(id),
                outcome: PermissionOutcome::Selected {
                    option: PermissionOptionId::new("deny"),
                },
                by: Default::default(),
            },
            None => ThreadEvent::Unknown,
        },
        24 => ThreadEvent::LogEntryUnreadable,
        25 => ThreadEvent::LogEntryTooLarge { original_bytes: 99 },
        26 | 27 => ThreadEvent::Unknown,
        28 => ThreadEvent::HarnessSessionReset,
        29 => ThreadEvent::EngineNotice {
            text: "notice".into(),
        },
        30 | 31 => {
            open.clear();
            ThreadEvent::TurnEnd {
                reason: [
                    StopReason::Completed,
                    StopReason::Completed,
                    StopReason::Cancelled,
                    StopReason::Failed,
                ][rng.below(4)],
                failure: None,
                detail: None,
                stop_origin: None,
            }
        }
        32..=35 => ThreadEvent::NativeSubagentEntry {
            id: rng.pick(NATIVE).into(),
            item: native_item(rng),
            owning_turn_start: None,
        },
        36 => ThreadEvent::Subagent {
            id: rng.pick(NATIVE).into(),
            status: [SubagentStatus::Running, SubagentStatus::Completed][rng.below(2)],
            title: None,
            parent: None,
            tool_call: None,
        },
        37 => ThreadEvent::NativeWorkContinues {
            ids: vec![rng.pick(NATIVE).into()],
        },
        38 => ThreadEvent::NativeTimelineGap {
            id: rng.pick(NATIVE).into(),
            reason: NativeTimelineGapReason::OutputLimit,
        },
        _ => ThreadEvent::MessageChunk {
            text: rng.pick(TEXTS).into(),
        },
    }
}

pub(super) fn generated(seed: u64, len: usize) -> Vec<ThreadLogEntry> {
    let mut rng = Rng(seed);
    let mut counter = 0;
    let mut open = Vec::new();
    let mut seams = Seams {
        turns: vec![Seq::FIRST],
        ..Seams::default()
    };
    let mut events = vec![ThreadEvent::UserMessage {
        text: "first".into(),
    }];
    while events.len() < len {
        let event = event(&mut rng, &mut counter, &mut open, &mut seams);
        let seq = Seq(events.len() as u64 + 1);
        match &event {
            event if event.opens_turn() => seams.turns.push(seq),
            ThreadEvent::TurnEnd { .. } => seams.questions.clear(),
            ThreadEvent::ToolCall(call) => seams.tools.push(call.id.clone()),
            _ => {}
        }
        events.push(event);
    }
    events
        .into_iter()
        .enumerate()
        .map(|(index, event)| ThreadLogEntry {
            seq: Seq(index as u64 + 1),
            time_ms: index as u64,
            event,
        })
        .collect()
}
