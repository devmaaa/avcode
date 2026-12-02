//! The design's demo content: two working folders, seven threads with their
//! times and states, the open thread's conversation, two waiting requests
//! and the person's draft.

use std::path::PathBuf;

use avcode_events::{
    DiscoveryResult, DriverSpec, EngineEvent, Harness, HarnessDiscovery, Installation, LoginState,
    PendingPermissionSummary, PermissionId, PermissionOption, PermissionOptionId,
    PermissionOptionKind, PermissionTarget, Seq, StopReason, ThreadActivity, ThreadEvent, ThreadId,
    ThreadInfo, ThreadSummary, ToolCall, ToolCallId, ToolKind, ToolStatus, VersionState,
};

use crate::preferences;
use crate::snapshots::{Fixture, Result};

/// The scenes' clock, so every time in the sidebar reads as in the design.
pub(super) const NOW: u64 = 1_800_000_000_000;
pub(super) const DRAFT: &str = "Also verify dark etched seam contrast on 1x and 2x Retina…";
/// The navigator's home folders and whether each has subfolders.
pub(super) const HOME_FOLDERS: &[(&str, bool)] = &[
    ("Applications", false),
    ("Desktop", true),
    ("dev", true),
    ("Documents", true),
    ("Downloads", false),
    ("Library", false),
    ("Movies", false),
];

pub(super) const AVCODE: &str = "/Projects/avcode";
pub(super) const KTAV: &str = "/Projects/ktav-design";
pub(super) const MINUTE: u64 = 60_000;

const PROMPT: &str = "Calibrate our etched seams for Dark mode so every horizontal & vertical \
groove reads cleanly and consistently across the entire Porcelain frame.";
const REPLY: &str = "Every `TextureSeparator` now renders as a deep `1px` black groove + subtle \
`1px` anodized catch-light (`rgba(0,0,0,0.92)` + `rgba(255,255,255,0.045)` in Dark mode) — \
darker, calmer, and machined across every horizontal seam, vertical rail, and `+` intersection.";
const COMMAND: &str = "scripts/check.sh --package avcode-app --snapshots design\n\
cargo test -p avcode-app theme::contrast -- --nocapture";

/// The folder the navigator opens in, shown as `~`.
pub(super) fn home() -> PathBuf {
    PathBuf::from("/Projects/home")
}

/// The open thread's conversation: the person's message, the reply and its
/// tool call, then either the turn's end or two waiting requests.
pub(super) fn conversation(waiting: bool) -> Vec<ThreadEvent> {
    let mut step = ToolCall::new(ToolCallId::new("step"), "Done · 2 notes", ToolKind::Execute);
    step.status = ToolStatus::Completed;
    let mut events = vec![
        ThreadEvent::UserMessage {
            text: PROMPT.into(),
        },
        ThreadEvent::MessageChunk { text: REPLY.into() },
        ThreadEvent::ToolCall(step),
    ];
    if waiting {
        events.extend(request(
            "run",
            "Run a command",
            ToolKind::Execute,
            PermissionTarget::CommandLine {
                command: COMMAND.into(),
            },
        ));
        events.extend(request(
            "edit",
            "Edit a file",
            ToolKind::Edit,
            PermissionTarget::Path {
                path: "crates/app/src/theme/tokens.rs".into(),
            },
        ));
    } else {
        events.push(ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Completed,
            detail: None,
        });
    }
    events
}

fn request(id: &str, title: &str, kind: ToolKind, target: PermissionTarget) -> [ThreadEvent; 2] {
    let tool = ToolCallId::new(format!("tool-{id}"));
    let option = |suffix: &str, label: &str, kind| PermissionOption {
        id: PermissionOptionId::new(format!("{id}-{suffix}")),
        label: label.into(),
        kind,
    };
    [
        ThreadEvent::ToolCall(ToolCall::new(tool.clone(), title, kind)),
        ThreadEvent::PermissionRequest {
            target: Some(target),
            id: PermissionId::new(id),
            tool_call: tool,
            options: vec![
                option("once", "Allow once", PermissionOptionKind::AllowOnce),
                option(
                    "thread",
                    "Allow in thread",
                    PermissionOptionKind::AllowAlways,
                ),
                option("deny", "Deny once", PermissionOptionKind::RejectOnce),
            ],
            // A thread grant is offered for an exact command only.
            grant: (kind == ToolKind::Execute).then(|| COMMAND.to_owned()),
            subagent: None,
        },
    ]
}

struct Row {
    id: &'static str,
    title: &'static str,
    driver: DriverSpec,
    parent: Option<&'static str>,
    folder: &'static str,
    minutes: u64,
    activity: ThreadActivity,
    unread: bool,
}

const fn row(
    id: &'static str,
    title: &'static str,
    driver: DriverSpec,
    (parent, folder): (Option<&'static str>, &'static str),
    (minutes, activity, unread): (u64, ThreadActivity, bool),
) -> Row {
    Row {
        id,
        title,
        driver,
        parent,
        folder,
        minutes,
        activity,
        unread,
    }
}

fn rows() -> [Row; 6] {
    use ThreadActivity::{Idle, Running, WaitingForPermission};
    [
        row(
            "modular-dock",
            "Modular constructor dock",
            DriverSpec::Claude,
            (None, AVCODE),
            (0, WaitingForPermission, false),
        ),
        row(
            "contrast-audit",
            "Contrast audit on dark tokens",
            DriverSpec::Codex,
            (Some("modular-dock"), AVCODE),
            (1, Running, false),
        ),
        row(
            "wake-receipts",
            "Delegation wake receipts",
            DriverSpec::Codex,
            (None, AVCODE),
            (3, Running, false),
        ),
        row(
            "unknown-field",
            "Unknown harness field fallback",
            DriverSpec::Claude,
            (None, AVCODE),
            (42, Idle, false),
        ),
        row(
            "etched-dark",
            "Etched separator dark calibration",
            DriverSpec::Claude,
            (None, KTAV),
            (6, WaitingForPermission, false),
        ),
        row(
            "radius-audit",
            "Concentric radius audit",
            DriverSpec::Antigravity,
            (None, KTAV),
            (120, Idle, true),
        ),
    ]
}

fn summary(row: &Row, id: ThreadId) -> ThreadSummary {
    let time = NOW - row.minutes * MINUTE;
    let mut summary = ThreadSummary::new(
        ThreadInfo {
            id,
            parent: row.parent.map(ThreadId::new),
            driver: row.driver.clone(),
        },
        row.title.into(),
        time,
    );
    summary.working_directory = Some(row.folder.into());
    summary.activity = row.activity;
    summary.unread = row.unread;
    summary.activity_order = time;
    if row.activity == ThreadActivity::WaitingForPermission {
        summary.pending_permissions = vec![pending(row.id)];
    }
    summary
}

fn pending(id: &str) -> PendingPermissionSummary {
    PendingPermissionSummary {
        id: PermissionId::new(format!("{id}-request")),
        tool_call: ToolCallId::new(format!("{id}-tool")),
        title: "Run a command".into(),
        seq: Seq(4),
        subagent: None,
        options: vec![PermissionOption {
            id: PermissionOptionId::new("allow"),
            label: "Allow once".into(),
            kind: PermissionOptionKind::AllowOnce,
        }],
    }
}

/// The sidebar's threads, the open one among them as the selected child.
pub(super) fn sidebar(fixture: &mut Fixture) -> Result<()> {
    let open = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("the open thread")?;
    let mut summaries: Vec<ThreadSummary> = rows()
        .iter()
        .map(|row| summary(row, ThreadId::new(row.id)))
        .collect();
    let mut selected = summary(
        &row(
            "",
            "Snapshot baseline diff",
            DriverSpec::Antigravity,
            (Some("modular-dock"), AVCODE),
            (4, ThreadActivity::Idle, false),
        ),
        open,
    );
    if let Some((permissions, questions)) = fixture.read(|view| {
        let summary = view.delegation_summary(&selected.info.id)?;
        Some((
            summary.pending_permissions.clone(),
            summary.pending_questions.clone(),
        ))
    }) {
        selected.pending_permissions = permissions;
        selected.pending_questions = questions;
        if !selected.pending_permissions.is_empty() {
            selected.activity = ThreadActivity::WaitingForPermission;
        }
    }
    selected.model = Some(super::catalogues::MODEL.into());
    selected.reasoning_level = Some(super::catalogues::LEVEL.into());
    summaries.push(selected);
    fixture.update(|view, window, cx| {
        view.apply_batch(
            summaries
                .into_iter()
                .map(|summary| EngineEvent::ThreadSummaryChanged { summary })
                .collect(),
            window,
            cx,
        );
    })?;
    fixture.frame().map(|_| ())
}

/// The New Thread screen's recent folders: the design's two.
pub(super) fn recent_folders(fixture: &mut Fixture) -> Result<()> {
    for folder in [KTAV, AVCODE] {
        fixture.update(|view, window, cx| {
            view.set_snapshot_pref(
                preferences::Change::Started(folder.into(), DriverSpec::Claude),
                window,
                cx,
            );
        })?;
    }
    Ok(())
}

/// The three harnesses as the design shows them: Claude Code and Codex
/// signed in, Antigravity waiting for its sign-in.
pub(super) fn discovery(fixture: &mut Fixture) -> Result<()> {
    let found = |harness, path: &str, version: &str, login| HarnessDiscovery {
        harness,
        installations: vec![Installation {
            real_path: PathBuf::from(path),
            executable: PathBuf::from(path),
            version: VersionState::Known {
                version: version.into(),
            },
            login,
            readiness: crate::snapshots::thread_setup::prepared_readiness(login),
        }],
        ..HarnessDiscovery::default()
    };
    let signed_in = || LoginState::SignedIn {
        kind: Default::default(),
    };
    let harnesses = vec![
        found(
            Harness::ClaudeCode,
            "/usr/local/bin/claude",
            "2.1.14",
            signed_in(),
        ),
        found(
            Harness::Codex,
            "/opt/homebrew/bin/codex",
            "0.48.0",
            signed_in(),
        ),
        found(
            Harness::Antigravity,
            "/opt/homebrew/bin/agy",
            "1.8.2",
            LoginState::NotSignedIn,
        ),
    ];
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::DiscoveryFinished {
                result: DiscoveryResult::Completed {
                    harnesses,
                    warning: None,
                },
            }],
            window,
            cx,
        );
    })
}
