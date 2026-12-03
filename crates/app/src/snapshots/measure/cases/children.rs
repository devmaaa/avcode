use avcode_events::{
    DelegationId, DelegationLink, DelegationOutcome, DelegationOverview, DelegationRequest,
    DelegationResult, DelegationState, DriverSpec, EngineEvent, NativeSubagentItem, Seq,
    SubagentStatus, ThreadActivity, ThreadEvent, ThreadId, ThreadInfo, ThreadSummary, ToolCall,
    ToolCallId, ToolKind, TurnId,
};

use super::{CLOCK, chunk, end, feed, prompt};
use crate::snapshots::{Fixture, Result, measure::report::Samples};

const CHILDREN: [&str; 3] = ["storage", "replay", "build"];

pub(super) fn native(fixture: &mut Fixture, samples: &mut Samples) -> Result<()> {
    feed(
        fixture,
        [prompt("Check storage, replay and the build in parallel.")],
    )?;
    for child in CHILDREN {
        feed(
            fixture,
            [
                ThreadEvent::ToolCall(ToolCall::new(
                    ToolCallId::new(child),
                    child,
                    ToolKind::Other,
                )),
                native_status(child, SubagentStatus::Running),
            ],
        )?;
    }
    for _ in 0..100 {
        samples.frame(fixture, "stream-four", |fixture| {
            feed(
                fixture,
                CHILDREN
                    .map(|id| ThreadEvent::NativeSubagentEntry {
                        owning_turn_start: None,
                        id: id.into(),
                        item: NativeSubagentItem::MessageChunk {
                            text: "The saved sequence matches the replayed entry. ".into(),
                        },
                    })
                    .into_iter()
                    .chain([chunk("The parallel checks are still running. ")]),
            )
        })?;
    }
    samples.picture(fixture)?;
    samples.frame(fixture, "settle", |fixture| {
        feed(
            fixture,
            CHILDREN
                .map(|id| native_status(id, SubagentStatus::Completed))
                .into_iter()
                .chain([end()]),
        )
    })
}

fn native_status(id: &str, status: SubagentStatus) -> ThreadEvent {
    ThreadEvent::Subagent {
        id: id.into(),
        title: Some(format!("Review {id}")),
        status,
        parent: None,
        tool_call: Some(ToolCallId::new(id)),
    }
}

pub(super) fn delegated(fixture: &mut Fixture, samples: &mut Samples) -> Result<()> {
    let (info, turn) = fixture
        .read(|view| {
            view.active_tab().map(|tab| {
                (
                    tab.info.clone(),
                    TurnId(tab.copy.borrow().last_seq().map_or(Seq::FIRST, Seq::next)),
                )
            })
        })
        .ok_or("no parent thread")?;
    feed(
        fixture,
        [prompt("Delegate the storage, replay and build checks.")],
    )?;
    for child in CHILDREN {
        feed(fixture, delegation(child, turn))?;
    }
    feed(fixture, [end()])?;
    let mut owner = ThreadSummary::new(info, "Review delegated checks".into(), CLOCK);
    summaries(fixture, &mut owner, 3, 0)?;
    fixture.frame()?;
    samples.picture(fixture)?;
    for index in 0..60 {
        let remaining = 3 - index / 20;
        samples.frame(fixture, "child-state", |fixture| {
            let name = CHILDREN[index / 20];
            let state = if index % 20 == 19 {
                DelegationState::Settled {
                    result: DelegationResult {
                        outcome: DelegationOutcome::Completed,
                        excerpt: "The replay check passed.".into(),
                        ..Default::default()
                    },
                }
            } else if index % 2 == 0 {
                DelegationState::Stopping
            } else {
                DelegationState::Running
            };
            let settled = usize::from(matches!(state, DelegationState::Settled { .. }));
            feed(
                fixture,
                [ThreadEvent::DelegationChanged {
                    delegation: DelegationId(name.into()),
                    state,
                }],
            )?;
            summaries(fixture, &mut owner, remaining - settled, index)
        })?;
    }
    Ok(())
}

pub(super) fn delegation(name: &str, turn: TurnId) -> [ThreadEvent; 3] {
    let id = DelegationId(name.into());
    [
        ThreadEvent::DelegationRequested(DelegationRequest {
            id: id.clone(),
            turn,
            cohort: turn,
            client_request_id: name.into(),
            tool_call: ToolCallId::new(name),
            title: format!("Review {name}"),
            ..Default::default()
        }),
        ThreadEvent::DelegatedThreadLinked(DelegationLink {
            delegation: id.clone(),
            child: ThreadId::new(name),
            turn,
            effective_mode: Default::default(),
        }),
        ThreadEvent::DelegationChanged {
            delegation: id,
            state: DelegationState::Running,
        },
    ]
}

fn summaries(
    fixture: &mut Fixture,
    owner: &mut ThreadSummary,
    remaining: usize,
    step: usize,
) -> Result<()> {
    owner.delegations = Some(DelegationOverview {
        unfinished: remaining,
        results_waiting: 3 - remaining,
        resend_may_repeat: false,
    });
    let name = CHILDREN[step / 20];
    let mut child = ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new(name),
            parent: Some(owner.info.id.clone()),
            driver: DriverSpec::Scripted {
                script: "markdown-tour".into(),
            },
        },
        format!("Review {name}"),
        CLOCK + step as u64,
    );
    child.activity = if step.is_multiple_of(2) {
        ThreadActivity::Running
    } else {
        ThreadActivity::Idle
    };
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![
                EngineEvent::ThreadSummaryChanged {
                    summary: owner.clone(),
                },
                EngineEvent::ThreadSummaryChanged { summary: child },
            ],
            window,
            cx,
        );
    })
}
