use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use avcode_engine::{EngineConfig, LogError, LogStore, MemoryLog, ThreadLog};
use avcode_events::{
    ReplayPage, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ThreadLogPage, ToolCall, ToolCallId,
    ToolCallUpdate, ToolKind, ToolStatus, TurnId,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ListOffset, px, size};

use super::{CLOCK, chunk, end, list, prompt, wheel};
use crate::snapshots::{Fixture, Result, measure::report::Samples};

const TURNS: usize = 2_000;

pub(super) fn turns() -> impl Iterator<Item = ThreadEvent> {
    (1..=TURNS).flat_map(|turn| {
        [
            prompt(&format!("Review log entry **{turn:04}**.")),
            chunk("The saved sequence matches the recorded entry."),
            end(),
        ]
    })
}

pub(super) fn play(mode: ThemeMode, samples: &mut Samples) -> Result<()> {
    let config = EngineConfig::default().log_store(Arc::new(Seed::default()));
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(760.)), mode)?;
    let id = fixture.start("markdown-tour", None)?;
    fixture.update(|view, _, cx| {
        view.set_snapshot_clock(|| CLOCK, cx);
        view.unload_active_thread();
    })?;
    fixture.open(&id)?;
    let (has_older, loaded) = history(&mut fixture)?;
    if !has_older || loaded == 0 || loaded >= TURNS {
        return Err("the prepared log did not open at its newest page".into());
    }
    let list = list(&mut fixture)?;
    if fixture.window(|window, _| window.try_find("conversation").is_none())? {
        return Err("the thread viewport was not rendered".into());
    }
    let deadline = Instant::now() + Duration::from_secs(35);
    loop {
        let (older, loaded) = history(&mut fixture)?;
        let position = list.logical_scroll_top();
        if !older && position.item_ix == 0 {
            if !fixture.read(|view| {
                view.active_tab()
                    .is_some_and(|tab| tab.history.shown().0 == Some(Seq::FIRST))
            }) {
                return Err("replay did not reach the first entry".into());
            }
            break;
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "paging stalled at row {} with {loaded} turns",
                position.item_ix
            )
            .into());
        }
        if older && position.item_ix == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        samples.frame(&mut fixture, "scroll-page", |fixture| {
            if list.logical_scroll_top().item_ix <= 2 && older {
                list.scroll_to(ListOffset {
                    item_ix: 2,
                    offset_in_item: px(2.),
                });
            }
            wheel(fixture, "conversation", 510.)
        })?;
    }
    samples.picture(&mut fixture)
}

fn history(fixture: &mut Fixture) -> Result<(bool, usize)> {
    fixture
        .read(|view| {
            view.active_tab().map(|tab| {
                (
                    tab.history.has_older(),
                    tab.conversation_copy().borrow().timeline.prompts().len(),
                )
            })
        })
        .ok_or("no thread replay".into())
}

#[derive(Debug, Default)]
pub(super) struct Seed {
    pub(super) log: Arc<Mutex<MemoryLog>>,
    pub(super) long_turn: bool,
}

impl LogStore for Seed {
    fn open(&self, _: &ThreadId) -> std::result::Result<Box<dyn ThreadLog>, LogError> {
        Ok(Box::new(SeededLog {
            log: self.log.clone(),
            long_turn: self.long_turn,
        }))
    }
}

#[derive(Debug)]
struct SeededLog {
    log: Arc<Mutex<MemoryLog>>,
    long_turn: bool,
}

impl ThreadLog for SeededLog {
    fn last_seq(&self) -> Option<Seq> {
        self.log.lock().ok()?.last_seq()
    }

    fn append(&mut self, entry: &ThreadLogEntry) -> std::result::Result<(), LogError> {
        self.append_batch(std::slice::from_ref(entry))
    }

    fn append_batch(&mut self, entries: &[ThreadLogEntry]) -> std::result::Result<(), LogError> {
        let mut log = self
            .log
            .lock()
            .map_err(|_| LogError::new("prepared log lock was poisoned"))?;
        let seed = log.last_seq().is_none() && !entries.is_empty();
        log.append_batch(entries)?;
        if seed {
            let mut seq = log.last_seq().map_or(Seq::FIRST, Seq::next);
            let long = self
                .long_turn
                .then(|| long_turn(TurnId(Seq(seq.0 + (3 * TURNS) as u64))));
            let entries: Vec<_> = turns()
                .chain(long.into_iter().flatten())
                .map(|event| {
                    let entry = ThreadLogEntry {
                        seq,
                        time_ms: CLOCK,
                        event,
                    };
                    seq = seq.next();
                    entry
                })
                .collect();
            log.append_batch(&entries)?;
        }
        Ok(())
    }

    fn read_after(&self, after: Option<Seq>) -> std::result::Result<Vec<ThreadLogEntry>, LogError> {
        self.log
            .lock()
            .map_err(|_| LogError::new("prepared log lock was poisoned"))?
            .read_after(after)
    }

    fn read_page(
        &self,
        after: Option<Seq>,
        page: ReplayPage,
    ) -> std::result::Result<ThreadLogPage, LogError> {
        self.log
            .lock()
            .map_err(|_| LogError::new("prepared log lock was poisoned"))?
            .read_page(after, page)
    }
}

fn long_turn(turn: TurnId) -> Vec<ThreadEvent> {
    let mut events = vec![prompt("Review the long log")];
    for index in 0..800 {
        if index % 160 == 0 {
            let id = ToolCallId::new(format!("compaction-{index}"));
            events.push(ThreadEvent::ToolCall(ToolCall::new(
                id.clone(),
                "Compact context",
                ToolKind::Think,
            )));
            events.push(ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id).status(ToolStatus::Completed),
            ));
        }
        events.push(ThreadEvent::MessageItem {
            id: format!("answer-{index}"),
        });
        if index == 250 {
            events.push(chunk(&"A paragraph of a long reply.\n\n".repeat(1_200)));
        } else {
            events.push(chunk("A numbered reply from the long turn."));
        }
        if index == 400 {
            events.extend(super::children::delegation("review-history", turn));
        }
    }
    events.push(end());
    events
}
