//! Reopen a saved parent and deliver the results from an interrupted child.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::ThemeMode;
use gpui_kit::{Pixels, Size};

use crate::snapshots::{Fixture, Result};

use super::setup;

pub(super) fn fixture(dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    let path = database()?;
    let config = || setup::config("delegation-recovered-results").database_path(&path);
    let mut before = setup::start(config(), dimensions, mode)?;
    let parent = before
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("Missing parent before reopening avcode")?;
    setup::prompt(&mut before)?;
    setup::allow_all(&mut before)?;
    setup::waiting(&mut before, "storage")?;
    drop(before);

    let mut after = Fixture::with_config(config(), dimensions, mode)?;
    after.open(&parent)?;
    setup::wait_for_delivery(&mut after)?;
    let recovered = after.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().delegations.has_recovered_results())
    });
    if !recovered {
        return Err("The interrupted assignment did not reopen with saved results".into());
    }
    Ok(after)
}

fn database() -> Result<PathBuf> {
    let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
    let folders = PathBuf::from(target).join("delegation-restart-scenes");
    let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let folder = folders.join(format!("{}-{started}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    Ok(folder.join("threads.sqlite3"))
}
