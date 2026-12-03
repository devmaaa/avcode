//! Generated long-session checks through the headless app's normal controls.

mod controls;
mod history;
mod live;
mod many;

use std::cell::Cell;
use std::io::{self, Write as _};
use std::rc::Rc;
use std::time::Duration;

use avcode_engine::{
    EngineConfig, Script,
    session_measure::{heap_in_use, process_footprint, process_memory},
    stress_data::{CLOCK, Data, SEED, Session},
};
use avcode_events::{Seq, ThreadId};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ListOffset, ListState, px, size};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;

use crate::snapshots::{Fixture, Result};
use crate::thread_tab::{WINDOW_BYTES, WINDOW_ENTRIES};

const CACHE_BYTES: usize = 32 * 1024 * 1024;

/// Two threads' history windows are full after about 13 simulated
/// minutes; the short soak judges the 120 minutes after its warm-up (a
/// simulated minute takes a few milliseconds).
const SHORT_SOAK: many::Soak = many::Soak {
    threads: 2,
    minutes: 140,
    warmup: 20,
};
/// Eight threads take about 100 simulated minutes to fill their windows.
const FULL_SOAK: many::Soak = many::Soak {
    threads: 8,
    minutes: 240,
    warmup: 120,
};

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let case = args.next().ok_or("name a stress case")?;
    let count = args
        .next()
        .map(|count| count.parse::<usize>())
        .transpose()?;
    match (case.as_str(), count) {
        ("short", None) => {
            for result in [
                history::run(900, true, true),
                controls::run(100, true),
                live::run(900, 128, 4, true),
                many::run(16, 12, true),
                many::soak(SHORT_SOAK),
            ] {
                result?;
            }
            Ok(())
        }
        ("open" | "walk", Some(entries)) if entries > 0 => {
            history::run(entries, case == "walk", false)
        }
        ("controls", None) => controls::run(50_000, false),
        ("live", None) => live::run(50_000, 20_000, 100, false),
        ("live-short", None) => live::run(900, 128, 4, true),
        ("many", None) => many::run(500, 600, false),
        ("soak", None) => many::soak(FULL_SOAK),
        _ => Err(
            "usage: measure stress [short|open ENTRIES|walk ENTRIES|controls|live|many|soak]"
                .into(),
        ),
    }
}

fn session(len: usize, tool_originals: bool) -> Session {
    Session {
        len,
        seed: SEED,
        tool_originals,
    }
}

fn setup(data: &Data, script: Script) -> Result<(Fixture, Rc<Cell<u64>>)> {
    let config = EngineConfig::default()
        .database_path(data.path())
        .script(avcode_engine::stress_data::SCRIPT, script);
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(760.)), ThemeMode::Light)?;
    let clock = Rc::new(Cell::new(CLOCK + 7_200_000));
    let wall = clock.clone();
    fixture.update(|view, _, cx| view.set_snapshot_clock(move || wall.get(), cx))?;
    Ok((fixture, clock))
}

fn advance(fixture: &mut Fixture, clock: &Cell<u64>, duration: Duration) {
    clock.set(clock.get() + duration.as_millis() as u64);
    fixture.cx.advance_clock(duration);
}

fn list(fixture: &mut Fixture) -> Result<ListState> {
    fixture
        .read(|view| view.active_tab().map(|tab| tab.list.clone()))
        .ok_or("no conversation list".into())
}

fn anchor(fixture: &mut Fixture) -> Option<(Seq, ListOffset)> {
    fixture.read(|view| view.active_tab().and_then(|tab| tab.anchor()))
}

fn sqlite(data: &Data) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        data.path(),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}

fn press(fixture: &mut Fixture, key: &str) -> Result<()> {
    fixture.window(|window, cx| window.press(key, cx))
}

fn emit(value: &impl Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    writeln!(&mut out)?;
    Ok(())
}

fn verify(condition: bool, error: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(error.to_owned().into())
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.
}

fn tail(fixture: &mut Fixture, id: &ThreadId) -> Option<Seq> {
    fixture.read(|view| {
        view.snapshot_thread_tab(id)
            .and_then(|tab| tab.copy.borrow().last_seq())
    })
}
