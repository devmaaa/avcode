use std::time::{Duration, Instant};

use avcode_engine::stress_data::Store;
use avcode_events::{ReplayPage, Seq, ThreadEvent};
use gpui_kit::profiler::{FrameEvent, FrameTimingCollector};
use serde_json::json;

use super::*;

const INTERVAL: Duration = Duration::from_micros(16_667);

pub(super) fn run(entries: usize, chunks: usize, pages: usize, short: bool) -> Result<()> {
    let data = Data::new()?;
    let _ = data.seed(&[session(entries, !short)], true, false)?;
    let id = Data::id(0);
    let store = Store::open_read_only(data.path())?;
    let (mut fixture, clock) = setup(&data, Script::new().waiting_chunks(chunks))?;
    fixture.open(&id)?;
    park(&mut fixture, &id, pages)?;
    gpui_kit::profiler::set_trace_enabled(true);
    let reading = stream(&mut fixture, &clock, &id, &store, chunks, true)?;
    fixture.update(|view, _, cx| view.latest_reply(cx))?;
    fixture.wait("the following view", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.list.is_following_tail() && !tab.history.waiting())
    })?;
    let following = stream(&mut fixture, &clock, &id, &store, chunks, false)?;
    verify(
        reading && following,
        "a live stream exceeded its queue, read, permission or frame budget",
    )
}

fn park(fixture: &mut Fixture, id: &ThreadId, pages: usize) -> Result<()> {
    let list = list(fixture)?;
    for _ in 0..pages {
        verify(
            history::has_page(fixture, true),
            "the parked reader ran out of older pages",
        )?;
        list.pause_following_tail();
        list.scroll_to(ListOffset {
            item_ix: 2,
            offset_in_item: px(2.),
        });
        fixture.frame()?;
        fixture.update(|view, _, cx| view.load_older_near_top(id, cx))?;
        fixture.wait("the older page before streaming", |view| {
            view.active_tab().is_some_and(|tab| !tab.history.waiting())
        })?;
    }
    verify(
        fixture.read(|view| view.active_tab().is_some_and(|tab| tab.history.detached())),
        "the reading window did not detach",
    )
}

fn stream(
    fixture: &mut Fixture,
    clock: &Cell<u64>,
    id: &ThreadId,
    store: &Store,
    chunks: usize,
    parked: bool,
) -> Result<bool> {
    let prior = tail(fixture, id).ok_or("live thread has no saved tail")?;
    let mark = anchor(fixture).map(|(seq, _)| seq);
    let _ = fixture.read(crate::view::WorkspaceView::snapshot_queue_depths);
    let mut samples = StreamSamples::default();
    let mut frames = FrameTimingCollector::new();
    let start = Instant::now();
    verify(
        fixture.read(|view| view.snapshot_send_prompt(id.clone(), "Read while permission waits")),
        "the generated prompt did not reach the engine",
    )?;
    let mut next_tick = start;
    let saved = loop {
        next_tick += INTERVAL;
        let sleep = next_tick.saturating_duration_since(Instant::now());
        if !sleep.is_zero() {
            std::thread::sleep(sleep);
        }
        advance(fixture, clock, INTERVAL);
        fixture.window(|window, cx| window.simulate_next_frame(cx))?;
        samples.observe(fixture, &mut frames, id, mark, parked)?;
        if tail(fixture, id).is_some_and(|seq| seq.0 >= prior.0 + chunks as u64)
            && let Some(saved) = completed_at(store, id, prior)?
            && tail(fixture, id).is_some_and(|seq| seq >= saved)
        {
            break saved;
        }
        verify(
            start.elapsed() < Duration::from_secs(100),
            "the live view did not reach the end of the stream",
        )?;
    };
    let elapsed = start.elapsed();
    let saved_chunks = saved_chunks(store, id, prior, saved)?;
    let refused = refuse(fixture, id)?;
    let stats = samples.finish(parked, elapsed, chunks, saved_chunks, refused)?;
    Ok(stats)
}

fn completed_at(store: &Store, id: &ThreadId, prior: Seq) -> Result<Option<Seq>> {
    let page = store.read_page(
        id,
        Some(prior),
        ReplayPage {
            before: None,
            limit: 1,
            forward: false,
        },
    )?;
    Ok(page.entries.first().and_then(|entry| match &entry.event {
        ThreadEvent::EngineNotice { text }
            if text == "Generated stream reached its final chunk." =>
        {
            Some(entry.seq)
        }
        _ => None,
    }))
}

fn saved_chunks(store: &Store, id: &ThreadId, mut after: Seq, through: Seq) -> Result<i64> {
    let mut count = 0;
    while after < through {
        let page = store.read_page(
            id,
            Some(after),
            ReplayPage {
                before: Some(through.next()),
                limit: 512,
                forward: true,
            },
        )?;
        let Some(last) = page.entries.last() else {
            break;
        };
        after = last.seq;
        count += page
            .entries
            .iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::MessageChunk { .. }))
            .count() as i64;
    }
    Ok(count)
}

fn refuse(fixture: &mut Fixture, id: &ThreadId) -> Result<bool> {
    fixture.permission_ready()?;
    if fixture.click("permission-reject").is_err() {
        let permission = fixture
            .read(|view| {
                view.delegation_summary(id).and_then(|summary| {
                    summary
                        .pending_permissions
                        .first()
                        .map(|row| row.id.clone())
                })
            })
            .ok_or("the waiting permission disappeared before refusal")?;
        fixture.click("needs-you")?;
        fixture.wait("the permission in Needs you", |view| {
            view.snapshot_attention_reviews_ready()
        })?;
        fixture.permission_ready()?;
        fixture.click(format!("answer-{id}-{}-reject", permission.0))?;
    }
    fixture.wait("the refusal and turn ending", |view| {
        view.delegation_summary(id).is_some_and(|summary| {
            summary.pending_permissions.is_empty()
                && summary.activity == avcode_events::ThreadActivity::Idle
        })
    })?;
    Ok(true)
}

#[derive(Default)]
struct StreamSamples {
    frames: Vec<f64>,
    event_depth: usize,
    writer_depth: usize,
    peak_held: usize,
    peak_held_entries: usize,
    peak_rss: u64,
    anchor_misses: usize,
    tail_pauses: usize,
    waiting_samples: usize,
    missing_refusals: usize,
}

impl StreamSamples {
    fn observe(
        &mut self,
        fixture: &mut Fixture,
        collector: &mut FrameTimingCollector,
        id: &ThreadId,
        mark: Option<Seq>,
        parked: bool,
    ) -> Result<()> {
        self.frames
            .extend(
                collector
                    .collect_unseen()
                    .into_iter()
                    .filter_map(|event| match event {
                        FrameEvent::Draw(frame) => Some(ms(frame.draw_duration())),
                        FrameEvent::Present(_) => None,
                    }),
            );
        let (event_depth, writer_depth) =
            fixture.read(crate::view::WorkspaceView::snapshot_queue_depths);
        self.event_depth = self.event_depth.max(event_depth);
        self.writer_depth = self.writer_depth.max(writer_depth);
        let held = fixture.read(crate::view::WorkspaceView::loaded_history);
        self.peak_held = self.peak_held.max(held.bytes);
        self.peak_held_entries = self.peak_held_entries.max(held.entries);
        self.peak_rss = self.peak_rss.max(process_memory()?.0);
        self.anchor_misses += usize::from(parked && anchor(fixture).map(|(seq, _)| seq) != mark);
        self.tail_pauses += usize::from(!parked && !list(fixture)?.is_following_tail());
        let waiting = fixture.read(|view| {
            view.delegation_summary(id)
                .is_some_and(|summary| !summary.pending_permissions.is_empty())
        });
        if waiting {
            self.waiting_samples += 1;
            let visible = fixture.window(|window, _| {
                ["permission-reject", "needs-you"]
                    .into_iter()
                    .any(|id| window.try_find(id).is_some_and(|button| button.visible()))
            })?;
            self.missing_refusals += usize::from(!visible);
        }
        Ok(())
    }

    fn finish(
        mut self,
        parked: bool,
        elapsed: Duration,
        chunks: usize,
        saved: i64,
        refused: bool,
    ) -> Result<bool> {
        self.frames.sort_unstable_by(f64::total_cmp);
        let p95 = self
            .frames
            .get((95 * self.frames.len()).div_ceil(100).saturating_sub(1))
            .copied();
        let worst = self.frames.last().copied();
        emit(&json!({
            "case": "live", "parked": parked, "chunks": chunks, "committed_chunks": saved,
            "elapsed_ms_including_delivery": ms(elapsed), "chunks_per_second_end_to_end": chunks as f64 / elapsed.as_secs_f64(),
            "frames": self.frames.len(), "p95_ms": p95, "worst_ms": worst,
            "event_queue_high": self.event_depth, "writer_queue_sampled_high": self.writer_depth,
            "peak_held_bytes": self.peak_held, "peak_held_entries": self.peak_held_entries, "peak_sampled_rss": self.peak_rss,
            "anchor_misses": self.anchor_misses, "tail_pauses": self.tail_pauses,
            "waiting_samples": self.waiting_samples, "missing_refuse_samples": self.missing_refusals, "refused": refused,
        }))?;
        let time_ok = !cfg!(not(debug_assertions))
            || (p95.is_some_and(|ms| ms < 8.3) && worst.is_some_and(|ms| ms <= 16.7));
        Ok(saved == chunks as i64
            && self.event_depth <= 512
            && self.writer_depth <= 64
            && self.peak_held <= 2 * WINDOW_BYTES
            && self.peak_held_entries <= 2 * WINDOW_ENTRIES
            && self.anchor_misses == 0
            && self.tail_pauses == 0
            && refused
            && self.waiting_samples > 0
            && self.missing_refusals == 0
            && time_ok)
    }
}
