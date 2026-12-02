//! Prepared shell summaries and off-screen keyboard checks.

use std::time::{SystemTime, UNIX_EPOCH};

use avcode_engine::EngineConfig;
use avcode_events::{
    DriverSpec, EngineEvent, PendingPermissionSummary, PermissionId, PermissionMode,
    PermissionOption, PermissionOptionId, PermissionOptionKind, Seq, ThreadActivity, ThreadId,
    ThreadInfo, ThreadSummary, ToolCallId,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::size;
use gpui_kit::test::TestWindowExt as _;

use super::{Fixture, Result, scenes};
use crate::{preferences, theme};

mod lifecycle;
mod loaded;
pub(super) mod outcomes;
pub(super) mod recovery_checks;
mod regressions;
mod scroll;
pub(super) mod setting_checks;
mod sidebar_controls;
pub(super) mod writer_waits;

pub(super) use sidebar_controls::check as sidebar_controls;

#[derive(Clone, Copy)]
pub(super) enum Scene {
    Many,
    Collapsed,
    Hidden,
    Resized,
    Focused,
    Switcher,
    NoResults,
    Attention,
    Quiet,
    Archive,
    Rename,
    Delete,
    BusyDelete,
    FastStart,
    Settings,
    MissingFolder,
    ListFailure,
    LongTitles,
    MissingFolders,
}

pub(super) const SCENES: &[(&str, Scene)] = &[
    ("shell-many", Scene::Many),
    ("shell-collapsed", Scene::Collapsed),
    ("shell-hidden", Scene::Hidden),
    ("shell-resized", Scene::Resized),
    ("shell-focus", Scene::Focused),
    ("shell-switcher", Scene::Switcher),
    ("shell-switcher-no-results", Scene::NoResults),
    ("shell-attention", Scene::Attention),
    ("shell-quiet", Scene::Quiet),
    ("shell-archive", Scene::Archive),
    ("shell-rename", Scene::Rename),
    ("shell-delete", Scene::Delete),
    ("shell-busy-delete", Scene::BusyDelete),
    ("shell-fast-start", Scene::FastStart),
    ("shell-settings", Scene::Settings),
    ("shell-missing-folder", Scene::MissingFolder),
    ("shell-list-failure", Scene::ListFailure),
    ("shell-long-titles", Scene::LongTitles),
    ("shell-missing-folders", Scene::MissingFolders),
];

/// Moves the keyboard cursor to the eighth row and asks to delete it.
const DELETE_KEYS: [&str; 9] = [
    "f6",
    "down",
    "down",
    "down",
    "down",
    "down",
    "down",
    "down",
    "cmd-backspace",
];

const FIRST_FOLDER: &str = "/Projects/Operations/weekly-reports";
const SECOND_FOLDER: &str = "/Archive/Research/weekly-reports";

impl Scene {
    pub(super) fn play(self, fixture: &mut Fixture) -> Result<()> {
        fixture.wait(
            "initial thread listing",
            crate::view::WorkspaceView::sidebar_idle,
        )?;
        if !matches!(
            self,
            Self::Quiet | Self::MissingFolder | Self::ListFailure | Self::LongTitles
        ) {
            feed(fixture)?;
        }
        self.act(fixture)?;
        fixture.frame().map(|_| ())
    }

    /// The step that brings the fed shell into the scene's state.
    fn act(self, fixture: &mut Fixture) -> Result<()> {
        match self {
            Self::Many => {}
            Self::Collapsed => {
                preference(
                    fixture,
                    preferences::Change::ToggleFolder(Some(FIRST_FOLDER.into())),
                )?;
                preference(
                    fixture,
                    preferences::Change::ToggleFolder(Some(SECOND_FOLDER.into())),
                )?;
            }
            Self::Hidden => press(fixture, &["cmd-b"])?,
            Self::Resized => preference(
                fixture,
                preferences::Change::SidebarWidth(theme::SIDEBAR_WIDE),
            )?,
            Self::Focused => press(
                fixture,
                &["f6", "down", "down", "down", "down", "down", "down"],
            )?,
            Self::Switcher => {
                press(fixture, &["cmd-k"])?;
                fixture.window(|window, cx| window.input("codex reports", cx))?;
                press(fixture, &["down"])?;
            }
            Self::NoResults => {
                press(fixture, &["cmd-k"])?;
                fixture.window(|window, cx| window.input("no matching title", cx))?;
            }
            Self::Attention | Self::Quiet => fixture.click("needs-you")?,
            Self::Archive => fixture.click("archived-threads")?,
            Self::Rename => press(fixture, &["f6", "down", "f2"])?,
            Self::Delete => press(fixture, &DELETE_KEYS)?,
            Self::BusyDelete => press(fixture, &["f6", "down", "cmd-backspace"])?,
            Self::FastStart => {
                preference(
                    fixture,
                    preferences::Change::Started(FIRST_FOLDER.into(), demo()),
                )?;
                preference(
                    fixture,
                    preferences::Change::Started(SECOND_FOLDER.into(), demo()),
                )?;
                press(fixture, &["cmd-n"])?;
                fixture.window(|window, cx| {
                    window.input("Compare the last two weekly reports.", cx);
                })?;
            }
            Self::Settings => {
                fixture.click("sidebar-settings")?;
                press(fixture, &["down"])?;
            }
            Self::MissingFolder => missing_folder(fixture)?,
            Self::ListFailure => list_failure(fixture)?,
            Self::LongTitles => long_titles(fixture)?,
            Self::MissingFolders => fixture.update(|view, _, cx| {
                view.set_snapshot_folder_probe(
                    |path| path != std::path::Path::new(SECOND_FOLDER),
                    cx,
                );
            })?,
        }
        Ok(())
    }
}

fn list_failure(fixture: &mut Fixture) -> Result<()> {
    start_with_prompt(fixture, "Review the release notes")?;
    let mut previous = make_summary(6, 1_700_000_000_000);
    previous.working_directory = None;
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged { summary: previous }],
            window,
            cx,
        );
        view.fail_snapshot_list(window, cx);
    })
}

fn long_titles(fixture: &mut Fixture) -> Result<()> {
    let id = start_with_prompt(fixture, "Review the large report")?;
    let mut summary = make_summary(0, 1_700_000_000_000);
    summary.info.id = id;
    summary.info.driver = demo();
    summary.title = format!("مراجعة 👩‍💻 e\u{301} {}", "x".repeat(160));
    summary.activity = ThreadActivity::Idle;
    summary.pending_permissions.clear();
    summary.working_directory = Some(format!(
        "/Projects/{}/مراجعة 👩‍💻 e\u{301} weekly-reports",
        "x".repeat(110)
    ));
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged { summary }],
            window,
            cx,
        );
    })?;
    preference(fixture, preferences::Change::SidebarWidth(180))
}

fn missing_folder(fixture: &mut Fixture) -> Result<()> {
    let id = start_with_prompt(fixture, "Review the weekly report")?;
    let mut summary = make_summary(0, 1_700_000_000_000);
    summary.info.id = id.clone();
    summary.info.driver = demo();
    summary.title = "Review the weekly report".into();
    summary.activity = ThreadActivity::Idle;
    summary.pending_permissions.clear();
    summary.working_directory = Some(
        std::env::temp_dir()
            .join("avcode-snapshot-moved")
            .to_string_lossy()
            .into_owned(),
    );
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged { summary }],
            window,
            cx,
        );
        view.mark_snapshot_folder_missing(&id);
    })?;
    Ok(())
}

fn demo() -> DriverSpec {
    DriverSpec::Scripted {
        script: "markdown-tour".into(),
    }
}

fn feed(fixture: &mut Fixture) -> Result<()> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        });
    let threads = (0..640)
        .map(|index| make_summary(index, now))
        .map(|summary| EngineEvent::ThreadSummaryChanged { summary })
        .collect();
    fixture.update(|view, window, cx| view.apply_batch(threads, window, cx))?;
    fixture.frame().map(|_| ())
}

pub(super) fn make_summary(index: u64, now: u64) -> ThreadSummary {
    let working_folder = match index {
        0..=7 => FIRST_FOLDER.into(),
        8..=13 => SECOND_FOLDER.into(),
        _ => format!(
            "/Projects/Release/quarter-{:02}/review-packets-and-local-replay-fixtures",
            index / 35 + 1
        ),
    };
    let parent = match index {
        1..=5 => Some(index - 1),
        7 => Some(6),
        10 => Some(9),
        _ => None,
    };
    let title = match index {
        0 => "Review weekly reports and confirm the reconciliation totals".into(),
        1 => "Check the permissions on the new replay fixtures".into(),
        2 => "Summarize the findings for the operations review".into(),
        3 => "Read the previous run and check why the retry stopped".into(),
        4 => "Compare the previous and current totals".into(),
        5 => "Verify sequence boundaries in the follow-up".into(),
        6 => "Prepare changelog for the weekly cut".into(),
        7 => "Confirm the test recordings are complete".into(),
        8 => "Review last month’s import".into(),
        9 => "Reconcile the archived reports".into(),
        10 => "Check the archived source notes".into(),
        _ => format!("Review local replay case {index}"),
    };
    let mut summary = ThreadSummary::new(
        ThreadInfo {
            id: id(index),
            parent: parent.map(id),
            driver: match index % 4 {
                0 | 1 => DriverSpec::Codex,
                2 => DriverSpec::Claude,
                _ => DriverSpec::Antigravity,
            },
        },
        title,
        now.saturating_sub(index * 183_000 + 120_000),
    );
    summary.working_directory = Some(working_folder);
    summary.permission_mode = if index == 0 {
        PermissionMode::FullAccess
    } else {
        PermissionMode::Ask
    };
    summary.pinned = matches!(index, 0 | 11);
    summary.archived = matches!(index, 9 | 10);
    summary.unread = matches!(index, 2 | 4 | 8);
    summary.activity = match index {
        0 | 8 => ThreadActivity::WaitingForPermission,
        1 => ThreadActivity::Running,
        2 => ThreadActivity::Failed,
        3 => ThreadActivity::Interrupted,
        _ => ThreadActivity::Idle,
    };
    if index == 0 {
        summary.pending_permissions = vec![
            request("review", "Write the weekly reconciliation summary", 4),
            request("report", "Update the totals in the report", 5),
        ];
    } else if index == 8 {
        summary.pending_permissions = vec![request("import", "Replace the draft import notes", 5)];
    }
    summary
}

fn id(index: u64) -> ThreadId {
    ThreadId::new(format!("sidebar-example-{index}"))
}

fn request(id: &str, title: &str, seq: u64) -> PendingPermissionSummary {
    let option = |id: &str, label: &str, kind| PermissionOption {
        id: PermissionOptionId::new(id),
        label: label.into(),
        kind,
    };
    PendingPermissionSummary {
        id: PermissionId::new(id),
        tool_call: ToolCallId::new(id),
        title: title.into(),
        seq: Seq(seq),
        subagent: None,
        options: vec![
            option("allow", "Allow once", PermissionOptionKind::AllowOnce),
            option("reject", "Reject", PermissionOptionKind::RejectOnce),
        ],
    }
}

fn preference(fixture: &mut Fixture, change: preferences::Change) -> Result<()> {
    fixture.update(|view, window, cx| view.set_snapshot_pref(change, window, cx))?;
    fixture.frame().map(|_| ())
}

pub(super) fn keyboard() -> Result<()> {
    let mut fixture = Fixture::with_config(
        EngineConfig::default().script_delay_factor(0.0),
        size(theme::MIN_WIDTH, theme::MIN_HEIGHT),
        ThemeMode::Dark,
    )?;
    let first = start_with_prompt(&mut fixture, "Verify the storage tests")?;
    let second = start_with_prompt(&mut fixture, "Review spelling")?;

    press(&mut fixture, &["cmd-k", "down", "tab"])?;
    if !fixture.window(|window, _| {
        window
            .try_find(("switcher-result", 1usize))
            .is_some_and(|result| result.visible() && result.focused() == Some(true))
    })? {
        return Err("the switcher result did not receive keyboard focus".into());
    }
    press(&mut fixture, &["enter"])?;
    wait_active(&mut fixture, &first)?;
    press(&mut fixture, &["cmd-["])?;
    wait_active(&mut fixture, &second)?;
    press(&mut fixture, &["cmd-k"])?;
    fixture.window(|window, cx| window.input("storage tests", cx))?;
    press(&mut fixture, &["enter"])?;
    wait_active(&mut fixture, &first)?;
    press(&mut fixture, &["cmd-["])?;
    wait_active(&mut fixture, &second)?;
    press(&mut fixture, &["cmd-]"])?;
    wait_active(&mut fixture, &first)?;
    press(&mut fixture, &["cmd-k", "escape", "f6", "home"])?;
    if fixture.read(|view| view.snapshot_cursor()) != Some(0) {
        return Err("the sidebar cursor did not return to the folder header".into());
    }
    press(&mut fixture, &["down", "down"])?;
    if fixture.read(|view| view.snapshot_cursor()) != Some(2) {
        return Err("keyboard movement did not reach the second thread".into());
    }
    press(&mut fixture, &["f2"])?;
    fixture.window(|window, cx| window.input("Storage test report", cx))?;
    press(&mut fixture, &["enter"])?;
    fixture.wait("saved rename", |view| {
        view.thread_rows().is_some_and(|rows| {
            rows.iter().any(|row| {
                row.summary.title == "Storage test report" && row.summary.title_is_manual
            })
        })
    })?;
    let renamed = fixture
        .read(|view| {
            view.thread_rows()?
                .iter()
                .find(|row| row.summary.title == "Storage test report")
                .map(|row| row.summary.info.id.clone())
        })
        .ok_or("missing manually renamed thread")?;
    // The field takes a title up to the limit, counted in characters, and
    // no character past it.
    let longest = "é".repeat(avcode_events::MAX_THREAD_TITLE_CHARS);
    press(&mut fixture, &["f2"])?;
    fixture.window(|window, cx| window.input(&longest, cx))?;
    fixture.window(|window, cx| window.input("x", cx))?;
    press(&mut fixture, &["enter"])?;
    fixture.wait("rename at the title limit", |view| {
        view.delegation_summary(&renamed)
            .is_some_and(|summary| summary.title == longest)
    })?;
    press(&mut fixture, &["f2", "backspace", "enter"])?;
    fixture.wait("blank rename restoring the original title", |view| {
        view.delegation_summary(&renamed).is_some_and(|summary| {
            !summary.title_is_manual
                && !summary.title.is_empty()
                && summary.title != "Storage test report"
        })
    })?;
    virtual_list_keyboard(&mut fixture)?;
    lifecycle::verify()?;
    log::info!("Shell keyboard and thread lifecycle checks passed at the minimum window size");
    Ok(())
}

pub(super) fn verify_edges() -> Result<()> {
    regressions::verify()?;
    loaded::verify()?;
    scroll::verify()?;
    super::exercise::selection()
}

pub(super) fn verify_terminal_scroll() -> Result<()> {
    scroll::terminal::verify()
}

fn virtual_list_keyboard(fixture: &mut Fixture) -> Result<()> {
    feed(fixture)?;
    press(fixture, &["f6", "end"])?;
    let last = format!("sidebar-{}", id(639));
    if fixture.window(|window, _| window.try_find(last).is_some_and(|row| row.visible()))? {
        Ok(())
    } else {
        Err("End did not scroll to the final virtual row".into())
    }
}

fn start_with_prompt(fixture: &mut Fixture, prompt: &str) -> Result<ThreadId> {
    let previous = fixture.read(|view| view.active_tab().map(|tab| tab.info.id.clone()));
    press(fixture, &["cmd-n"])?;
    fixture.prompt(prompt)?;
    fixture.wait("first message in the new thread", |view| {
        view.active_tab()
            .is_some_and(|tab| Some(&tab.info.id) != previous.as_ref())
            && scenes::ended(view)
    })?;
    fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("missing thread".into())
}

fn wait_active(fixture: &mut Fixture, id: &ThreadId) -> Result<()> {
    fixture.wait("active thread", |view| {
        view.active_tab().is_some_and(|tab| &tab.info.id == id)
    })
}

fn press(fixture: &mut Fixture, keys: &[&str]) -> Result<()> {
    for key in keys {
        fixture.window(|window, cx| window.press(key, cx))?;
        fixture.frame()?;
    }
    Ok(())
}
