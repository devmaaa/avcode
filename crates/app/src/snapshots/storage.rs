//! Storage scenes and a two-process, headless restart check.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use avcode_engine::{EngineConfig, LogError, LogStore, MemoryLog, Script, ThreadLog};
use avcode_events::{Seq, ThreadEvent, ThreadId, ThreadLogEntry};
use gpui_kit::component::ThemeMode;
use gpui_kit::{px, size};

use super::{Fixture, Result, scenes};
use crate::thread::Item;

const NOTE: &str = "snapshot-note";
const PAUSE: &str = "snapshot-pause";
const FAULT: &str = "snapshot-fault";
const ROOT: &str = "Review the replay checks";
const CHILD: &str = "Check the saved sequence";
const INTERRUPTED: &str = "Check the remaining fixtures";
const SAVED: &str = "The first fixture matches the recorded sequence.";
const UNSAVED: &str = "The next fixture matches too.";

pub(super) fn scripts(config: EngineConfig) -> EngineConfig {
    config
        .script(NOTE, Script::new().emit(Duration::ZERO, chunk(SAVED)))
        .script(
            PAUSE,
            Script::new()
                .emit(Duration::ZERO, chunk(SAVED))
                .emit(Duration::from_secs(30), chunk(UNSAVED)),
        )
        .script(
            FAULT,
            Script::new()
                .emit(Duration::ZERO, chunk(SAVED))
                .emit(Duration::ZERO, chunk(UNSAVED)),
        )
}

fn chunk(text: &str) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

pub(super) fn tree(fixture: &mut Fixture) -> Result<()> {
    let (root, _) = seed_tree(fixture)?;
    completed_thread(fixture, "Review the fixture manifest", None)?;
    fixture.open(&root)?;
    fixture.wait("saved roots and children to be listed", |view| {
        view.thread_rows().is_some_and(|rows| rows.len() == 4)
    })?;
    fixture.update(|view, window, cx| {
        let events = view
            .thread_rows()
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let mut summary = row.summary.as_ref().clone();
                let age = (index as u64 + 1) * 97_000;
                summary.created_at_ms = summary.created_at_ms.saturating_sub(age);
                summary.updated_at_ms = summary.updated_at_ms.saturating_sub(age);
                avcode_events::EngineEvent::ThreadSummaryChanged { summary }
            })
            .collect();
        view.apply_batch(events, window, cx);
    })
}

fn seed_tree(fixture: &mut Fixture) -> Result<(ThreadId, ThreadId)> {
    let root = completed_thread(fixture, ROOT, None)?;
    let child = completed_thread(fixture, CHILD, Some(root.clone()))?;
    completed_thread(fixture, "Review the cancellation case", Some(root.clone()))?;
    Ok((root, child))
}

fn completed_thread(
    fixture: &mut Fixture,
    title: &str,
    parent: Option<ThreadId>,
) -> Result<ThreadId> {
    let id = fixture.start(NOTE, parent)?;
    fixture.prompt(title)?;
    fixture.wait(
        "the scripted turn to finish and its title to be listed",
        |view| {
            scenes::ended(view)
                && view.thread_rows().is_some_and(|rows| {
                    rows.iter()
                        .any(|row| row.summary.info.id == id && row.summary.title == title)
                })
        },
    )?;
    Ok(id)
}

pub(super) fn failed_store(config: EngineConfig) -> EngineConfig {
    config.log_store(Arc::new(FailingStore))
}

pub(super) fn failed(fixture: &mut Fixture, recover: bool) -> Result<()> {
    let id = fixture.start(FAULT, None)?;
    fixture.prompt(INTERRUPTED)?;
    fixture.wait("the saved answer and the save failure", |view| {
        view.active_tab().is_some_and(|tab| {
            !tab.running()
                && tab
                    .notice
                    .as_ref()
                    .is_some_and(|notice| notice.contains("Could not save the turn"))
                && scenes::answer_len(view) == SAVED.len()
        })
    })?;
    if recover {
        fixture.cx.update(|cx| {
            fixture
                .view
                .update(cx, |view, _| view.unload_active_thread());
        });
        fixture.open(&id)?;
        // The app's initial *page* is a read-only storage query. A full
        // engine replay reopens and repairs an interrupted in-memory log.
        if !fixture.update(|view, _, _| view.replay_for_snapshot_repair(id))? {
            return Err("could not request the in-memory replay repair".into());
        }
        fixture.wait("the recorded interruption", interrupted)?;
        if fixture.read(scenes::answer_len) != SAVED.len() {
            return Err("the repaired turn did not preserve the saved answer".into());
        }
    }
    Ok(())
}

fn interrupted(view: &crate::view::WorkspaceView) -> bool {
    view.active_tab().is_some_and(|tab| {
        !tab.running()
            && tab.copy.borrow().items().iter().any(|item| {
                matches!(
                    item, Item::TurnEnd { reason, detail, .. }
                        if reason.is_interrupted(detail.as_deref())
                )
            })
    })
}

pub(super) fn check_persistence(mut args: impl Iterator<Item = String>) -> Result<()> {
    let mode = args
        .next()
        .ok_or("use check-persistence seed|reopen DATA_ROOT")?;
    let root = args.next().ok_or("a temporary data root is required")?;
    if args.next().is_some() {
        return Err("use check-persistence seed|reopen DATA_ROOT".into());
    }
    let config = scripts(crate::data::config(Path::new(&root), true)?);
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(760.)), ThemeMode::Light)?;
    match mode.as_str() {
        "seed" => seed_disk(&mut fixture),
        "reopen" => reopen_disk(&mut fixture),
        _ => Err("use check-persistence seed|reopen DATA_ROOT".into()),
    }
}

fn seed_disk(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("the empty thread list", |view| {
        view.thread_rows().is_some_and(<[_]>::is_empty)
    })?;
    seed_tree(fixture)?;
    fixture.start(PAUSE, None)?;
    fixture.prompt(INTERRUPTED)?;
    fixture.wait("the first part of a turn to reach disk", |view| {
        view.active_tab().is_some_and(|tab| tab.running())
            && scenes::answer_len(view) == SAVED.len()
    })?;
    log::info!("saved three finished threads and one open turn");
    Ok(())
}

fn reopen_disk(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("the saved thread tree at startup", |view| {
        view.thread_rows().is_some_and(|rows| rows.len() == 4)
    })?;
    let (child, paused) = fixture.read(|view| {
        let rows = view.thread_rows().unwrap_or_default();
        let root = rows.iter().find(|row| row.summary.title == ROOT);
        let child = rows.iter().find(|row| {
            row.summary.title == CHILD
                && row.depth == 1
                && root.is_some_and(|root| {
                    row.summary.info.parent.as_ref() == Some(&root.summary.info.id)
                })
        });
        let paused = rows
            .iter()
            .find(|row| row.summary.title == INTERRUPTED && row.depth == 0);
        (
            child.map(|row| row.summary.info.id.clone()),
            paused.map(|row| row.summary.info.id.clone()),
        )
    });
    // How each turn ended comes back from disk: the finished child's as
    // completed, the turn open at shutdown as interrupted by the repair.
    let endings = fixture.read(|view| {
        let rows = view.thread_rows().unwrap_or_default();
        let ending = |id: &Option<ThreadId>| {
            rows.iter()
                .find(|row| Some(&row.summary.info.id) == id.as_ref())
                .and_then(|row| row.summary.last_turn_end)
                .map(|end| end.reason)
        };
        (ending(&child), ending(&paused))
    });
    if endings
        != (
            Some(avcode_events::StopReason::Completed),
            Some(avcode_events::StopReason::Interrupted),
        )
    {
        return Err(format!("the saved endings read {endings:?} after a restart").into());
    }
    fixture.open(&paused.ok_or("missing interrupted thread")?)?;
    fixture.wait("the shutdown interruption to be replayed", interrupted)?;
    if fixture.read(scenes::answer_len) != SAVED.len() {
        return Err("the interrupted turn did not keep its saved answer".into());
    }
    fixture.open(&child.ok_or("missing saved child")?)?;
    if fixture.read(scenes::answer_len) != SAVED.len() {
        return Err("the saved child did not replay its original answer".into());
    }
    fixture.prompt("Continue the saved thread")?;
    fixture.wait("the resumed turn to finish in the same thread", |view| {
        scenes::ended(view)
            && view.active_tab().is_some_and(|tab| {
                let copy = tab.copy.borrow();
                matches!(copy.items(), [Item::User { text: first }, Item::Message { .. },
                Item::User { text: second }, Item::Message { .. }]
                if first == CHILD && second == "Continue the saved thread")
            })
    })?;
    log::info!("loaded four saved threads, replayed the interruption and continued a saved child");
    Ok(())
}

#[derive(Debug)]
struct FailingStore;

impl LogStore for FailingStore {
    fn open(&self, _: &ThreadId) -> std::result::Result<Box<dyn ThreadLog>, LogError> {
        Ok(Box::new(FailingLog(MemoryLog::default())))
    }
}

#[derive(Debug)]
struct FailingLog(MemoryLog);

impl ThreadLog for FailingLog {
    fn last_seq(&self) -> Option<Seq> {
        self.0.last_seq()
    }

    fn append(&mut self, entry: &ThreadLogEntry) -> std::result::Result<(), LogError> {
        if matches!(&entry.event, ThreadEvent::MessageChunk { text } if text == UNSAVED) {
            return Err(LogError::new("The database refused the next write."));
        }
        self.0.append(entry)
    }

    fn read_after(&self, after: Option<Seq>) -> std::result::Result<Vec<ThreadLogEntry>, LogError> {
        self.0.read_after(after)
    }
}
