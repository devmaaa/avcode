//! The fifth check's cases, kept as regressions: a deletion decided only by
//! the thread list (a success receipt whose removal was lost, a deletion
//! that never answers), one quit tracked through the preferences' wait,
//! the platform's own termination with the draft store failing, and a
//! change that decides what runs, cut off mid-save.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use avcode_engine::{EngineConfig, Script};
use avcode_events::{DriverSpec, EngineEvent, Harness, ThreadId};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use crate::data::PreferenceFile;
use crate::preferences::Change;
use crate::snapshots::{Fixture, Result};
use crate::view::WorkspaceView;

const DRAFT: &str = "prepared text while checking quit";
const PAST_BOUND: Duration = Duration::from_millis(400);
/// The hidden command a check starts as a separate process.
pub(crate) const CRASH_CHILD: &str = "preferences-crash-child";
const CRASH_EXIT: i32 = 42;

pub(crate) fn check() -> Result<()> {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let scratch = std::env::temp_dir().join(format!("avcode-outcomes-{unique}"));
    let result = (|| -> Result<()> {
        let named = |name: &str, result: Result<()>| {
            result.map_err(|error| format!("{name}: {error}").into())
        };
        named("lagged deletion", lagged_deletion(&scratch.join("lagged")))?;
        named(
            "missing reply",
            missing_delete_reply(&scratch.join("missing")),
        )?;
        named("quit phase", quit_preference_phase(&scratch.join("phase")))?;
        named(
            "shutdown",
            shutdown_with_a_failing_store(&scratch.join("shutdown")),
        )?;
        named("preference crash", preference_crash(&scratch.join("crash")))
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result?;
    log::info!(
        "deletions wait for the list, one quit owns its waits, shutdown keeps unsaved drafts, a cut-off setting is told"
    );
    Ok(())
}

/// A workspace on a real draft store in `folder`, with one prepared thread
/// open; preferences there too when asked.
fn workspace(folder: &Path, preferences: bool) -> Result<(Fixture, ThreadId)> {
    std::fs::create_dir_all(folder)?;
    let (mut engine, _) =
        avcode_engine::start(EngineConfig::default().database_path(folder.join("lease.sqlite3")))?;
    let lease = engine
        .take_data_folder_lease()
        .ok_or("missing scratch lease")?;
    let drafts = crate::composer::drafts::DraftFile::open(&folder.join("drafts"), lease)?;
    let mut fixture = Fixture::workspace_with_preferences(
        EngineConfig::default().script("prepared", Script::new()),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
        false,
        if preferences {
            PreferenceFile::open(folder.join("preferences"))
        } else {
            PreferenceFile::default()
        },
    )?;
    fixture.update(|view, _, _| view.use_drafts(drafts))?;
    let thread = fixture.start("prepared", None)?;
    fixture.open(&thread)?;
    Ok((fixture, thread))
}

fn type_draft(fixture: &mut Fixture, text: &str) -> Result<()> {
    fixture.update(|view, window, cx| view.snapshot_type_draft(text, window, cx))
}

/// The engine's receipt survived an overflow, its removal did not. The
/// receipt releases nothing while the thread is listed; the removal, when
/// it comes, keeps the text that was there.
fn lagged_deletion(folder: &Path) -> Result<()> {
    let (mut fixture, thread) = workspace(folder, false)?;
    type_draft(&mut fixture, DRAFT)?;
    let request = fixture.update(|view, _, cx| view.snapshot_seed_sent_delete(&thread, cx))?;
    fixture.update(|view, window, cx| {
        view.apply_batch(vec![EngineEvent::CommandCompleted { request }], window, cx);
    })?;
    if !fixture.read(|view| view.saved_thread(&thread) && view.snapshot_deleting(&thread)) {
        return Err("a success receipt reopened the composer while the thread was listed".into());
    }
    type_draft(&mut fixture, "typed after the receipt")?;
    if fixture.read(|view| view.snapshot_saved_draft(&thread)) != DRAFT {
        return Err("the held composer accepted text".into());
    }
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadDeleted {
                thread: thread.clone(),
            }],
            window,
            cx,
        );
    })?;
    if fixture
        .read(|view| view.snapshot_recovered(&thread))
        .as_deref()
        != Some(DRAFT)
    {
        return Err("the removal erased the draft instead of keeping it".into());
    }
    Ok(())
}

/// No answer while the stream stays open: past the bound the closed
/// composer says so and offers Check again; the drafts stay as they were.
fn missing_delete_reply(folder: &Path) -> Result<()> {
    let (mut fixture, thread) = workspace(folder, false)?;
    let neighbor = fixture.start("prepared", None)?;
    fixture.open(&thread)?;
    type_draft(&mut fixture, DRAFT)?;
    fixture.update(|view, _, cx| view.snapshot_seed_sent_delete(&thread, cx))?;
    fixture.open(&neighbor)?;
    type_draft(&mut fixture, "other thread")?;
    fixture.open(&thread)?;
    fixture.cx.advance_clock(Duration::from_secs(30));
    fixture.frame()?;
    let words = fixture.read(|view| view.snapshot_composer_notice());
    if !fixture.read(|view| view.snapshot_deletion_unconfirmed(&thread))
        || !words.is_some_and(|words| words.contains("hasn’t confirmed this deletion"))
        || !fixture.window(|window, _| window.try_find("check-deletion").is_some())?
    {
        return Err("an unanswered deletion left the composer closed with no words".into());
    }
    if fixture.read(|view| view.snapshot_saved_draft(&thread)) != DRAFT
        || fixture.read(|view| view.snapshot_saved_draft(&neighbor)) != "other thread"
    {
        return Err("a draft changed while the deletion had no answer".into());
    }
    // Check again asks for a list: the engine never had this deletion, so
    // the thread is listed and the composer stays closed and says so.
    fixture.click("check-deletion")?;
    fixture.wait("the list after Check again", WorkspaceView::sidebar_idle)?;
    if !fixture.read(|view| view.snapshot_deleting(&thread) && view.saved_thread(&thread)) {
        return Err("Check again released a deletion the list could not decide".into());
    }
    Ok(())
}

/// One quit through the preferences' wait: it still owns the quit, so a
/// second request asks at once and text typed meanwhile is never passed.
fn quit_preference_phase(folder: &Path) -> Result<()> {
    let (mut fixture, thread) = workspace(folder, true)?;
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    let held = crate::data::PREFERENCES_STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = (|| -> Result<()> {
        fixture.window(|window, cx| window.press("cmd-b", cx))?;
        fixture.update(|view, window, cx| view.quit_after_saving(window, cx))?;
        // The drafts' flush answers: the quit now waits for the preferences.
        fixture.wait("the drafts' phase to end", |view| {
            !view.snapshot_draft_flush_out()
        })?;
        if !fixture.read(|view| view.snapshot_quit().waiting) {
            return Err("the quit stopped tracking itself after the drafts were saved".into());
        }
        type_draft(&mut fixture, DRAFT)?;
        if fixture.read(WorkspaceView::allow_quit) {
            return Err("a quit waiting for the preferences let another start".into());
        }
        fixture.update(|view, window, cx| view.confirm_quit(window, cx))?;
        let state = fixture.read(WorkspaceView::snapshot_quit);
        if state.waiting || !state.asking {
            return Err(format!("a second quit request did not ask: {state:?}").into());
        }
        if fixture.read(|view| view.snapshot_saved_draft(&thread)) != DRAFT {
            return Err("the text typed during the quit was lost".into());
        }
        Ok(())
    })();
    drop(held);
    result?;
    // The preferences answer now; the quit they belonged to is no longer
    // the one in charge, so nothing ends the app behind the choice.
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        fixture.cx.advance_clock(PAST_BOUND);
        fixture.frame()?;
    }
    if !fixture.read(|view| view.snapshot_quit().asking) {
        return Err("an earlier phase's callback went past the choice".into());
    }
    Ok(())
}

/// The termination avcode cannot refuse, with the draft store locked: it
/// returns within the bound, and the unsaved draft is offered at the next
/// start through the recovery slot.
fn shutdown_with_a_failing_store(folder: &Path) -> Result<()> {
    let (mut fixture, thread) = workspace(folder, false)?;
    let database = folder.join("drafts.sqlite3");
    let lock = rusqlite::Connection::open(&database)?;
    lock.execute_batch("BEGIN EXCLUSIVE")?;
    type_draft(&mut fixture, DRAFT)?;
    let started = Instant::now();
    fixture.update(|view, _, _| view.snapshot_shutdown_drafts())?;
    let took = started.elapsed();
    lock.execute_batch("ROLLBACK")?;
    drop(lock);
    drop(fixture);
    if took >= Duration::from_millis(1_000) {
        return Err(format!("shutdown waited {took:?} for a failing store").into());
    }
    let reopened = reopen_drafts(folder)?;
    let kept = reopened
        .next_recovery(None)
        .filter(|found| {
            matches!(found.source, crate::composer::drafts::recovery::Source::Thread(source) if source == thread.as_str())
        })
        .map(|found| found.text.to_owned());
    if kept.as_deref() != Some(DRAFT) {
        return Err(format!("the unsaved draft was not offered after shutdown: {kept:?}").into());
    }
    if folder.join("drafts.unsaved").exists() {
        return Err("the offered unsaved drafts file was not removed".into());
    }
    Ok(())
}

/// Opens the draft store again once the previous writer let go of the
/// data folder.
fn reopen_drafts(folder: &Path) -> Result<crate::composer::drafts::DraftFile> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match avcode_engine::start(
            EngineConfig::default().database_path(folder.join("lease.sqlite3")),
        ) {
            Ok((mut engine, _)) => {
                let lease = engine
                    .take_data_folder_lease()
                    .ok_or("missing scratch lease")?;
                return Ok(crate::composer::drafts::DraftFile::open(
                    &folder.join("drafts"),
                    lease,
                )?);
            }
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(error.into()),
        }
    }
}

/// A pin and harness choice cut off mid-save by the process ending: the
/// next start may use the older values, and Settings says so once.
fn preference_crash(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    let path = folder.join("preferences");
    let mut old = PreferenceFile::open(path.clone());
    old.value.apply(Change::HarnessPin(
        Harness::Codex,
        Some("/prepared/older".into()),
    ));
    old.value
        .apply(Change::Started("/prepared".into(), DriverSpec::Codex));
    old.save_and_wait()?;
    drop(old);
    let output = std::process::Command::new(std::env::current_exe()?)
        .arg(CRASH_CHILD)
        .arg(&path)
        .output()?;
    if output.status.code() != Some(CRASH_EXIT) {
        return Err(
            format!("the cut-off save's process did not end as planned: {output:?}").into(),
        );
    }
    let mut fixture = Fixture::workspace_with_preferences(
        EngineConfig::default(),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
        false,
        PreferenceFile::open(path.clone()),
    )?;
    fixture.update(|view, _, cx| view.snapshot_open_settings(cx))?;
    fixture.frame()?;
    let note = fixture.read(WorkspaceView::snapshot_settings_note);
    if !note.is_some_and(|note| note.contains("wasn’t saved")) {
        return Err("Settings did not say the last change was not saved".into());
    }
    fixture.update(|view, _, cx| view.snapshot_close_settings(cx))?;
    fixture.update(|view, _, cx| view.snapshot_open_settings(cx))?;
    if fixture
        .read(WorkspaceView::snapshot_settings_note)
        .is_some()
    {
        return Err("Settings said it more than once".into());
    }
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    drop(fixture);
    let deadline = Instant::now() + Duration::from_secs(5);
    while marker(&path).exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    if marker(&path).exists() {
        return Err("the told marker was kept".into());
    }
    Ok(())
}

fn marker(path: &Path) -> PathBuf {
    path.with_extension("pending")
}

/// The separate process of [`preference_crash`]: it hands a new pin and
/// harness to the writer as critical changes, lets the writer start the
/// save (its marker is on disk) while the file write is held, and ends.
pub(crate) fn crash_child(mut args: impl Iterator<Item = String>) -> Result<()> {
    let path = PathBuf::from(args.next().ok_or("missing scratch preferences path")?);
    let _held = crate::data::PREFERENCES_STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut preferences = PreferenceFile::open(path.clone());
    preferences.value.apply(Change::HarnessPin(
        Harness::Codex,
        Some("/prepared/newer".into()),
    ));
    preferences
        .value
        .apply(Change::Started("/prepared".into(), DriverSpec::Claude));
    preferences.save_critical("the installation chosen for a harness");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker(&path).exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::process::exit(CRASH_EXIT);
}
