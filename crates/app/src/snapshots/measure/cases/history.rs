use std::sync::Arc;
use std::time::{Duration, Instant};

use avcode_engine::{EngineConfig, LogError, LogStore, MemoryLog, ThreadLog};
use avcode_events::{ReplayPage, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ThreadLogPage};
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
    let config = EngineConfig::default().log_store(Arc::new(Seed));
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
            if loaded != TURNS {
                return Err(format!("replay loaded {loaded} of {TURNS} turns").into());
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
                    tab.copy.borrow().timeline.prompts().len(),
                )
            })
        })
        .ok_or("no thread replay".into())
}

#[derive(Debug)]
struct Seed;

impl LogStore for Seed {
    fn open(&self, _: &ThreadId) -> std::result::Result<Box<dyn ThreadLog>, LogError> {
        Ok(Box::<SeededLog>::default())
    }
}

#[derive(Debug, Default)]
struct SeededLog(MemoryLog);

impl ThreadLog for SeededLog {
    fn last_seq(&self) -> Option<Seq> {
        self.0.last_seq()
    }

    fn append(&mut self, entry: &ThreadLogEntry) -> std::result::Result<(), LogError> {
        self.append_batch(std::slice::from_ref(entry))
    }

    fn append_batch(&mut self, entries: &[ThreadLogEntry]) -> std::result::Result<(), LogError> {
        let seed = self.0.last_seq().is_none() && !entries.is_empty();
        self.0.append_batch(entries)?;
        if seed {
            let mut seq = self.0.last_seq().map_or(Seq::FIRST, Seq::next);
            let entries: Vec<_> = turns()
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
            self.0.append_batch(&entries)?;
        }
        Ok(())
    }

    fn read_after(&self, after: Option<Seq>) -> std::result::Result<Vec<ThreadLogEntry>, LogError> {
        self.0.read_after(after)
    }

    fn read_page(
        &self,
        after: Option<Seq>,
        page: ReplayPage,
    ) -> std::result::Result<ThreadLogPage, LogError> {
        self.0.read_page(after, page)
    }
}
