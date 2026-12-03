//! Prepared event coverage for contract states without dedicated scripts.

use std::path::Path;

use avcode_events::{
    DelegationError, DelegationId, DelegationOverview, DelegationRefusal, DelegationState,
    DelegationWake, Diff, DiffOperation, EngineEvent, StopOrigin, StopReason, ThreadEvent,
    ToolCall, ToolCallContent, ToolCallId, ToolKind, ToolStatus, WakeDeferral, WakeFailure,
    WakeState,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Pixels, Size, px, size};

use super::{Fixture, Result, diffs, thread_setup::timeline};

mod saved_text;
mod terminal;
use crate::thread::Item;

pub(super) const GALLERY: &str = "contract";

const REFUSALS: &[(&str, DelegationRefusal)] = &[
    ("refused-depth", DelegationRefusal::Depth),
    ("refused-parent-limit", DelegationRefusal::PerRoot),
    ("refused-app-limit", DelegationRefusal::AppWide),
    ("refused-harness-limit", DelegationRefusal::PerHarness),
    ("refused-turn-limit", DelegationRefusal::PerCohort),
    ("refused-harness", DelegationRefusal::HarnessUnavailable),
    ("refused-model", DelegationRefusal::ModelUnsupported),
    ("refused-mode", DelegationRefusal::PermissionCeiling),
    ("refused-storage", DelegationRefusal::StorageUnavailable),
    ("refused-person", DelegationRefusal::Person),
    ("refused-read-only", DelegationRefusal::ReadOnly),
];

const STOPS: &[(&str, StopOrigin)] = &[
    ("stopped-in-thread", StopOrigin::Person),
    ("stopped-with-parent", StopOrigin::SubtreeStop),
    (
        "stopped-by-cancelled-delegation",
        StopOrigin::CancelledDelegation,
    ),
];

const WAKES: &[(&str, WakeDeferral)] = &[
    ("wake-held-restart", WakeDeferral::Restart),
    ("wake-held-stop", WakeDeferral::Stop),
    ("wake-held-harness", WakeDeferral::HarnessUnavailable),
    ("wake-held-limit", WakeDeferral::AutomaticWakeLimit),
];

pub(super) fn captures(
    requested: &str,
    modes: &[(&str, ThemeMode)],
    dimensions: Size<Pixels>,
    output: &Path,
    suffix: &str,
) -> Result<bool> {
    let scenes = REFUSALS
        .iter()
        .map(|(scene, _)| *scene)
        .chain(STOPS.iter().map(|(scene, _)| *scene))
        .chain(WAKES.iter().map(|(scene, _)| *scene))
        .chain([
            "diff-renamed",
            "diff-binary",
            "wake-failed",
            "permissions-declined",
        ]);
    let mut matched = false;
    for scene in scenes.filter(|scene| requested == GALLERY || requested == *scene) {
        matched = true;
        for &(label, mode) in modes {
            let mut fixture = Fixture::new("markdown-tour", 0., dimensions, mode)?;
            prepare(scene, &mut fixture)?;
            let file = output.join(format!("{scene}-{label}-{suffix}.png"));
            fixture.save(&file)?;
            log::info!("saved {}", file.display());
        }
    }
    Ok(matched)
}

fn prepare(scene: &str, fixture: &mut Fixture) -> Result<()> {
    if let Some((_, cause)) = REFUSALS.iter().find(|(name, _)| scene == *name) {
        return refusal(fixture, *cause);
    }
    if let Some((_, origin)) = STOPS.iter().find(|(name, _)| scene == *name) {
        let parent = fixture
            .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
            .ok_or("no parent thread")?;
        fixture.start("markdown-tour", Some(parent.clone()))?;
        let assignment = ThreadEvent::EngineMessage {
            text: "Review how the thread log replays after a restart.".into(),
            source: avcode_events::EngineMessageSource::DelegatedAssignment {
                parent,
                delegation: DelegationId("review".into()),
                selection: avcode_events::DelegationSelection {
                    harness: avcode_events::Harness::Codex,
                    model: "prepared-review".into(),
                },
            },
        };
        return timeline::apply(fixture, vec![assignment, stop(Some(*origin))]);
    }
    if let Some((_, deferral)) = WAKES.iter().find(|(name, _)| scene == *name) {
        return wake(fixture, Some(*deferral));
    }
    if scene == "wake-failed" {
        return wake(fixture, None);
    }
    if scene == "permissions-declined" {
        return declined(fixture);
    }
    structured_diff(fixture, scene == "diff-binary")
}

fn refusal(fixture: &mut Fixture, cause: DelegationRefusal) -> Result<()> {
    timeline::apply(
        fixture,
        vec![
            opening(),
            ThreadEvent::DelegationChanged {
                delegation: DelegationId("refused".into()),
                state: DelegationState::Rejected {
                    error: DelegationError {
                        refusal: Some(cause),
                        ..Default::default()
                    },
                },
            },
            stop(None),
        ],
    )
}

/// Three requests of one turn refused because 64 were waiting: one line.
fn declined(fixture: &mut Fixture) -> Result<()> {
    let declined = |id: &str| ThreadEvent::PermissionDeclinedAtLimit {
        tool_call: ToolCallId::new(id),
        subagent: None,
    };
    timeline::apply(
        fixture,
        vec![
            opening(),
            declined("a"),
            ThreadEvent::MessageChunk {
                text: "Several edits are waiting for your answer.".into(),
            },
            declined("b"),
            declined("c"),
            stop(None),
        ],
    )
}

fn opening() -> ThreadEvent {
    ThreadEvent::UserMessage {
        text: "Review the replay project.".into(),
    }
}

fn stop(origin: Option<StopOrigin>) -> ThreadEvent {
    ThreadEvent::TurnEnd {
        failure: None,
        reason: origin.map_or(StopReason::Completed, |_| StopReason::Cancelled),
        detail: None,
        stop_origin: origin,
    }
}

fn wake(fixture: &mut Fixture, deferral: Option<WakeDeferral>) -> Result<()> {
    timeline::apply(
        fixture,
        vec![
            opening(),
            stop(None),
            ThreadEvent::DelegationWakeChanged(DelegationWake {
                delegations: vec![DelegationId("review".into())],
                state: if deferral.is_some() {
                    WakeState::Deferred
                } else {
                    WakeState::Failed
                },
                deferral,
                failure: deferral
                    .is_none()
                    .then_some(WakeFailure::MissingAcknowledgement),
                ..Default::default()
            }),
        ],
    )?;
    let mut summary = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            view.delegation_summary(&tab.info.id).cloned()
        })
        .ok_or("no parent summary")?;
    summary.delegations = Some(DelegationOverview {
        unfinished: 0,
        results_waiting: 1,
        resend_may_repeat: false,
    });
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged { summary }],
            window,
            cx,
        );
    })
}

fn structured_diff(fixture: &mut Fixture, binary: bool) -> Result<()> {
    let mut call = ToolCall::new(
        ToolCallId::new("structured"),
        "Review fixture changes",
        ToolKind::Edit,
    );
    call.status = ToolStatus::Completed;
    call.content.push(if binary {
        ToolCallContent::BinaryDiff {
            path: format!("assets/{}diagram.png", "preserved-replay-artifacts/".repeat(10)),
            operation: Some(DiffOperation::Created),
            old_size_bytes: None,
            new_size_bytes: Some(4512),
        }
    } else {
        ToolCallContent::Diff(Diff {
            path: "docs/replay.md".into(),
            old_text: Some("Keep the replay sequence.\nWrite the receipt.".into()),
            new_text: "Keep the replay sequence.\nSave the receipt.".into(),
            operation: Some(DiffOperation::Renamed { from_path: "docs/notes.md".into() }),
            unified_patch: Some("@@ -21,2 +21,2 @@\n Keep the replay sequence.\n-Write the receipt.\n\\ No newline at end of file\n+Save the receipt.\n\\ No newline at end of file\n".into()),
        })
    });
    timeline::apply(
        fixture,
        vec![opening(), ThreadEvent::ToolCall(call), stop(None)],
    )?;
    fixture.frame()?;
    let id = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no diff thread")?;
    fixture.update(|view, _, cx| view.reveal_conversation_item(&id, 1, true, cx))?;
    fixture.frame()?;
    if !binary {
        diffs::wait_ready(fixture)?;
    }
    Ok(())
}

pub(super) fn check() -> Result<()> {
    let new = || {
        Fixture::new(
            "markdown-tour",
            0.,
            size(px(1080.), px(760.)),
            ThemeMode::Light,
        )
    };
    let mut fixture = new()?;
    timeline::apply(&mut fixture, vec![opening()])?;
    for (name, cause) in REFUSALS {
        timeline::apply(
            &mut fixture,
            vec![ThreadEvent::DelegationChanged {
                delegation: DelegationId((*name).into()),
                state: DelegationState::Rejected {
                    error: DelegationError {
                        refusal: Some(*cause),
                        ..Default::default()
                    },
                },
            }],
        )?;
    }
    fixture.frame()?;
    let expected = fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            let copy = tab.copy.borrow();
            copy.items()
                .iter()
                .filter(|item| matches!(item, Item::Delegation(_)))
                .count()
                == REFUSALS.len()
        })
    });
    if !expected {
        return Err("a refusal with no prior request was omitted".into());
    }
    let mut diff = new()?;
    structured_diff(&mut diff, false)?;
    diff.click(("copy-diff", 0usize))?;
    let exact = diff.window(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))?;
    if !exact.is_some_and(|patch| {
        patch.starts_with("@@ -21,2 +21,2 @@")
            && patch.matches("\\ No newline at end of file").count() == 2
    }) {
        return Err(
            "Copy diff did not preserve the supplied coordinates and end-of-file markers".into(),
        );
    }
    let mut binary = Fixture::new(
        "markdown-tour",
        0.,
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    structured_diff(&mut binary, true)?;
    if !binary.window(|window, _| {
        let name = window.find(("binary-name", 0usize));
        let description = window.find(("binary-description", 0usize));
        name.visible()
            && name.label() == Some("diagram.png")
            && description
                .label()
                .is_some_and(|label| label.contains("4512 bytes"))
    })? {
        return Err("the binary row hid the file name or its exact size".into());
    }
    check_rebind(new()?)?;
    terminal::copy_output_names_the_omission()?;
    saved_text::opens_in_parts()?;
    diffs::check_handover()?;
    log::info!(
        "Contract checks passed for {} refusal causes, supplied diff, binary row and working folder rebind.",
        REFUSALS.len()
    );
    Ok(())
}

fn check_rebind(mut fixture: Fixture) -> Result<()> {
    let id = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no thread for rebind")?;
    let scratch = std::env::temp_dir().join(format!("avcode-rebind-{}", std::process::id()));
    std::fs::create_dir(&scratch)?;
    let result = (|| {
        fixture.update(|view, _, cx| view.snapshot_rebind(&id, scratch.clone(), cx))?;
        fixture.wait(
            "rebound folder, reset session and regrouped summary",
            |view| {
                view.active_tab().is_some_and(|tab| {
                    let copy = tab.copy.borrow();
                    let rebound = copy.items().iter().any(|item| {
                    matches!(item, Item::WorkingFolderRebound(path) if Path::new(path) == scratch)
                });
                    let reset = copy
                        .items()
                        .iter()
                        .any(|item| matches!(item, Item::HarnessSessionReset));
                    rebound
                        && reset
                        && view
                            .delegation_summary(&tab.info.id)
                            .is_some_and(|summary| {
                                summary
                                    .working_directory
                                    .as_deref()
                                    .is_some_and(|path| Path::new(path) == scratch)
                            })
                })
            },
        )
    })();
    std::fs::remove_dir(&scratch)?;
    result
}
