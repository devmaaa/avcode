//! Private saved-thread measurements. Workloads run in separate headless processes.

mod history;
mod samples;
mod scenarios;
mod stream;

use std::io::{self, Write as _};
use std::path::Path;
use std::process::Command;

use avcode_engine::session_measure::{self, Data};
use serde::Serialize;
use serde_json::json;

use crate::snapshots::Result;

const CASES: &[&str] = &[
    "cold",
    "history",
    "find",
    "copy",
    "stream-tail",
    "stream-reading",
    "switch",
    "idle",
];

pub(super) fn convert(mut args: impl Iterator<Item = String>) -> Result<()> {
    protect();
    let source = args.next().ok_or("missing source")?;
    let name = args.next().ok_or("missing data folder name")?;
    if args.next().is_some() {
        return Err("usage: measure real-convert SOURCE DATA_NAME".into());
    }
    match session_measure::convert(Path::new(&source), &name) {
        Ok(counts) => print(&counts),
        Err(error) => {
            writeln!(
                io::stderr().lock(),
                "conversion failed ({})",
                safe_error(&*error)
            )?;
            Err(error)
        }
    }
}

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    protect();
    let folder = args.next().ok_or("missing data folder")?;
    let filter = args.next();
    if args.next().is_some() || filter.as_deref().is_some_and(|name| !CASES.contains(&name)) {
        writeln!(
            io::stderr().lock(),
            "usage: measure real-session DATA_FOLDER [CASE]"
        )?;
        return Err("unknown saved thread measurement".into());
    }
    if Data::open(Path::new(&folder)).is_err() {
        writeln!(
            io::stderr().lock(),
            "use a converted data folder under target/real-session"
        )?;
        return Err("invalid converted data folder".into());
    }
    let mut failed = false;
    for &case in CASES
        .iter()
        .filter(|&&case| filter.as_deref().is_none_or(|name| name == case))
    {
        let output = Command::new(std::env::current_exe()?)
            .args(["measure", "real-worker", &folder, case])
            .output()?;
        io::stdout().write_all(&output.stdout)?;
        if !output.status.success() {
            failed = true;
            print(&json!({"case": case, "failed": true, "exit_code": output.status.code()}))?;
        }
    }
    if failed {
        return Err("a saved thread measurement failed".into());
    }
    Ok(())
}

pub(super) fn worker(mut args: impl Iterator<Item = String>) -> Result<()> {
    protect();
    let folder = args.next().ok_or("missing data folder")?;
    let data = Data::open(Path::new(&folder))?;
    let case = args.next().ok_or("missing case")?;
    if !CASES.contains(&case.as_str()) || args.next().is_some() {
        return Err("invalid measurement worker arguments".into());
    }
    match scenarios::run(&case, &data) {
        Ok(()) => Ok(()),
        Err(error) => {
            print(&json!({"case": case, "error": safe_error(&*error)}))?;
            Err(error)
        }
    }
}

fn protect() {
    log::set_max_level(log::LevelFilter::Off);
    std::panic::set_hook(Box::new(|info| {
        if let Some(location) = info.location() {
            let _ = writeln!(
                io::stderr().lock(),
                "measurement panic at {}:{}",
                location.file(),
                location.line()
            );
        }
    }));
}

fn safe_error(error: &(dyn std::error::Error + 'static)) -> &'static str {
    if let Some(error) = error.downcast_ref::<StageError>() {
        error.0
    } else if error.is::<io::Error>() {
        "I/O"
    } else {
        "measurement setup or operation"
    }
}

#[derive(Debug)]
struct StageError(&'static str);

impl std::fmt::Display for StageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for StageError {}

fn print(value: &impl Serialize) -> Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, value)?;
    writeln!(stdout)?;
    Ok(())
}
