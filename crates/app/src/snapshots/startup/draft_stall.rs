//! Draft saves held by a stalled disk: no action of the person waits on
//! one, and the text is saved once the disk answers.

use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{HeadlessAppContext, WindowHandle, base};

use super::{Result, fs, headless, mount};

const TEXT: &str = "Written while the disk stalls.";
/// How long the disk stalls at most; a window waiting on a save waits this.
const STALL: Duration = Duration::from_secs(3);
/// What an action may take with the disk stalled: well under the stall.
const ACTION: Duration = Duration::from_millis(750);

pub(super) fn check(folder: &Path) -> Result<()> {
    fs::create_dir(folder)?;
    let mut cx = headless(ThemeMode::Light);
    let window = mount(folder, &mut cx)?;
    cx.run_until_parked();
    act(window, &mut cx, "opening New Thread", |window, cx| {
        window.press("cmd-n", cx);
        window.render_frame(cx);
        window.input(TEXT, cx);
    })?;
    // From here every draft write waits, as on a stalled network volume.
    let (held, release) = hold_writes()?;
    act(window, &mut cx, "closing New Thread", |window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
    })?;
    act(window, &mut cx, "opening New Thread again", |window, cx| {
        window.press("cmd-n", cx);
        window.render_frame(cx);
    })?;
    let _ = release.send(());
    held.join()
        .map_err(|_| "the stalled disk's thread failed")?;
    cx.run_until_parked();
    let sqlite = rusqlite::Connection::open(folder.join("drafts.sqlite3"))?;
    let value: String = sqlite.query_row("SELECT value FROM drafts", [], |row| row.get(0))?;
    if !value.ends_with(TEXT) {
        return Err("a save held by a stalled disk lost the draft".into());
    }
    log::info!("Actions went on while the disk stalled, and the draft was saved after");
    Ok(())
}

/// Runs `action` and fails if it took as long as a save on the stalled disk.
fn act(
    window: WindowHandle<base::Root>,
    cx: &mut HeadlessAppContext,
    what: &str,
    action: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
) -> Result<()> {
    let started = Instant::now();
    cx.update_window(window.into(), |_, window, cx| action(window, cx))?;
    let took = started.elapsed();
    if took >= ACTION {
        return Err(format!("{what} waited {took:?} for a draft save").into());
    }
    Ok(())
}

/// Holds every draft write until `release` is sent or the stall ends.
fn hold_writes() -> Result<(thread::JoinHandle<()>, mpsc::Sender<()>)> {
    let (release, released) = mpsc::channel();
    let (holding, held) = mpsc::channel();
    let thread = thread::spawn(move || {
        let _gate = crate::composer::drafts::STALL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = holding.send(());
        let _ = released.recv_timeout(STALL);
    });
    held.recv_timeout(STALL)?;
    Ok((thread, release))
}
