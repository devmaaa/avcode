//! Startup recovery scenes and an off-screen retry using a scratch database.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, HeadlessAppContext, Pixels, Size, WindowHandle, base, size};

use super::Result;
use crate::startup::{Failure, StartupView};
use crate::theme;

mod draft_failure;
mod draft_stall;

const SCENES: &[(&str, Failure)] = &[
    ("startup-database-damaged", Failure::Damaged),
    ("startup-database-locked", Failure::Locked),
    ("startup-database-newer", Failure::Newer),
    ("startup-database-unavailable", Failure::Unavailable),
];

pub(super) fn capture(
    scene: &str,
    mode: ThemeMode,
    dimensions: Size<Pixels>,
    output: &Path,
    suffix: &str,
) -> Result<bool> {
    let mut captured = false;
    for &(name, failure) in SCENES {
        if !matches!(scene, "all" | "shell" | "database-startup") && scene != name {
            continue;
        }
        let mut cx = headless(mode);
        let window = cx.open_window(dimensions, |window, cx| {
            let directory = std::env::temp_dir().join("avcode-startup-snapshot");
            let view = cx.new(|_| StartupView::failure_scene(failure, directory));
            cx.new(|cx| base::Root::new(view, window, cx))
        })?;
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))?;
        let file = output.join(format!("{name}-{suffix}.png"));
        cx.capture_screenshot(window.into())?.save(&file)?;
        log::info!("saved {}", file.display());
        captured = true;
    }
    Ok(captured)
}

fn headless(mode: ThemeMode) -> HeadlessAppContext {
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(crate::assets::AppAssets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::install(mode, cx);
        // Pictures show the end state of every animation.
        cx.set_reduce_motion(true);
    });
    cx
}

pub(super) fn verify() -> Result<()> {
    #[cfg(target_os = "macos")]
    if !theme::motion::verify_system(&mut headless(ThemeMode::Light)) {
        return Err("the workspace motion setting did not reach GPUI on startup and change".into());
    }
    let unique = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let folder = std::env::temp_dir().join(format!("avcode-shell-startup-{unique}"));
    fs::create_dir(&folder)?;
    let result = damaged_retry(&folder)
        .and_then(|()| locked_retry(&folder.join("locked")))
        .and_then(|()| drafts_retry(&folder.join("drafts")))
        .and_then(|()| draft_failure::check(&folder.join("draft-failure")))
        .and_then(|()| draft_stall::check(&folder.join("draft-stall")));
    let cleanup = fs::remove_dir_all(folder);
    result.and_then(|()| Ok(cleanup?))
}

fn damaged_retry(folder: &Path) -> Result<()> {
    let database = crate::data::database_path(folder);
    let damaged = b"unreadable original database bytes";
    fs::write(&database, damaged)?;
    let mut cx = headless(ThemeMode::Light);
    let window = mount(folder, &mut cx)?;
    assert_failure("The thread database could be damaged", window, &mut cx)?;
    if fs::read(&database)? != damaged {
        return Err("startup modified the damaged database".into());
    }
    // The test stands in for the person putting a healthy copy in place.
    let original = folder.join("preserved-original");
    fs::rename(&database, &original)?;
    click_retry(window, &mut cx)?;
    if fs::read(original)? != damaged {
        return Err("retry changed the copy of the original database".into());
    }
    Ok(())
}

fn locked_retry(folder: &Path) -> Result<()> {
    fs::create_dir(folder)?;
    let database = crate::data::database_path(folder);
    let (holder, _) =
        avcode_engine::start(avcode_engine::EngineConfig::default().database_path(&database))?;
    let original = fs::read(&database)?;
    let mut cx = headless(ThemeMode::Dark);
    let window = mount(folder, &mut cx)?;
    assert_failure("avcode is already open with this data", window, &mut cx)?;
    if fs::read(&database)? != original {
        return Err("opening a locked database changed its bytes".into());
    }
    drop(holder);
    click_retry(window, &mut cx)
}

fn drafts_retry(folder: &Path) -> Result<()> {
    fs::create_dir(folder)?;
    let database = folder.join("drafts.sqlite3");
    fs::create_dir(&database)?;
    let mut cx = headless(ThemeMode::Light);
    let window = mount(folder, &mut cx)?;
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        if window.try_find("draft-store-failure").is_none() {
            return Err("a failed draft store did not show Retry".into());
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })??;

    fs::remove_dir(&database)?;
    // Retry and closing New Thread save off the window's thread: the check
    // lets that work run, and nothing else, before it reads the result.
    cx.update_window(window.into(), |_, window, cx| {
        window.click("retry-drafts", cx);
    })?;
    until(
        &mut cx,
        Duration::from_secs(5),
        "Retry to reopen the draft store",
        |cx| {
            Ok(cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.try_find("draft-store-failure").is_none()
            })?)
        },
    )?;
    cx.update_window(window.into(), |_, window, cx| {
        window.press("cmd-n", cx);
        window.render_frame(cx);
        window.input("A draft immediately before closing.", cx);
        window.press("escape", cx);
        Ok::<(), Box<dyn std::error::Error>>(())
    })??;
    // Well inside the writer's 300 ms save interval: the close saved it.
    until(
        &mut cx,
        Duration::from_millis(250),
        "closing New Thread to save the edit before the save interval",
        |_| Ok(saved_draft(&database).ends_with("\nA draft immediately before closing.")),
    )?;
    log::info!("Draft Retry reopened the store and closing New Thread saved its edit");
    Ok(())
}

/// Runs the window's work until `ready`, for at most `within`: a draft
/// writer answers from its own thread.
pub(super) fn until(
    cx: &mut HeadlessAppContext,
    within: Duration,
    what: &str,
    mut ready: impl FnMut(&mut HeadlessAppContext) -> Result<bool>,
) -> Result<()> {
    let deadline = std::time::Instant::now() + within;
    loop {
        cx.run_until_parked();
        if ready(cx)? {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            return Err(format!("timed out waiting for {what}").into());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The one draft row's text, or nothing while there is none.
pub(super) fn saved_draft(database: &Path) -> String {
    rusqlite::Connection::open(database)
        .and_then(|sqlite| sqlite.query_row("SELECT value FROM drafts", [], |row| row.get(0)))
        .unwrap_or_default()
}

fn mount(folder: &Path, cx: &mut HeadlessAppContext) -> Result<WindowHandle<base::Root>> {
    Ok(
        cx.open_window(size(theme::MIN_WIDTH, theme::MIN_HEIGHT), |window, cx| {
            let view = StartupView::mount_at(
                Some(folder.to_owned()),
                avcode_events::HarnessSet::NONE,
                window,
                cx,
            );
            cx.new(|cx| base::Root::new(view, window, cx))
        })?,
    )
}

fn assert_failure(
    title: &str,
    window: WindowHandle<base::Root>,
    cx: &mut HeadlessAppContext,
) -> Result<()> {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        if window
            .try_find("database-startup-failure")
            .is_none_or(|alert| !alert.visible() || alert.label() != Some(title))
        {
            return Err(format!("startup did not show the alert for {title:?}").into());
        }
        for id in ["startup-retry", "startup-data-folder", "startup-quit"] {
            if window.try_find(id).is_none_or(|button| !button.visible()) {
                return Err(format!("startup did not show the {id} button").into());
            }
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })??;
    Ok(())
}

fn click_retry(window: WindowHandle<base::Root>, cx: &mut HeadlessAppContext) -> Result<()> {
    cx.update_window(window.into(), |_, window, cx| {
        window.click("startup-retry", cx);
    })?;
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        if window.try_find("database-startup-failure").is_some()
            || window.try_find("sidebar").is_none()
        {
            return Err("retry did not bring the existing window into the workspace".into());
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })??;
    Ok(())
}
