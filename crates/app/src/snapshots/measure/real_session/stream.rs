//! Replay the translated tail as a live event stream, with no harness process.

use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use avcode_events::{Seq, ThreadEvent};
use gpui_kit::{ListOffset, px};
use serde_json::json;

use super::samples::{Samples, sleep_until};
use super::{Result, StageError, scenarios};
use crate::snapshots::{Fixture, thread_setup::timeline};

const CHUNK_BYTES: usize = 256;
const INTERVAL: Duration = Duration::from_micros(16_667);
type Delivery = (Instant, ThreadEvent);

#[derive(Default)]
struct DeliveryWork {
    late_sends: usize,
    late_receipts: usize,
    largest_batch: usize,
    anchor_changes: usize,
}

pub(super) fn play(fixture: &mut Fixture, case: &str, events: Vec<ThreadEvent>) -> Result<()> {
    let reading = case == "stream-reading";
    let list = scenarios::list(fixture)?;
    let mut sample = Samples::new()?;
    if reading {
        fixture.update(|_, _, cx| {
            list.scroll_to(ListOffset {
                item_ix: list.item_count() / 4,
                offset_in_item: px(0.),
            });
            cx.notify();
        })?;
    }
    sample.settle(fixture)?;
    if list.is_following_tail() == reading {
        return Err(StageError("unexpected initial stream scroll mode").into());
    }
    let events: Vec<_> = events.into_iter().flat_map(split).collect();
    let turns = events.iter().filter(|event| event.opens_turn()).count();
    let count = events.len();
    let mut sample = Samples::new()?;
    let work = deliver(fixture, &mut sample, events, reading)?;
    sample.settle(fixture)?;
    let following = list.is_following_tail();
    sample.finish(case, "replay", &[], json!({
        "injected_events": count, "turns": turns, "chunk_bytes_max": CHUNK_BYTES,
        "rate_hz": 60, "late_sends": work.late_sends, "late_receipts": work.late_receipts,
        "largest_batch": work.largest_batch, "anchor_changes": work.anchor_changes, "tail_following": following,
    }))?;
    if following == reading {
        return Err(StageError("stream changed the scroll mode").into());
    }
    Ok(())
}

fn deliver(
    fixture: &mut Fixture,
    sample: &mut Samples,
    events: Vec<ThreadEvent>,
    reading: bool,
) -> Result<DeliveryWork> {
    let anchor = position(fixture);
    let mut remaining = events.len();
    let (sender, receiver) = mpsc::channel();
    std::thread::scope(|scope| {
        let producer = scope.spawn(move || pace(events, &sender));
        let mut work = DeliveryWork::default();
        while remaining > 0 {
            let first = receiver
                .recv_timeout(Duration::from_secs(10))
                .map_err(|_| StageError("the paced stream ended before delivery"))?;
            let batch: Vec<_> = std::iter::once(first)
                .chain(receiver.try_iter())
                .map(|(scheduled, event)| {
                    work.late_receipts += usize::from(scheduled.elapsed() >= INTERVAL);
                    event
                })
                .collect();
            remaining -= batch.len();
            work.largest_batch = work.largest_batch.max(batch.len());
            let time_ms = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
            timeline::apply_at(fixture, batch, u64::try_from(time_ms)?)?;
            sample.pump(fixture, INTERVAL)?;
            if reading {
                work.anchor_changes += usize::from(position(fixture) != anchor);
            }
        }
        work.late_sends = producer
            .join()
            .map_err(|_| StageError("the paced stream producer failed"))?;
        Ok(work)
    })
}

fn pace(events: Vec<ThreadEvent>, sender: &Sender<Delivery>) -> usize {
    let mut scheduled = Instant::now();
    let mut late = 0;
    for event in events {
        sleep_until(scheduled);
        late += usize::from(scheduled.elapsed() >= INTERVAL);
        if sender.send((scheduled, event)).is_err() {
            break;
        }
        scheduled += INTERVAL;
    }
    late
}

fn position(fixture: &mut Fixture) -> Option<(Seq, ListOffset)> {
    fixture.read(|view| view.active_tab()?.anchor())
}

fn split(event: ThreadEvent) -> Vec<ThreadEvent> {
    match event {
        ThreadEvent::MessageChunk { text } => chunks(&text)
            .map(|text| ThreadEvent::MessageChunk { text })
            .collect(),
        ThreadEvent::ThoughtChunk { text } => chunks(&text)
            .map(|text| ThreadEvent::ThoughtChunk { text })
            .collect(),
        _ => vec![event],
    }
}

fn chunks(mut text: &str) -> impl Iterator<Item = String> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let end = text.floor_char_boundary(CHUNK_BYTES);
        let (chunk, rest) = text.split_at(end);
        text = rest;
        Some(chunk.to_owned())
    })
}
