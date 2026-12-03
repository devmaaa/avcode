//! Prepared workspace actions while the drafts store is unavailable.

use std::path::Path;
use std::time::{Duration, Instant};

use avcode_engine::EngineConfig;
use avcode_events::{Command, DriverSpec, EngineEvent, RequestId, ThreadEvent, ThreadId};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{HeadlessAppContext, WindowHandle, base};

use super::{Result, fs, headless, mount};

const OUTGOING: &str = "Send while the draft store is unavailable.";
const FIRST: &str = "This New Thread draft stays editable.";
const EARLIER: &str = "Earlier saved draft.";

pub(super) fn check(folder: &Path) -> Result<()> {
    fs::create_dir(folder)?;
    let id = seed_thread(folder)?;
    let draft_database = folder.join("drafts.sqlite3");
    let earlier_database = folder.join("earlier.sqlite3");
    seed_earlier_draft(&earlier_database, &id)?;
    fs::create_dir(&draft_database)?;
    let mut cx = headless(ThemeMode::Light);
    let window = mount(folder, &mut cx)?;
    wait_for(&mut cx, "the saved thread's composer", |cx| {
        Ok(cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.try_find("composer-editor").is_some()
                && window.try_find("draft-store-failure").is_some()
        })?)
    })?;

    send_prompt(window, &mut cx)?;
    let store =
        avcode_engine::stress_data::Store::open_read_only(crate::data::database_path(folder))?;
    wait_for(&mut cx, "Send while the draft store fails", |_| {
        Ok(store.read_after(&id, None)?.into_iter().any(
            |entry| matches!(entry.event, ThreadEvent::UserMessage { text } if text == OUTGOING),
        ))
    })?;
    wait_for(&mut cx, "a waiting permission in Needs you", |cx| {
        Ok(cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.try_find("needs-you").is_some()
        })?)
    })?;

    check_new_thread(window, &mut cx)?;
    fs::remove_dir(&draft_database)?;
    fs::rename(earlier_database, &draft_database)?;
    check_recovery(window, &mut cx)?;
    check_saved_drafts(&draft_database, &id)?;
    log::info!("Send, Needs you and New Thread stayed usable while draft saves failed");
    log::info!("Retry offered the earlier draft with its source and kept the new first draft");
    Ok(())
}

fn send_prompt(window: WindowHandle<base::Root>, cx: &mut HeadlessAppContext) -> Result<()> {
    cx.update_window(window.into(), |_, window, cx| {
        window.input(OUTGOING, cx);
        window.press("enter", cx);
    })?;
    Ok(())
}

fn check_new_thread(window: WindowHandle<base::Root>, cx: &mut HeadlessAppContext) -> Result<()> {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("needs-you", cx);
        window.render_frame(cx);
        if window.try_find("attention-requests").is_none() {
            return Err("a failed save blocked Needs you".into());
        }
        window.click("back-to-threads", cx);
        window.press("cmd-n", cx);
        window.render_frame(cx);
        if window.try_find("new-thread-form").is_none() {
            return Err("a failed save blocked opening New Thread".into());
        }
        window.input(FIRST, cx);
        window.press("enter", cx);
        Ok::<(), Box<dyn std::error::Error>>(())
    })??;
    wait_for(cx, "the first message's save explanation", |cx| {
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let actual = window
                .try_find("new-thread-start-notice")
                .and_then(|notice| notice.label().map(str::to_owned));
            match actual.as_deref() {
                Some(text) if text.contains("Couldn’t save the first message before sending") => {
                    Ok(true)
                }
                Some(text) => {
                    Err(format!("first message showed the wrong explanation: {text}").into())
                }
                None => Ok(false),
            }
        })?
    })?;
    cx.update_window(window.into(), |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
        if window.try_find("new-thread-form").is_some() {
            return Err("a failed save blocked closing New Thread".into());
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })??;
    // The saves these actions asked for are answered by the writer's own
    // thread; they end, failing, before the store is repaired.
    let settled = Instant::now() + Duration::from_millis(300);
    while Instant::now() < settled {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

fn check_recovery(window: WindowHandle<base::Root>, cx: &mut HeadlessAppContext) -> Result<()> {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("retry-drafts", cx);
    })?;
    // Retry saves in the background; the writer answers from its thread.
    wait_for(cx, "Retry to reopen the store", |cx| {
        Ok(cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.try_find("review-earlier-drafts").is_some()
        })?)
    })?;
    cx.update_window(window.into(), |_, window, cx| {
        window.click("review-earlier-drafts", cx);
        window.render_frame(cx);
        let origin = window
            .try_find("earlier-draft")
            .and_then(|draft| draft.label().map(str::to_owned));
        if origin
            .as_deref()
            .is_none_or(|origin| !origin.starts_with("Earlier draft from thread "))
        {
            return Err("the recovery slot did not identify the earlier draft's thread".into());
        }
        if window.try_find("recover-first-message").is_some() {
            return Err("the earlier draft could replace the new first draft".into());
        }
        window.click("copy-earlier-draft", cx);
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        if copied.as_deref() != Some(EARLIER) {
            return Err("the recovery slot did not preserve the earlier text".into());
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })??;
    Ok(())
}

fn seed_earlier_draft(database: &Path, thread: &ThreadId) -> Result<()> {
    let connection = rusqlite::Connection::open(database)?;
    connection.execute_batch(
        "CREATE TABLE drafts (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
        PRAGMA user_version = 2;",
    )?;
    connection.execute(
        "INSERT INTO drafts VALUES (?1, ?2)",
        (thread.as_str(), EARLIER),
    )?;
    Ok(())
}

fn check_saved_drafts(database: &Path, thread: &ThreadId) -> Result<()> {
    let connection = rusqlite::Connection::open(database)?;
    let sent_draft_exists = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM drafts WHERE key = ?1)",
        [thread.as_str()],
        |row| row.get::<_, bool>(0),
    )?;
    let first = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM drafts WHERE value LIKE ?1)",
        [format!("%\n{FIRST}")],
        |row| row.get::<_, bool>(0),
    )?;
    if sent_draft_exists || !first {
        return Err("Retry did not preserve the cleared composer and the new first draft".into());
    }
    Ok(())
}

fn seed_thread(folder: &Path) -> Result<ThreadId> {
    let (engine, mut events) = avcode_engine::start(
        EngineConfig::default()
            .database_path(crate::data::database_path(folder))
            .script_delay_factor(0.),
    )?;
    engine.send(Command::StartThread {
        request: RequestId(1),
        driver: DriverSpec::Scripted {
            script: "permission".into(),
        },
        parent: None,
        working_directory: None,
        permission_mode: avcode_events::PermissionMode::Ask,
        initial_prompt: None,
        choice: Default::default(),
    })?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(EngineEvent::ThreadStarted { thread, .. }) = events.try_recv() {
            let mut preferences = crate::data::PreferenceFile::open(folder.join("preferences"));
            preferences
                .value
                .apply(crate::preferences::Change::Selected(Some(
                    thread.id.clone(),
                )));
            preferences.save_and_wait()?;
            return Ok(thread.id);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Err("the scripted thread did not start".into())
}

fn wait_for(
    cx: &mut HeadlessAppContext,
    what: &str,
    mut ready: impl FnMut(&mut HeadlessAppContext) -> Result<bool>,
) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        cx.run_until_parked();
        if ready(cx)? {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Err(format!("timed out waiting for {what}").into())
}
