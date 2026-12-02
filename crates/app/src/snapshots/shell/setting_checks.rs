//! The seventh check's cases, kept as regressions: a setting still saving
//! when the platform ends avcode (told once at the next start, or not at
//! all when it was written in time), "Not saved" that follows the file, a
//! quit choice that names what is actually unsaved, and the deletion
//! orderings of receipts, refusals, lag notices and removals.

use std::path::Path;

use avcode_engine::EngineConfig;
use avcode_events::{EngineEvent, RejectionKind};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use super::outcomes::{DRAFT, PAST_BOUND, reopen_drafts, type_draft, workspace};
use super::recovery_checks::{CHILD, CHILD_EXIT, answer, critical, pin, prompts};
use crate::data::PreferenceFile;
use crate::snapshots::{Fixture, Result};
use crate::view::{CriticalState, WorkspaceView};

const HELD: &str = "setting-held";
const FREE: &str = "setting-free";

pub(crate) fn check() -> Result<()> {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let scratch = std::env::temp_dir().join(format!("avcode-setting-checks-{unique}"));
    let result = (|| -> Result<()> {
        let named = |name: &str, result: Result<()>| {
            result.map_err(|error| format!("{name}: {error}").into())
        };
        named(
            "setting held at exit",
            setting_at_exit(&scratch.join("held"), HELD),
        )?;
        named(
            "setting written at exit",
            setting_at_exit(&scratch.join("free"), FREE),
        )?;
        named(
            "not saved follows the file",
            not_saved_follows_the_file(&scratch.join("line")),
        )?;
        named(
            "quit names the setting",
            second_quit_names_the_setting(&scratch.join("quit")),
        )?;
        named(
            "quit names both",
            quit_names_drafts_and_setting(&scratch.join("both")),
        )?;
        named(
            "deletion orderings",
            deletion_orderings(&scratch.join("delete")),
        )
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result?;
    log::info!(
        "a setting cut off at exit is told once, \"Not saved\" follows the file, the quit names what is unsaved"
    );
    Ok(())
}

/// The child process of [`setting_at_exit`]: a pin change, with the
/// preferences writer held (`setting-held`) or free, then the platform's
/// shutdown callback and an immediate exit.
pub(super) fn child(folder: &Path, case: &str) -> Result<()> {
    let (mut fixture, _) = workspace(folder, true)?;
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    let held = (case == HELD).then(|| {
        crate::data::PREFERENCES_STALL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    });
    pin(&mut fixture, "/prepared/latest")?;
    if held.is_none() {
        fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    }
    fixture.update(|view, _, _| view.snapshot_shutdown_drafts())?;
    std::process::exit(CHILD_EXIT);
}

/// The next start after a shutdown with a pin still saving says so once,
/// in Settings; after one where it was written in time, it says nothing.
fn setting_at_exit(folder: &Path, case: &str) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    let output = std::process::Command::new(std::env::current_exe()?)
        .arg(CHILD)
        .arg(folder)
        .arg(case)
        .output()?;
    if output.status.code() != Some(CHILD_EXIT) {
        return Err(format!("the shutdown process did not end as planned: {output:?}").into());
    }
    let drafts = reopen_drafts(folder)?;
    let mut fixture = Fixture::workspace_with_preferences(
        EngineConfig::default(),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
        false,
        PreferenceFile::open(folder.join("preferences")),
    )?;
    fixture.update(|view, _, _| view.use_drafts(drafts))?;
    fixture.update(|view, _, cx| view.snapshot_open_settings(cx))?;
    fixture.frame()?;
    let told = critical(&mut fixture) == Some(CriticalState::LostAtExit);
    if told != (case == HELD) {
        return Err(format!("Settings told={told} for {case}").into());
    }
    if told {
        let shown = fixture.window(|window, _| window.try_find("critical-save").is_some())?;
        if !shown {
            return Err("Settings did not show the line".into());
        }
        fixture.update(|view, _, cx| view.snapshot_close_settings(cx))?;
        fixture.update(|view, _, cx| view.snapshot_clear_critical(cx))?;
        fixture.update(|view, _, cx| view.snapshot_open_settings(cx))?;
        if critical(&mut fixture).is_some() {
            return Err("Settings said it more than once".into());
        }
    }
    Ok(())
}

/// A pin fails to save; the file becomes writable and an ordinary setting
/// is written, which writes the pin too: the line says saved, and Retry on
/// a value already on disk reports saved.
fn not_saved_follows_the_file(folder: &Path) -> Result<()> {
    let (mut fixture, _) = workspace(folder, true)?;
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    let path = folder.join("preferences");
    std::fs::remove_file(&path)?;
    std::fs::create_dir(&path)?;
    pin(&mut fixture, "/prepared/latest")?;
    fixture.wait("the pin not saved", |view| {
        matches!(
            view.snapshot_critical_save(),
            Some(CriticalState::NotSaved(_))
        )
    })?;
    std::fs::remove_dir(&path)?;
    fixture.window(|window, cx| window.press("cmd-b", cx))?;
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    fixture.frame()?;
    if critical(&mut fixture) != Some(CriticalState::Saved) {
        return Err(format!(
            "the line did not follow the file: {:?}",
            critical(&mut fixture)
        )
        .into());
    }
    fixture.update(|view, _, cx| view.retry_critical_save(cx))?;
    if critical(&mut fixture) != Some(CriticalState::Saved) {
        return Err("Retry on a value already on disk did not report it saved".into());
    }
    Ok(())
}

/// A second quit while only a pin is still saving names the setting, not
/// the drafts.
fn second_quit_names_the_setting(folder: &Path) -> Result<()> {
    let (mut fixture, _) = workspace(folder, true)?;
    let shown = prompts(&mut fixture);
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    let held = crate::data::PREFERENCES_STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = (|| -> Result<String> {
        pin(&mut fixture, "/prepared/latest")?;
        fixture.update(|view, window, cx| view.quit_after_saving(window, cx))?;
        fixture.wait("the drafts' phase over", |view| {
            !view.snapshot_draft_flush_out()
        })?;
        fixture.update(|view, window, cx| view.confirm_quit(window, cx))?;
        answer(&mut fixture, &shown, 0)
    })();
    drop(held);
    let title = result?;
    if !title.contains("setting") || title.contains("draft") {
        return Err(format!("the second quit asked about the wrong thing: {title}").into());
    }
    Ok(())
}

/// With drafts and a pin both unsaved, the choice names both.
fn quit_names_drafts_and_setting(folder: &Path) -> Result<()> {
    let (mut fixture, _) = workspace(folder, true)?;
    let shown = prompts(&mut fixture);
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    let drafts = crate::composer::drafts::STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let preferences = crate::data::PREFERENCES_STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = (|| -> Result<String> {
        pin(&mut fixture, "/prepared/latest")?;
        type_draft(&mut fixture, DRAFT)?;
        fixture.update(|view, window, cx| view.quit_after_saving(window, cx))?;
        fixture.cx.advance_clock(PAST_BOUND);
        fixture.frame()?;
        answer(&mut fixture, &shown, 0)
    })();
    drop(preferences);
    drop(drafts);
    let title = result?;
    if !title.contains("drafts and a setting") {
        return Err(format!("the choice did not name both: {title}").into());
    }
    Ok(())
}

/// Every ordering of receipts, refusals, lag notices and removals keeps the
/// text, and a held composer always says why.
fn deletion_orderings(folder: &Path) -> Result<()> {
    #[derive(Clone, Copy, Debug)]
    enum Step {
        Done,
        Refused,
        Lag,
        Removed,
        Settle,
    }
    use Step::{Done, Lag, Refused, Removed, Settle};
    let cases: &[&[Step]] = &[
        &[Refused, Settle],
        &[Lag, Refused, Settle],
        &[Refused, Lag, Settle],
        &[Refused, Settle, Lag, Settle],
        &[Done, Settle],
        &[Done, Removed, Settle],
        &[Done, Lag, Settle],
        &[Lag, Done, Removed, Settle],
        &[Done, Settle, Lag, Settle, Removed, Settle],
        &[Lag, Lag, Refused, Lag, Settle],
    ];
    for (index, steps) in cases.iter().enumerate() {
        let (mut fixture, thread) = workspace(&folder.join(index.to_string()), false)?;
        type_draft(&mut fixture, DRAFT)?;
        let request = fixture.update(|view, _, cx| view.snapshot_seed_sent_delete(&thread, cx))?;
        for step in *steps {
            let events = match step {
                Done => vec![EngineEvent::CommandCompleted { request }],
                Refused => vec![EngineEvent::CommandRejected {
                    thread: Some(thread.clone()),
                    request: Some(request),
                    kind: RejectionKind::Storage,
                    reason: "refused for the check".into(),
                }],
                Lag => vec![EngineEvent::ThreadStreamLagged],
                Removed => vec![EngineEvent::ThreadDeleted {
                    thread: thread.clone(),
                }],
                Settle => {
                    fixture.wait("the list", WorkspaceView::sidebar_idle)?;
                    fixture.cx.advance_clock(PAST_BOUND);
                    fixture.frame()?;
                    continue;
                }
            };
            fixture.update(|view, window, cx| view.apply_batch(events, window, cx))?;
            fixture.frame()?;
        }
        let held = fixture.read(|view| view.snapshot_deleting(&thread));
        let unconfirmed = fixture.read(|view| view.snapshot_deletion_unconfirmed(&thread));
        let live = fixture.read(|view| view.snapshot_saved_draft(&thread));
        let kept = fixture.read(|view| view.snapshot_recovered(&thread));
        if live != DRAFT && kept.as_deref() != Some(DRAFT) {
            return Err(format!("text lost in {steps:?}").into());
        }
        if held && !unconfirmed {
            return Err(format!("held without words in {steps:?}").into());
        }
    }
    Ok(())
}
