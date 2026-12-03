use avcode_events::{
    NativeSubagentItem, NativeTimelineGapReason, PermissionId, PermissionMode, PermissionModeCause,
    PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionOutcome,
    PermissionResolver, SubagentStatus, ThreadEvent, ToolCall, ToolCallId, ToolCallUpdate,
    ToolKind, ToolStatus,
};
pub(super) struct Rng(pub(super) u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    pub(super) fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

pub(super) const GRANTS: [&str; 3] = ["g0", "g1", "g2"];

fn status(rng: &mut Rng) -> ToolStatus {
    [
        ToolStatus::Pending,
        ToolStatus::InProgress,
        ToolStatus::Background,
        ToolStatus::Completed,
        ToolStatus::Failed,
        ToolStatus::Stopped,
        ToolStatus::Unresolved,
    ][rng.below(7) as usize]
}

fn options(rng: &mut Rng) -> Vec<PermissionOption> {
    let option = |id: &str, kind| PermissionOption {
        id: PermissionOptionId::new(id),
        label: id.into(),
        kind,
    };
    match rng.below(4) {
        0 => vec![
            option("once", PermissionOptionKind::AllowOnce),
            option("always", PermissionOptionKind::AllowAlways),
            option("no", PermissionOptionKind::RejectOnce),
        ],
        // A duplicated id: the first is not "always".
        1 => vec![
            option("a", PermissionOptionKind::AllowOnce),
            option("a", PermissionOptionKind::AllowAlways),
            option("no", PermissionOptionKind::RejectOnce),
        ],
        // A duplicated id: the first is "always".
        2 => vec![
            option("a", PermissionOptionKind::AllowAlways),
            option("a", PermissionOptionKind::RejectOnce),
        ],
        _ => vec![
            option("once", PermissionOptionKind::AllowOnce),
            option("no", PermissionOptionKind::RejectOnce),
        ],
    }
}

pub(super) fn generate(seed: u64, len: usize) -> Vec<ThreadEvent> {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut events = vec![ThreadEvent::PermissionModeChanged {
        requested: PermissionMode::Ask,
        effective: PermissionMode::Ask,
        cause: PermissionModeCause::Person,
    }];
    let mut in_turn = false;
    let mut requests: Vec<(PermissionId, Vec<PermissionOption>)> = Vec::new();
    let mut next_request = 0;
    while events.len() < len {
        let native = format!("n{}", rng.below(3));
        let tool = format!("t{}", rng.below(5));
        let selection = rng.below(100);
        let event = match selection {
            0..=7 if !in_turn => {
                in_turn = true;
                ThreadEvent::UserMessage { text: "go".into() }
            }
            8..=11 if in_turn => {
                in_turn = false;
                ThreadEvent::TurnEnd {
                    failure: None,
                    stop_origin: None,
                    reason: avcode_events::StopReason::Completed,
                    detail: None,
                }
            }
            12..=61 => tool_event(selection, native, tool, &mut rng),
            62..=71 => {
                next_request += 1;
                let id = PermissionId::new(format!("p{next_request}"));
                let options = options(&mut rng);
                requests.push((id.clone(), options.clone()));
                ThreadEvent::PermissionRequest {
                    id,
                    tool_call: ToolCallId::new(tool),
                    options,
                    grant: rng
                        .chance(85)
                        .then(|| GRANTS[rng.below(3) as usize].to_owned()),
                    subagent: None,
                    target: None,
                }
            }
            72..=83 if !requests.is_empty() => {
                let (id, options) = requests.remove(rng.below(requests.len() as u64) as usize);
                let outcome = if rng.chance(85) {
                    PermissionOutcome::Selected {
                        option: options[rng.below(options.len() as u64) as usize].id.clone(),
                    }
                } else {
                    PermissionOutcome::Cancelled
                };
                ThreadEvent::PermissionResolved {
                    id,
                    outcome,
                    by: if rng.chance(80) {
                        PermissionResolver::Person
                    } else {
                        PermissionResolver::Mode
                    },
                }
            }
            84..=86 => ThreadEvent::PermissionModeChanged {
                requested: PermissionMode::AcceptEdits,
                effective: [
                    PermissionMode::Ask,
                    PermissionMode::AcceptEdits,
                    PermissionMode::Unknown,
                ][rng.below(3) as usize],
                cause: PermissionModeCause::Person,
            },
            87..=88 => ThreadEvent::PermissionModeWaiting {
                requested: PermissionMode::FullAccess,
            },
            89..=90 => ThreadEvent::ThreadModelReported {
                model: if rng.chance(30) {
                    String::new()
                } else {
                    "m".into()
                },
            },
            _ => ThreadEvent::MessageChunk { text: "x".into() },
        };
        events.push(event);
    }
    events
}

fn tool_event(selection: u64, native: String, tool: String, rng: &mut Rng) -> ThreadEvent {
    match selection {
        12..=24 => {
            let mut call = ToolCall::new(ToolCallId::new(tool), "Run", ToolKind::Execute);
            call.status = status(rng);
            ThreadEvent::ToolCall(call)
        }
        25..=36 => {
            let mut update = ToolCallUpdate::new(ToolCallId::new(tool));
            if rng.chance(85) {
                update = update.status(status(rng));
            }
            ThreadEvent::ToolCallUpdate(update)
        }
        37..=46 => {
            let item = if rng.chance(50) {
                let mut call = ToolCall::new(
                    ToolCallId::new(format!("k{}", rng.below(4))),
                    "",
                    ToolKind::Other,
                );
                call.status = status(rng);
                NativeSubagentItem::ToolCall(call)
            } else {
                NativeSubagentItem::ToolCallUpdate(
                    ToolCallUpdate::new(ToolCallId::new(format!("k{}", rng.below(4))))
                        .status(status(rng)),
                )
            };
            ThreadEvent::NativeSubagentEntry {
                id: native,
                item,
                owning_turn_start: None,
            }
        }
        47..=53 => ThreadEvent::Subagent {
            id: native,
            status: [
                SubagentStatus::Started,
                SubagentStatus::Running,
                SubagentStatus::Completed,
                SubagentStatus::Idle,
                SubagentStatus::RequiresAction,
                SubagentStatus::Unknown,
            ][rng.below(6) as usize],
            title: None,
            parent: rng.chance(40).then(|| format!("n{}", rng.below(3))),
            tool_call: None,
        },
        54..=56 => ThreadEvent::NativeWorkContinues { ids: vec![native] },
        57..=59 => ThreadEvent::NativeTimelineGap {
            id: native,
            reason: if rng.chance(50) {
                NativeTimelineGapReason::DriverDisconnected
            } else {
                NativeTimelineGapReason::MissingTurnStart
            },
        },
        _ => ThreadEvent::HarnessSessionReset,
    }
}
