//! The sixth check's cases, kept as regressions: a process that ends right
//! after the platform's shutdown callback with the draft store held, a
//! "Quit without saving" with a write held, a refusal followed by a lag
//! notice, a preferences file avcode cannot write, and the Retry of a
//! setting that was not saved, from its own control and from the quit
//! choice.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use avcode_events::{EngineEvent, Harness};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, Entity, FocusHandle, PromptResponse, Render, Window, div,
};

use super::outcomes::{DRAFT, PAST_BOUND, reopen_drafts, type_draft, workspace};
use crate::preferences::Change;
use crate::snapshots::{Fixture, Result};
use crate::view::WorkspaceView;

/// The hidden command a check starts as a separate process.
pub(crate) const CHILD: &str = "recovery-check-child";
pub(super) const CHILD_EXIT: i32 = 42;

pub(crate) fn check() -> Result<()> {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let scratch = std::env::temp_dir().join(format!("avcode-recovery-checks-{unique}"));
    let result = (|| -> Result<()> {
        let named = |name: &str, result: Result<()>| {
            result.map_err(|error| format!("{name}: {error}").into())
        };
        named(
            "exit after shutdown",
            exit_after_shutdown(&scratch.join("exit")),
        )?;
        named("held discard", held_discard(&scratch.join("discard")))?;
        named("refusal and lag", refusal_then_lag(&scratch.join("lag")))?;
        named(
            "unwritable preferences",
            unwritable_preferences(&scratch.join("kept")),
        )?;
        named("setting Retry", setting_retry(&scratch.join("retry")))?;
        named(
            "quit Retry",
            quit_retry_writes_the_setting(&scratch.join("quit")),
        )
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result?;
    log::info!(
        "shutdown keeps text past process exit, discard writes nothing, a lag passes a refusal on, settings show their save"
    );
    Ok(())
}

/// The platform's callback with the store's writer held, then the process
/// ends at once: the text is offered at the next start.
fn exit_after_shutdown(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    let output = std::process::Command::new(std::env::current_exe()?)
        .arg(CHILD)
        .arg(folder)
        .output()?;
    if output.status.code() != Some(CHILD_EXIT) {
        return Err(format!("the shutdown process did not end as planned: {output:?}").into());
    }
    let drafts = reopen_drafts(folder)?;
    let offered = drafts
        .next_recovery(None)
        .map(|found| found.text.to_owned());
    if offered.as_deref() != Some(DRAFT) {
        return Err(format!("the text was lost at process exit: {offered:?}").into());
    }
    Ok(())
}

/// The separate process of [`exit_after_shutdown`]: types a draft with the
/// store's writer held, runs the shutdown callback, and ends at once.
pub(crate) fn child(mut args: impl Iterator<Item = String>) -> Result<()> {
    let folder = PathBuf::from(args.next().ok_or("missing scratch folder")?);
    if let Some(case) = args.next() {
        return super::setting_checks::child(&folder, &case);
    }
    let (mut fixture, _) = workspace(&folder, false)?;
    let _held = crate::composer::drafts::STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    type_draft(&mut fixture, DRAFT)?;
    fixture.update(|view, _, _| view.snapshot_shutdown_drafts())?;
    std::process::exit(CHILD_EXIT);
}

/// A prompt that a check answers by hand.
pub(super) struct Prompt(FocusHandle);

impl gpui_kit::Focusable for Prompt {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.0.clone()
    }
}

impl gpui_kit::EventEmitter<PromptResponse> for Prompt {}

impl Render for Prompt {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        div()
    }
}

pub(super) type Prompts = Rc<RefCell<Vec<(String, Entity<Prompt>)>>>;

/// Every prompt the window shows from here, with its title.
pub(super) fn prompts(fixture: &mut Fixture) -> Prompts {
    let shown: Prompts = Rc::default();
    let copy = Rc::clone(&shown);
    fixture.cx.update(|cx| {
        cx.set_prompt_builder(move |_, title, detail, _, handle, window, cx| {
            let view = cx.new(|cx| Prompt(cx.focus_handle()));
            let words = format!("{title}\n{}", detail.unwrap_or_default());
            copy.borrow_mut().push((words, view.clone()));
            handle.with_view(view, window, cx)
        });
    });
    shown
}

/// Answers the newest prompt with the button at `choice`.
pub(super) fn answer(fixture: &mut Fixture, shown: &Prompts, choice: usize) -> Result<String> {
    let (title, view) = shown.borrow_mut().pop().ok_or("no prompt was shown")?;
    fixture
        .cx
        .update(|cx| view.update(cx, |_, cx| cx.emit(PromptResponse(choice))));
    fixture.frame()?;
    Ok(title)
}

/// "Quit without saving" with the store's writer held: once released,
/// the writer writes nothing.
fn held_discard(folder: &Path) -> Result<()> {
    let (mut fixture, thread) = workspace(folder, false)?;
    let shown = prompts(&mut fixture);
    let held = crate::composer::drafts::STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = (|| -> Result<()> {
        type_draft(&mut fixture, DRAFT)?;
        fixture.update(|view, window, cx| {
            view.quit_after_saving(window, cx);
            view.confirm_quit(window, cx);
        })?;
        fixture.frame()?;
        answer(&mut fixture, &shown, 2)?;
        if !fixture
            .read(|view| view.snapshot_saved_draft(&thread))
            .is_empty()
        {
            return Err("quit without saving kept the draft in memory".into());
        }
        Ok(())
    })();
    drop(held);
    result?;
    let database = folder.join("drafts.sqlite3");
    let until = Instant::now() + Duration::from_millis(800);
    while Instant::now() < until {
        let written: i64 = rusqlite::Connection::open(&database)?.query_row(
            "SELECT count(*) FROM drafts WHERE value = ?1",
            [DRAFT],
            |row| row.get(0),
        )?;
        if written > 0 {
            return Err("the draft was written after quit without saving".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// A refusal, then a lag notice that drops the list it was waiting for:
/// the replacement list decides, with no Check again.
fn refusal_then_lag(folder: &Path) -> Result<()> {
    let (mut fixture, id) = workspace(folder, false)?;
    let request = fixture.update(|view, _, cx| view.snapshot_seed_sent_delete(&id, cx))?;
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![
                EngineEvent::CommandRejected {
                    thread: Some(id.clone()),
                    request: Some(request),
                    kind: avcode_events::RejectionKind::Storage,
                    reason: "refused for the check".into(),
                },
                EngineEvent::ThreadStreamLagged,
            ],
            window,
            cx,
        );
    })?;
    fixture.wait("the replacement list", WorkspaceView::sidebar_idle)?;
    fixture.frame()?;
    if fixture.read(|view| view.snapshot_deleting(&id)) {
        return Err("the replacement list did not decide the refused deletion".into());
    }
    Ok(())
}

pub(super) fn pin(fixture: &mut Fixture, path: &str) -> Result<()> {
    let change = Change::HarnessPin(Harness::Codex, Some(path.into()));
    fixture.update(|view, _, cx| view.snapshot_change_setting(change, cx))
}

pub(super) fn critical(fixture: &mut Fixture) -> Option<crate::view::CriticalState> {
    fixture.read(WorkspaceView::snapshot_critical_save)
}

/// A preferences file avcode cannot write: Settings says so, a pin shows
/// as not saved, and a quit names it.
fn unwritable_preferences(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    std::fs::write(
        folder.join("preferences"),
        "avcode preferences 90\nfrom a newer avcode\n",
    )?;
    let (mut fixture, _) = workspace(folder, true)?;
    fixture.update(|view, _, cx| view.snapshot_open_settings(cx))?;
    fixture.frame()?;
    if !fixture.window(|window, _| window.try_find("preferences-not-saved").is_some())? {
        return Err("Settings did not say preferences are not being saved".into());
    }
    pin(&mut fixture, "/prepared/latest")?;
    if !matches!(
        critical(&mut fixture),
        Some(crate::view::CriticalState::NotSaved(_))
    ) {
        return Err("a pin was not shown as not saved".into());
    }
    fixture.update(|view, window, cx| view.quit_after_saving(window, cx))?;
    fixture.wait("the quit choice", |view| view.snapshot_quit().asking)?;
    if fixture
        .read(|view| view.snapshot_unsaved_setting())
        .is_none()
    {
        return Err("the quit did not name the unsaved setting".into());
    }
    Ok(())
}

/// A pin that could not be written: the control's Retry writes it again
/// once the file can be written.
fn setting_retry(folder: &Path) -> Result<()> {
    let (mut fixture, _) = workspace(folder, true)?;
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    let path = folder.join("preferences");
    std::fs::remove_file(&path)?;
    std::fs::create_dir(&path)?;
    pin(&mut fixture, "/prepared/latest")?;
    fixture.wait("the pin not saved", |view| {
        matches!(
            view.snapshot_critical_save(),
            Some(crate::view::CriticalState::NotSaved(_))
        )
    })?;
    // The state can change after the frame `wait` drew: draw it.
    fixture.frame()?;
    if !fixture.window(|window, _| window.try_find("retry-critical-save").is_some())? {
        return Err("the unsaved pin offered no Retry".into());
    }
    std::fs::remove_dir(&path)?;
    fixture.click("retry-critical-save")?;
    fixture.wait("the pin saved", |view| {
        view.snapshot_critical_save() == Some(crate::view::CriticalState::Saved)
    })?;
    let saved = crate::data::PreferenceFile::open(path).value;
    if saved.harness_pins[Harness::Codex.index().unwrap_or(0)].as_deref()
        != Some(Path::new("/prepared/latest"))
    {
        return Err("Retry did not write the pin".into());
    }
    Ok(())
}

/// The quit choice's Retry writes an unsaved setting again.
fn quit_retry_writes_the_setting(folder: &Path) -> Result<()> {
    let (mut fixture, _) = workspace(folder, true)?;
    let shown = prompts(&mut fixture);
    fixture.read(WorkspaceView::snapshot_flush_preferences)?;
    let path = folder.join("preferences");
    std::fs::remove_file(&path)?;
    std::fs::create_dir(&path)?;
    pin(&mut fixture, "/prepared/latest")?;
    fixture.update(|view, window, cx| view.quit_after_saving(window, cx))?;
    fixture.wait("the setting's quit choice", |view| {
        view.snapshot_quit().asking
    })?;
    std::fs::remove_dir(&path)?;
    let title = answer(&mut fixture, &shown, 1)?;
    if !title.contains("setting") {
        return Err(format!("the quit choice did not name a setting: {title}").into());
    }
    let until = Instant::now() + Duration::from_secs(5);
    while !path.is_file() && Instant::now() < until {
        fixture.cx.advance_clock(PAST_BOUND);
        fixture.frame()?;
    }
    if !path.is_file() {
        return Err("Retry and quit did not write the setting again".into());
    }
    Ok(())
}
