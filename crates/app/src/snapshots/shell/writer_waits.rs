//! What waits on a writer, with the writer held as a stalled disk holds it:
//! a confirmed deletion closes its composers until its answer and never
//! erases text typed after confirming; Quit, a first message and Delete
//! wait a bounded time and then say so; preferences are written off the
//! window's thread.

use std::path::Path;
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

use avcode_engine::{EngineConfig, Script};
use avcode_events::{EngineEvent, ThreadId};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use crate::new_thread::StartState;
use crate::snapshots::{Fixture, Result};
use crate::thread::Item;
use crate::view::WorkspaceView;

const BEFORE: &str = "draft before confirmation";
const AFTER: &str = "draft written after confirmation";
/// Past the writer's bound for every wait (350 ms).
const PAST_BOUND: Duration = Duration::from_millis(400);
/// What an action may take while a writer is held: well under a stall.
const ACTION: Duration = Duration::from_millis(750);

pub(crate) fn check() -> Result<()> {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let scratch = std::env::temp_dir().join(format!("avcode-writer-waits-{unique}"));
    let result = (|| -> Result<()> {
        let named = |name: &str, result: Result<()>| {
            result.map_err(|error| format!("{name}: {error}").into())
        };
        named(
            "late deletion",
            deletion_answering_late(&scratch.join("late")),
        )?;
        named(
            "unanswered deletion",
            deletion_never_answering(&scratch.join("never")),
        )?;
        named("refused deletion", deletion_refused())?;
        named(
            "family deletion",
            child_deleted_with_its_parent(&scratch.join("child")),
        )?;
        named(
            "restored draft",
            draft_restored_while_deleting(&scratch.join("restored")),
        )?;
        named(
            "first send",
            first_send_timeout_and_retry(&scratch.join("first")),
        )?;
        named("quit", quit_waits_a_bounded_time(&scratch.join("quit")))?;
        named(
            "preferences",
            preferences_off_the_window_thread(&scratch.join("preferences")),
        )
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result?;
    log::info!(
        "deletion, quit, first send and preferences wait bounded on held writers and lose no text"
    );
    Ok(())
}

fn workspace(script: &str) -> Result<Fixture> {
    Fixture::with_config(
        EngineConfig::default().script(script, Script::new()),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )
}

/// A real draft store in a scratch folder, under its own data folder lease.
fn scratch_drafts(fixture: &mut Fixture, folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    let (mut engine, _) =
        avcode_engine::start(EngineConfig::default().database_path(folder.join("lease.sqlite3")))?;
    let lease = engine
        .take_data_folder_lease()
        .ok_or("missing scratch lease")?;
    let drafts = crate::composer::drafts::DraftFile::open(&folder.join("drafts"), lease)?;
    fixture.update(|view, _, _| view.use_drafts(drafts))?;
    Ok(())
}

fn hold_drafts() -> MutexGuard<'static, ()> {
    crate::composer::drafts::STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn type_draft(fixture: &mut Fixture, text: &str) -> Result<()> {
    fixture.update(|view, window, cx| view.snapshot_type_draft(text, window, cx))
}

fn confirm_delete(fixture: &mut Fixture, id: &ThreadId) -> Result<()> {
    fixture.update(|view, window, cx| view.snapshot_begin_delete(id, window, cx))?;
    fixture.frame()?;
    fixture.click("confirm-delete")?;
    fixture.window(|window, cx| window.render_frame(cx))?;
    Ok(())
}

/// A thread with a draft typed and not yet saved, the writer held.
fn thread_with_held_draft(
    fixture: &mut Fixture,
    folder: &Path,
    script: &str,
) -> Result<(ThreadId, MutexGuard<'static, ()>)> {
    scratch_drafts(fixture, folder)?;
    let id = fixture.start(script, None)?;
    fixture.open(&id)?;
    let held = hold_drafts();
    type_draft(fixture, BEFORE)?;
    Ok((id, held))
}

/// The checker's delayed deletion: the save answers late, within the bound.
/// Text typed after confirming is refused, never erased.
fn deletion_answering_late(folder: &Path) -> Result<()> {
    let mut fixture = workspace("delete-late")?;
    let (id, held) = thread_with_held_draft(&mut fixture, folder, "delete-late")?;
    let result = (|| -> Result<()> {
        confirm_delete(&mut fixture, &id)?;
        if fixture.window(|window, _| window.try_find("confirm-delete").is_some())? {
            return Err("the confirmation stayed on screen".into());
        }
        type_draft(&mut fixture, AFTER)?;
        fixture.frame()?;
        let closed = fixture.read(|view| view.snapshot_deleting(&id));
        let said = fixture
            .read(|view| view.snapshot_composer_notice())
            .is_some_and(|notice| notice.contains("This thread is being deleted."));
        let kept = fixture.read(|view| view.snapshot_saved_draft(&id));
        let editor = fixture.update(|view, _, cx| view.snapshot_composer_value(cx))?;
        if !closed || !said {
            return Err(format!(
                "the composer of a thread being deleted stayed open ({}) or silent ({})",
                !closed, !said
            )
            .into());
        }
        if kept != BEFORE || editor != BEFORE {
            return Err(
                format!("text typed after confirming was accepted: {kept:?} {editor:?}").into(),
            );
        }
        Ok(())
    })();
    drop(held);
    result?;
    fixture.wait("the late deletion", |view| !view.saved_thread(&id))?;
    // The text saved at confirmation stays recoverable after the deletion.
    if fixture.read(|view| view.snapshot_recovered(&id)).as_deref() != Some(BEFORE) {
        return Err("the draft saved at confirmation was not kept for recovery".into());
    }
    Ok(())
}

/// The save never answers: past the bound the person is told, the thread
/// stays, and its composer comes back with its text as it was.
fn deletion_never_answering(folder: &Path) -> Result<()> {
    let mut fixture = workspace("delete-never")?;
    let (id, held) = thread_with_held_draft(&mut fixture, folder, "delete-never")?;
    let result = (|| -> Result<()> {
        confirm_delete(&mut fixture, &id)?;
        fixture.cx.advance_clock(PAST_BOUND);
        fixture.frame()?;
        let notice = fixture.read(WorkspaceView::snapshot_shell_notice);
        if !notice.is_some_and(|notice| notice.contains("wasn’t deleted")) {
            return Err("an unanswered save before deleting was not told".into());
        }
        if fixture.read(|view| view.snapshot_deleting(&id)) {
            return Err("the composer stayed closed after the deletion was given up".into());
        }
        let editor = fixture.update(|view, _, cx| view.snapshot_composer_value(cx))?;
        if editor != BEFORE {
            return Err(format!("the composer came back with {editor:?}").into());
        }
        type_draft(&mut fixture, AFTER)
    })();
    drop(held);
    result?;
    // The late save answers now; the deletion it was for is not sent.
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        fixture.frame()?;
    }
    if !fixture.read(|view| view.saved_thread(&id)) {
        return Err("a deletion given up was sent when the save answered".into());
    }
    if fixture.read(|view| view.snapshot_saved_draft(&id)) != AFTER {
        return Err("the text typed after the deletion was given up was lost".into());
    }
    Ok(())
}

/// The engine refuses: the thread stays and is said to stay.
fn deletion_refused() -> Result<()> {
    let mut fixture = workspace("delete-refused")?;
    let id = fixture.start("delete-refused", None)?;
    fixture.open(&id)?;
    let request = fixture.update(|view, _, cx| view.snapshot_seed_sent_delete(&id, cx))?;
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::CommandRejected {
                thread: Some(id.clone()),
                request: Some(request),
                kind: avcode_events::RejectionKind::Other,
                reason: "refused for the check".into(),
            }],
            window,
            cx,
        );
    })?;
    // The refusal alone decides nothing; the list asked for now does.
    fixture.wait("the list after the refusal", |view| {
        !view.snapshot_deleting(&id)
    })?;
    if !fixture.read(|view| view.saved_thread(&id))
        || fixture.read(WorkspaceView::snapshot_shell_notice).is_none()
    {
        return Err("a refused deletion was not told or lost the thread".into());
    }
    Ok(())
}

/// A child deleted with its parent is closed with it.
fn child_deleted_with_its_parent(folder: &Path) -> Result<()> {
    let mut fixture = workspace("delete-family")?;
    scratch_drafts(&mut fixture, folder)?;
    let parent = fixture.start("delete-family", None)?;
    let child = fixture.start("delete-family", Some(parent.clone()))?;
    fixture.open(&child)?;
    let held = hold_drafts();
    let result = (|| -> Result<()> {
        type_draft(&mut fixture, BEFORE)?;
        confirm_delete(&mut fixture, &parent)?;
        type_draft(&mut fixture, AFTER)?;
        if !fixture.read(|view| view.snapshot_deleting(&child)) {
            return Err("the child's composer stayed open while its parent was deleted".into());
        }
        if fixture.read(|view| view.snapshot_saved_draft(&child)) != BEFORE {
            return Err("the child's composer accepted text after confirming".into());
        }
        Ok(())
    })();
    drop(held);
    result?;
    fixture.wait("the family's deletion", |view| {
        !view.saved_thread(&parent) && !view.saved_thread(&child)
    })
}

/// A draft restored from disk for the thread while its deletion is out is
/// kept for recovery, not erased with the thread.
fn draft_restored_while_deleting(folder: &Path) -> Result<()> {
    const RESTORED: &str = "restored from disk meanwhile";
    let mut fixture = workspace("delete-restored")?;
    let (id, held) = thread_with_held_draft(&mut fixture, folder, "delete-restored")?;
    let result = (|| -> Result<()> {
        confirm_delete(&mut fixture, &id)?;
        fixture.update(|view, _, _| view.snapshot_restore_draft(&id, RESTORED))
    })();
    drop(held);
    result?;
    fixture.wait("the deletion", |view| !view.saved_thread(&id))?;
    if fixture.read(|view| view.snapshot_recovered(&id)).as_deref() != Some(RESTORED) {
        return Err("a draft restored during the deletion was erased".into());
    }
    Ok(())
}

/// The checker's first-send probe: a start not saved within the bound is
/// refused with the text kept; a retry sent while the first flush is still
/// out opens the thread once.
fn first_send_timeout_and_retry(folder: &Path) -> Result<()> {
    const FIRST: &str = "Keep this first message";
    let mut fixture = workspace("first-send")?;
    scratch_drafts(&mut fixture, folder)?;
    fixture.wait("the initial list", WorkspaceView::sidebar_idle)?;
    fixture.window(|window, cx| window.press("cmd-n", cx))?;
    fixture.frame()?;
    fixture.window(|window, cx| window.input(FIRST, cx))?;
    if !fixture.update(|view, _, _| view.snapshot_hold_draft_flush())? {
        return Err("a draft flush was already out".into());
    }
    let started = Instant::now();
    fixture.window(|window, cx| {
        window.press("enter", cx);
        window.press("enter", cx);
    })?;
    if started.elapsed() >= ACTION {
        return Err("sending waited for the held flush".into());
    }
    let saving = |view: &WorkspaceView| {
        view.new_thread_draft()
            .is_some_and(|draft| matches!(draft.state, StartState::Saving(_)))
    };
    if !fixture.read(saving) {
        return Err("the first message was not waiting for its save".into());
    }
    fixture.cx.advance_clock(PAST_BOUND);
    fixture.wait("the first send's bound", |view| {
        view.new_thread_draft()
            .is_some_and(|draft| matches!(draft.state, StartState::Rejected(_)))
    })?;
    if fixture.update(|view, _, cx| view.snapshot_draft_value(cx))? != FIRST {
        return Err("the refused first message lost its text".into());
    }
    if fixture.read(|view| view.thread_rows().is_some_and(|rows| !rows.is_empty())) {
        return Err("a first message not saved in time started a thread".into());
    }
    fixture.window(|window, cx| window.press("enter", cx))?;
    fixture.update(|view, window, cx| view.snapshot_release_draft_flush(window, cx))?;
    fixture.wait("the retry, sent once", |view| {
        view.new_thread_draft().is_none() && view.thread_rows().is_some_and(|rows| rows.len() == 1)
    })?;
    let openers = fixture.read(|view| {
        view.active_tab().map_or(0, |tab| {
            tab.copy
                .borrow()
                .items()
                .iter()
                .filter(|item| matches!(item, Item::User { text } if text == FIRST))
                .count()
        })
    });
    if openers != 1 {
        return Err(format!("the retried first message opened {openers} times").into());
    }
    Ok(())
}

/// Quit waits for a held save a bounded time, then asks; asking again
/// while it waits asks at once. The text stays in memory throughout.
fn quit_waits_a_bounded_time(folder: &Path) -> Result<()> {
    let mut fixture = workspace("quit-held")?;
    let (id, held) = thread_with_held_draft(&mut fixture, folder, "quit-held")?;
    let result = (|| -> Result<()> {
        fixture.update(|view, window, cx| view.quit_after_saving(window, cx))?;
        let state = fixture.read(WorkspaceView::snapshot_quit);
        if !state.waiting || state.asking {
            return Err(format!("quit did not wait for the save: {state:?}").into());
        }
        fixture.cx.advance_clock(PAST_BOUND);
        fixture.frame()?;
        let state = fixture.read(WorkspaceView::snapshot_quit);
        if state.waiting || !state.asking {
            return Err(format!("a quit past the bound did not ask: {state:?}").into());
        }
        if fixture.read(|view| view.snapshot_saved_draft(&id)) != BEFORE {
            return Err("the waiting quit lost the text".into());
        }
        Ok(())
    })();
    drop(held);
    result?;
    // A second fixture: a quit asked for again while the first waits.
    let mut fixture = workspace("quit-twice")?;
    let (_, held) = thread_with_held_draft(&mut fixture, &folder.join("twice"), "quit-twice")?;
    let result = (|| -> Result<()> {
        fixture.update(|view, window, cx| view.quit_after_saving(window, cx))?;
        if fixture.read(WorkspaceView::allow_quit) {
            return Err("a waiting quit let another start".into());
        }
        fixture.update(|view, window, cx| view.confirm_quit(window, cx))?;
        let state = fixture.read(WorkspaceView::snapshot_quit);
        if state.waiting || !state.asking {
            return Err(format!("a second quit request did nothing: {state:?}").into());
        }
        Ok(())
    })();
    drop(held);
    result
}

/// Navigation never writes the preferences file on the window's thread:
/// with the file's writer held, switching and hiding go on at once, and
/// the newest value is on disk once the writer answers.
fn preferences_off_the_window_thread(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    let path = folder.join("preferences");
    let mut fixture = Fixture::workspace_with_preferences(
        EngineConfig::default().script("prefs", Script::new()),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
        false,
        crate::data::PreferenceFile::open(path.clone()),
    )?;
    let first = fixture.start("prefs", None)?;
    let second = fixture.start("prefs", None)?;
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    let held = crate::data::PREFERENCES_STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = (|| -> Result<()> {
        for (what, thread) in [("switching", &first), ("switching back", &second)] {
            let started = Instant::now();
            fixture.update(|view, window, cx| view.select_thread(thread, window, cx))?;
            if started.elapsed() >= ACTION {
                return Err(format!("{what} waited for the preferences file").into());
            }
        }
        let started = Instant::now();
        fixture.window(|window, cx| window.press("cmd-b", cx))?;
        if started.elapsed() >= ACTION {
            return Err("hiding the sidebar waited for the preferences file".into());
        }
        Ok(())
    })();
    drop(held);
    result?;
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    let saved = crate::data::PreferenceFile::open(path).value;
    if saved.last_thread.as_ref() != Some(&second) || saved.sidebar_visible {
        return Err("the preferences file did not end with the newest value".into());
    }
    // A save that fails is told once.
    let missing = folder.join("gone").join("preferences");
    let mut fixture = Fixture::workspace_with_preferences(
        EngineConfig::default().script("prefs-fail", Script::new()),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
        false,
        crate::data::PreferenceFile::open(missing),
    )?;
    fixture.window(|window, cx| window.press("cmd-b", cx))?;
    fixture.read(WorkspaceView::snapshot_flush_preferences).ok();
    fixture.wait("the failure notice", |view| {
        view.snapshot_shell_notice()
            .is_some_and(|notice| notice.contains("window settings"))
    })?;
    fixture.update(|view, _, cx| view.snapshot_dismiss_notice(cx))?;
    fixture.window(|window, cx| window.press("cmd-b", cx))?;
    fixture.read(WorkspaceView::snapshot_flush_preferences).ok();
    fixture.frame()?;
    if fixture.read(WorkspaceView::snapshot_shell_notice).is_some() {
        return Err("a second failed preferences save was told again".into());
    }
    Ok(())
}
