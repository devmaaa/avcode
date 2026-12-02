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
/// Held through the shutdown's wait, written right after, before exit.
const LATE: &str = "setting-late";
/// A pin and a folder's harness, both held.
const TWO: &str = "setting-two";
const FOLDER: &str = "/prepared/work";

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
            "setting written late",
            setting_at_exit(&scratch.join("late"), LATE),
        )?;
        named(
            "two settings at exit",
            setting_at_exit(&scratch.join("two"), TWO),
        )?;
        named(
            "quit names both settings",
            quit_names_every_setting(&scratch.join("every")),
        )?;
        named(
            "discard drops the setting",
            discard_drops_the_setting(&scratch.join("discard")),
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
    let held = (case != FREE).then(|| {
        crate::data::PREFERENCES_STALL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    });
    pin(&mut fixture, "/prepared/latest")?;
    if case == TWO {
        folder_harness(&mut fixture)?;
    }
    if held.is_none() {
        fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    }
    fixture.update(|view, _, _| view.snapshot_shutdown_drafts())?;
    if case == LATE {
        // The writer finishes after the wait, while the process still runs.
        drop(held);
        fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    }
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
    if case == LATE {
        // An unrelated setting written before Settings opens.
        fixture.window(|window, cx| window.press("cmd-b", cx))?;
        fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    }
    fixture.update(|view, _, cx| view.snapshot_open_settings(cx))?;
    fixture.frame()?;
    let told = critical(&mut fixture) == Some(CriticalState::LostAtExit);
    let lost = case == HELD || case == TWO;
    if told != lost {
        return Err(format!("Settings told={told} for {case}").into());
    }
    if told {
        let shown = fixture.window(|window, _| window.try_find("critical-save").is_some())?;
        if !shown {
            return Err("Settings did not show the line".into());
        }
        let names = fixture.read(WorkspaceView::snapshot_critical_names);
        if case == TWO && !(names.contains("Codex") && names.contains(FOLDER)) {
            return Err(format!("Settings did not name every field: {names}").into());
        }
        // Seen and closed: gone, with nothing cleared by hand.
        fixture.update(|view, _, cx| view.snapshot_close_settings(cx))?;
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
    // The sidebar toggle's write is held until after the frame that still
    // paints "Not saved"; then it lands while the window is idle.
    let held = crate::data::PREFERENCES_STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    fixture.window(|window, cx| window.press("cmd-b", cx))?;
    fixture.frame()?;
    let painted = fixture.window(|window, _| window.try_find("retry-critical-save").is_some())?;
    drop(held);
    if !painted {
        return Err("the pin was not shown as not saved before its write".into());
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while PreferenceFile::open(path.clone()).value.harness_pins
        [avcode_events::Harness::Codex.index().unwrap_or(0)]
    .is_none()
    {
        if std::time::Instant::now() >= until {
            return Err("the held write never reached the disk".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // Idle: no forced frame. The write's own news repaints the window.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        fixture.cx.run_until_parked();
        fixture.window(|window, cx| window.simulate_next_frame(cx))?;
        let painted =
            fixture.window(|window, _| window.try_find("retry-critical-save").is_some())?;
        if !painted {
            break;
        }
        if std::time::Instant::now() >= until {
            return Err("\"Not saved\" stayed painted after the value reached the disk".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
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

fn folder_harness(fixture: &mut Fixture) -> Result<()> {
    let change =
        crate::preferences::Change::Started(FOLDER.into(), avcode_events::DriverSpec::Codex);
    fixture.update(|view, _, cx| view.snapshot_change_setting(change, cx))
}

/// With a pin and a folder's harness both still saving, the quit choice
/// names both.
fn quit_names_every_setting(folder: &Path) -> Result<()> {
    let (mut fixture, _) = workspace(folder, true)?;
    let shown = prompts(&mut fixture);
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    let held = crate::data::PREFERENCES_STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = (|| -> Result<String> {
        pin(&mut fixture, "/prepared/latest")?;
        folder_harness(&mut fixture)?;
        fixture.update(|view, window, cx| view.quit_after_saving(window, cx))?;
        fixture.wait("the drafts' phase over", |view| {
            !view.snapshot_draft_flush_out()
        })?;
        fixture.cx.advance_clock(PAST_BOUND);
        fixture.frame()?;
        answer(&mut fixture, &shown, 0)
    })();
    drop(held);
    let words = result?;
    if !(words.contains("Codex") && words.contains(FOLDER)) {
        return Err(format!("the quit choice did not name every setting: {words}").into());
    }
    Ok(())
}

/// "Quit without saving" drops the setting still saving: the shutdown
/// that follows does not wait on it, and it is never written; the value
/// already on disk stays.
fn discard_drops_the_setting(folder: &Path) -> Result<()> {
    let (mut fixture, _) = workspace(folder, true)?;
    let shown = prompts(&mut fixture);
    pin(&mut fixture, "/prepared/committed")?;
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    let held = crate::data::PREFERENCES_STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = (|| -> Result<std::time::Duration> {
        pin(&mut fixture, "/prepared/discarded")?;
        fixture.update(|view, window, cx| view.quit_after_saving(window, cx))?;
        fixture.wait("the drafts' phase over", |view| {
            !view.snapshot_draft_flush_out()
        })?;
        fixture.cx.advance_clock(PAST_BOUND);
        fixture.frame()?;
        answer(&mut fixture, &shown, 2)?;
        let started = std::time::Instant::now();
        fixture.update(|view, _, _| view.snapshot_shutdown_drafts())?;
        Ok(started.elapsed())
    })();
    drop(held);
    let waited = result?;
    if waited >= std::time::Duration::from_millis(150) {
        return Err(format!("the shutdown waited {waited:?} on a discarded setting").into());
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    let saved = PreferenceFile::open(folder.join("preferences"))
        .value
        .harness_pins[avcode_events::Harness::Codex.index().unwrap_or(0)]
    .clone();
    if saved.as_deref() != Some(Path::new("/prepared/committed")) {
        return Err(format!("the discarded setting was written: {saved:?}").into());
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
