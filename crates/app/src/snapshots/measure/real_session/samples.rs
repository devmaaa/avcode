//! Observe test-platform draws without forcing a clean window to draw.

use std::time::{Duration, Instant};

use avcode_engine::session_measure::{Page, process_memory};
use gpui_kit::profiler::{FrameEvent, FrameTiming, FrameTimingCollector};
use serde_json::{Value, json};

use super::{StageError, print};
use crate::snapshots::{Fixture, Result, measure::work};

const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);
const WAIT: Duration = Duration::from_secs(45);

pub(super) struct Samples {
    started: Instant,
    collector: FrameTimingCollector,
    peak_before: u64,
    rss_before: u64,
    callbacks: usize,
    callback_polls: usize,
    engine_frame_polls: usize,
    pump_max: Duration,
}

impl Samples {
    pub(super) fn new() -> Result<Self> {
        let (rss_before, peak_before) = process_memory()?;
        work::start();
        Ok(Self {
            started: Instant::now(),
            collector: FrameTimingCollector::new(),
            peak_before,
            rss_before,
            callbacks: 0,
            callback_polls: 0,
            engine_frame_polls: 0,
            pump_max: Duration::ZERO,
        })
    }

    pub(super) fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    pub(super) fn pump(&mut self, fixture: &mut Fixture, advance: Duration) -> Result<()> {
        let started = Instant::now();
        if advance.is_zero() {
            fixture.cx.run_until_parked();
        } else {
            fixture.cx.advance_clock(advance);
        }
        self.engine_frame_polls +=
            usize::from(fixture.read(crate::view::WorkspaceView::snapshot_engine_frame_queued));
        let callbacks = fixture.window(|window, cx| window.simulate_next_frame(cx))?;
        self.callbacks += callbacks;
        self.callback_polls += usize::from(callbacks != 0);
        self.pump_max = self.pump_max.max(started.elapsed());
        Ok(())
    }

    pub(super) fn wait(
        &mut self,
        fixture: &mut Fixture,
        label: &'static str,
        mut ready: impl FnMut(&mut Fixture) -> Result<bool>,
    ) -> Result<()> {
        let started = Instant::now();
        loop {
            self.pump(fixture, Duration::ZERO)?;
            if ready(fixture)? {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(StageError(label).into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub(super) fn settle(&mut self, fixture: &mut Fixture) -> Result<()> {
        let start = Instant::now();
        for step in 1..=6 {
            sleep_until(start + FRAME_INTERVAL * step);
            self.pump(fixture, FRAME_INTERVAL)?;
        }
        Ok(())
    }

    pub(super) fn draws(&mut self) -> Vec<FrameTiming> {
        self.collector
            .collect_unseen()
            .into_iter()
            .filter_map(|event| match event {
                FrameEvent::Draw(frame) => Some(frame),
                FrameEvent::Present(_) => None,
            })
            .collect()
    }

    pub(super) fn finish(
        mut self,
        case: &str,
        phase: &str,
        pages: &[Page],
        extra: Value,
    ) -> Result<()> {
        let wall = self.elapsed();
        let (rss, peak) = process_memory()?;
        let events = self.draws();
        let first_draw = events
            .first()
            .map(|frame| ms(frame.draw_end.saturating_duration_since(self.started)));
        let last_draw = events
            .last()
            .map(|frame| ms(frame.draw_end.saturating_duration_since(self.started)));
        let mut draws: Vec<_> = events
            .into_iter()
            .map(|frame| ms(frame.draw_duration()))
            .collect();
        draws.sort_unstable_by(f64::total_cmp);
        let p95 = (draws.len() * 95).div_ceil(100).saturating_sub(1);
        print(&json!({
            "case": case, "phase": phase, "wall_ms": ms(wall), "first_draw_ms": first_draw,
            "last_draw_ms": last_draw,
            "frames": draws.len(), "p95_ms": draws.get(p95),
            "worst_ms": draws.last(), "over_8_3": draws.iter().filter(|&&t| t > 8.3).count(),
            "over_16_7": draws.iter().filter(|&&t| t > 16.7).count(),
            "rss_before": self.rss_before, "rss_after": rss, "peak_rss": peak, "peak_before": self.peak_before,
            "pump_max_ms": ms(self.pump_max), "frame_callbacks": self.callbacks,
            "polls_with_callbacks": self.callback_polls, "polls_with_engine_callback": self.engine_frame_polls,
            "pages": pages.len(), "entries": pages.iter().map(|p| p.entries).sum::<u64>(),
            "event_json_bytes": pages.iter().map(|p| p.json_bytes).sum::<u64>(),
            "work": work::finish(), "detail": extra,
        }))
    }
}

pub(super) fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.
}

pub(super) fn sleep_until(at: Instant) {
    let delay = at.saturating_duration_since(Instant::now());
    if !delay.is_zero() {
        std::thread::sleep(delay);
    }
}
