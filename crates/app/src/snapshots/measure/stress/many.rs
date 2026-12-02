use std::time::{Duration, Instant};

use avcode_engine::stress_data::chunk;
use avcode_events::{ThreadActivity, ThreadEvent};
use serde_json::json;

use super::*;
use crate::view::WorkspaceView;

pub(super) fn run(threads: usize, idle_seconds: usize, short: bool) -> Result<()> {
    let data = Data::new()?;
    let sessions = (0..threads)
        .map(|index| {
            let len = match (index * 37) % 100 {
                0 if !short => 5_000,
                0..=6 => 900,
                7..=18 => 320,
                19..=43 => 128,
                _ => 32,
            };
            session(len, false)
        })
        .collect::<Vec<_>>();
    let growth = data.seed(&sessions, false, false)?;
    let started = Instant::now();
    let (mut fixture, clock) = setup(&data, Script::new())?;
    fixture.wait("all generated thread summaries", |view| {
        view.sidebar_idle() && view.thread_rows().is_some_and(|rows| rows.len() == threads)
    })?;
    emit(
        &json!({"case": "listing", "threads": threads, "entries": growth.entries, "elapsed_ms_including_start": ms(started.elapsed())}),
    )?;
    let baseline = cache_sample(&mut fixture, "baseline", 0)?;
    let mut rss_in_bounds = true;
    for count in [1, 16, 64] {
        if count > threads {
            break;
        }
        for index in 0..count {
            fixture.open(&Data::id(index))?;
        }
        let _ = cache_sample(&mut fixture, "opened", count)?;
        for index in 0..count {
            fixture.update(|view, _, cx| view.snapshot_evict(&Data::id(index), cx))?;
        }
        fixture.frame()?;
        let after = cache_sample(&mut fixture, "closed", count)?;
        rss_in_bounds &= after <= baseline + CACHE_BYTES as u64;
    }
    let idle_passed = idle(&mut fixture, &clock, idle_seconds)?;
    verify(
        short || (rss_in_bounds && idle_passed),
        "closing all threads exceeded the RSS allowance or the idle app woke",
    )
}

fn cache_sample(fixture: &mut Fixture, phase: &str, requested: usize) -> Result<u64> {
    let (tabs, held) = fixture.read(|view| (view.snapshot_tab_count(), view.loaded_history()));
    let (rss, peak) = process_memory()?;
    let charged = 3 * held.bytes + 1024 * held.entries;
    emit(
        &json!({"case": "cache", "phase": phase, "requested_threads": requested,
        "loaded_tabs": tabs, "rss": rss, "process_peak_rss": peak,
        "held_entries": held.entries, "held_bytes": held.bytes, "estimated_history_charge": charged}),
    )?;
    verify(
        tabs <= 16 && charged <= CACHE_BYTES,
        "the loaded history cache exceeded its budget",
    )?;
    verify(
        phase != "closed" || (tabs == 0 && held.entries == 0),
        "closed threads retain history windows",
    )?;
    Ok(rss)
}

fn idle(fixture: &mut Fixture, clock: &Cell<u64>, seconds: usize) -> Result<bool> {
    let dispatcher = fixture.cx.background_executor.dispatcher().clone();
    let scheduler = dispatcher
        .as_test()
        .ok_or("the idle check needs an injected scheduler")?
        .scheduler();
    let (before, _) = fixture.read(WorkspaceView::snapshot_clock);
    let mut timer_tasks = 0;
    let mut callbacks = 0;
    for _ in 0..(seconds * 2) {
        let previous = scheduler.pending_task_counts();
        clock.set(clock.get() + 500);
        scheduler.clock().advance(Duration::from_millis(500));
        let pending = scheduler.pending_task_counts();
        timer_tasks += (pending.0 + pending.1).saturating_sub(previous.0 + previous.1);
        if scheduler.tick() {
            let after_tick = scheduler.pending_task_counts();
            timer_tasks += (after_tick.0 + after_tick.1).saturating_sub(pending.0 + pending.1);
        }
        fixture.cx.run_until_parked();
        callbacks += fixture.window(|window, cx| window.simulate_next_frame(cx))?;
    }
    let (after, next) = fixture.read(WorkspaceView::snapshot_clock);
    let own_wakes = (after.seconds - before.seconds)
        + (after.deadlines - before.deadlines)
        + (after.folders - before.folders);
    emit(&json!({
        "case": "idle", "seconds": seconds, "window_clock_wakes": own_wakes, "timer_tasks_queued": timer_tasks,
        "callbacks": callbacks, "next_window_deadline": next,
        "seconds_wakes": after.seconds - before.seconds, "deadline_wakes": after.deadlines - before.deadlines,
        "folder_probes": after.folders - before.folders,
    }))?;
    Ok(own_wakes == 0 && timer_tasks == 0 && callbacks == 0)
}

pub(super) fn soak(minutes: usize, short: bool) -> Result<()> {
    let data = Data::new()?;
    let _ = data.seed(&[session(700, false); 8], false, false)?;
    let (mut fixture, clock) = setup(&data, soak_script())?;
    let mut rss_samples = Vec::new();
    let mut max_charge = 0;
    for minute in 1..=minutes {
        let id = Data::id((minute - 1) % 8);
        fixture.open(&id)?;
        advance(&mut fixture, &clock, Duration::from_secs(60));
        do_turn(&mut fixture, &id)?;
        if minute.is_multiple_of(3) && history::has_page(&mut fixture, true) {
            fixture.update(|view, _, cx| view.load_older_near_top(&id, cx))?;
            fixture.wait("the soak history page", |view| {
                view.active_tab().is_some_and(|tab| !tab.history.waiting())
            })?;
        }
        let (rss, peak) = process_memory()?;
        let held = fixture.read(WorkspaceView::loaded_history);
        let charge = 3 * held.bytes + 1024 * held.entries;
        max_charge = max_charge.max(charge);
        rss_samples.push(rss);
        emit(&json!({"case": "soak-minute", "minute": minute, "rss": rss,
            "process_peak_rss": peak, "held_entries": held.entries, "held_bytes": held.bytes,
            "estimated_history_charge": charge}))?;
    }
    let warmup = if short { 4 } else { 15 };
    let allowed_slope = 64. * 1024.;
    let rss_slope = slope(&rss_samples[warmup..]);
    emit(
        &json!({"case": "soak", "minutes": minutes, "warmup_minutes": warmup,
        "rss_bytes_per_minute": rss_slope, "allowed_rss_bytes_per_minute": allowed_slope,
        "maximum_estimated_history_charge": max_charge}),
    )?;
    verify(
        max_charge <= CACHE_BYTES,
        "the soak retained more than the history cache bound",
    )?;
    verify(
        short || rss_slope <= allowed_slope,
        "RSS continued growing after the soak warm-up",
    )
}

fn soak_script() -> Script {
    let id = avcode_events::ToolCallId::new("soak-read");
    let start = ThreadEvent::ToolCall(avcode_events::ToolCall::new(
        id.clone(),
        "Read output",
        avcode_events::ToolKind::Read,
    ));
    let complete = ThreadEvent::ToolCallUpdate(
        avcode_events::ToolCallUpdate::new(id).status(avcode_events::ToolStatus::Completed),
    );
    (0..48)
        .fold(
            Script::new().emit(Duration::ZERO, start),
            |script, index| script.emit(Duration::ZERO, chunk(SEED, index, true)),
        )
        .emit(Duration::ZERO, complete)
}

fn do_turn(fixture: &mut Fixture, id: &ThreadId) -> Result<()> {
    let prior = tail(fixture, id).ok_or("the soak thread had no initial entries")?;
    verify(
        fixture.read(|view| view.snapshot_send_prompt(id.clone(), "Read for one simulated minute")),
        "the soak prompt did not reach the engine",
    )?;
    fixture.wait("a saved soak turn", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.copy
                .borrow()
                .last_seq()
                .is_some_and(|seq| seq.0 >= prior.0 + 52)
        }) && view
            .delegation_summary(id)
            .is_some_and(|summary| summary.activity == ThreadActivity::Idle)
    })
}

fn slope(samples: &[u64]) -> f64 {
    let middle = (samples.len() as f64 - 1.) / 2.;
    let (covariance, variance) =
        samples
            .iter()
            .enumerate()
            .fold((0., 0.), |(cov, var), (index, rss)| {
                let time = index as f64 - middle;
                (cov + time * *rss as f64, var + time * time)
            });
    covariance / variance
}
