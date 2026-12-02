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
    // Always on: an idle app wakes for nothing, in the short run too.
    idle(&mut fixture, &clock, idle_seconds)?;
    verify(
        short || rss_in_bounds,
        "closing all threads exceeded the RSS allowance",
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

/// The scrollbars fade out on the wall clock, not the injected one, two
/// seconds after their last scroll (the component library's default).
const SCROLLBAR_FADE: Duration = Duration::from_millis(2_100);

/// An idle app: the window open in the background (a headless window is
/// never focused), no turn running, nothing waiting. It may not wake at
/// all; any wake-up fails the check and is named by its source.
fn idle(fixture: &mut Fixture, clock: &Cell<u64>, seconds: usize) -> Result<()> {
    if fixture.window(|window, _| window.is_window_active())? {
        return Err("the idle check needs a window in the background".into());
    }
    // Let the last scroll's fade end in real time and draw it, so the
    // count below holds only what the app itself schedules.
    std::thread::sleep(SCROLLBAR_FADE);
    advance(fixture, clock, SCROLLBAR_FADE);
    fixture.frame()?;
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
    let woke = [
        (
            "a label moving by the second",
            after.seconds - before.seconds,
        ),
        (
            "a relative-time label's deadline",
            after.deadlines - before.deadlines,
        ),
        (
            "a look at the working folders",
            after.folders - before.folders,
        ),
        ("a timer task outside the window's clocks", timer_tasks),
        ("a next-frame callback", callbacks),
    ];
    emit(&json!({
        "case": "idle", "seconds": seconds, "window_clock_wakes": woke[..3].iter().map(|(_, n)| n).sum::<usize>(),
        "timer_tasks_queued": timer_tasks, "callbacks": callbacks, "next_window_deadline": next,
        "seconds_wakes": woke[0].1, "deadline_wakes": woke[1].1, "folder_probes": woke[2].1,
    }))?;
    let sources: Vec<String> = woke
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(source, count)| format!("{source} ({count})"))
        .collect();
    verify(
        sources.is_empty() && next.is_none(),
        &format!(
            "the idle app woke: {}; next deadline {next:?}",
            sources.join(", ")
        ),
    )
}

/// A soak: `threads` threads take turns, one simulated minute each, for
/// `minutes`, with an older page read every third minute.
#[derive(Clone, Copy)]
pub(super) struct Soak {
    pub(super) threads: usize,
    pub(super) minutes: usize,
    /// Minutes left out of the slopes: until every thread's history window
    /// is full, its accounted charge still grows by design.
    pub(super) warmup: usize,
}

/// Bytes of memory (the physical footprint) per minute allowed to grow beyond the app's own
/// accounted history charge, and the most the charge's peak may still
/// grow per minute in the judged minutes. A peak still growing means the
/// windows were not full yet, and taking it out would then rest on how
/// closely the charge tracks real memory.
const ALLOWED_RESIDUAL: f64 = 64. * 1024.;
const SETTLED_CHARGE: f64 = 64. * 1024.;

pub(super) fn soak(plan: Soak) -> Result<()> {
    let data = Data::new()?;
    let _ = data.seed(&vec![session(700, false); plan.threads], false, false)?;
    let (mut fixture, clock) = setup(&data, soak_script())?;
    let mut samples = Vec::new();
    for minute in 1..=plan.minutes {
        let id = Data::id((minute - 1) % plan.threads);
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
        let footprint = process_footprint()?;
        let held = fixture.read(WorkspaceView::loaded_history);
        let charge = 3 * held.bytes + 1024 * held.entries;
        samples.push((rss as f64, footprint as f64, charge as f64));
        emit(&json!({"case": "soak-minute", "minute": minute, "rss": rss,
            "process_peak_rss": peak, "footprint": footprint, "held_entries": held.entries,
            "held_bytes": held.bytes, "estimated_history_charge": charge}))?;
    }
    judge(plan, &samples)
}

/// The memory gate: the trend of the process's physical footprint with the
/// accounted charge taken out, over the minutes after the warm-up, and the
/// charge's ceiling. The footprint, not resident size: the system
/// compresses pages nothing touches, and resident size then drops them,
/// which hides exactly the memory a leak holds. What is taken out is the
/// highest charge so far: the allocator keeps memory a trimmed window gave
/// back, so the footprint follows the charge's peak, not its dips.
fn judge(plan: Soak, samples: &[(f64, f64, f64)]) -> Result<()> {
    let peaks: Vec<f64> = samples
        .iter()
        .scan(0_f64, |peak, (_, _, charge)| {
            *peak = peak.max(*charge);
            Some(*peak)
        })
        .collect();
    let judged = samples.get(plan.warmup..).unwrap_or_default();
    let rss: Vec<f64> = judged.iter().map(|(rss, _, _)| *rss).collect();
    let footprint: Vec<f64> = judged.iter().map(|(_, footprint, _)| *footprint).collect();
    let charge: Vec<f64> = judged.iter().map(|(_, _, charge)| *charge).collect();
    let residual: Vec<f64> = footprint
        .iter()
        .zip(&peaks[plan.warmup.min(peaks.len())..])
        .map(|(footprint, peak)| footprint - peak)
        .collect();
    let residual_slope = trend(&residual);
    let charge_slope = slope(&charge);
    let peak_slope = trend(&peaks[plan.warmup.min(peaks.len())..]);
    let max_charge = peaks.last().copied().unwrap_or_default();
    emit(
        &json!({"case": "soak", "threads": plan.threads, "minutes": plan.minutes,
        "warmup_minutes": plan.warmup, "rss_bytes_per_minute": slope(&rss),
        "footprint_bytes_per_minute": slope(&footprint),
        "charge_bytes_per_minute": charge_slope,
        "charge_peak_bytes_per_minute": peak_slope,
        "residual_bytes_per_minute": residual_slope,
        "allowed_residual_bytes_per_minute": ALLOWED_RESIDUAL,
        "allowed_charge_bytes_per_minute": SETTLED_CHARGE,
        "footprint_bytes_per_charge_byte": fitted(&charge, &footprint),
        "maximum_estimated_history_charge": max_charge,
        "allowed_history_charge": CACHE_BYTES}),
    )?;
    verify(
        max_charge <= CACHE_BYTES as f64,
        "the soak retained more than the history cache bound",
    )?;
    verify(
        judged.len() >= 8 && peak_slope <= SETTLED_CHARGE,
        "the soak ended before its history windows were full; its slope would be warm-up",
    )?;
    verify(
        residual_slope <= ALLOWED_RESIDUAL,
        "memory grew beyond the accounted history charge after the warm-up",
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

/// The median of the slopes between every two samples, per sample. A leak
/// grows every minute and moves it; a single step (the allocator taking a
/// new region once) moves it only as much as its share of the pairs.
fn trend(samples: &[f64]) -> f64 {
    let mut slopes: Vec<f64> = samples
        .iter()
        .enumerate()
        .flat_map(|(first, a)| {
            samples[first + 1..]
                .iter()
                .enumerate()
                .map(move |(gap, b)| (b - a) / (gap + 1) as f64)
        })
        .collect();
    if slopes.is_empty() {
        return 0.;
    }
    let middle = slopes.len() / 2;
    let (_, median, _) = slopes.select_nth_unstable_by(middle, f64::total_cmp);
    *median
}

/// Least-squares slope of evenly spaced samples, per sample.
fn slope(samples: &[f64]) -> f64 {
    let times: Vec<f64> = (0..samples.len()).map(|index| index as f64).collect();
    fitted(&times, samples)
}

/// Least-squares slope of `y` against `x`; zero without spread in `x`.
fn fitted(x: &[f64], y: &[f64]) -> f64 {
    let count = x.len().min(y.len()) as f64;
    if count < 2. {
        return 0.;
    }
    let (mean_x, mean_y) = (x.iter().sum::<f64>() / count, y.iter().sum::<f64>() / count);
    let (covariance, variance) = x.iter().zip(y).fold((0., 0.), |(cov, var), (x, y)| {
        (
            cov + (x - mean_x) * (y - mean_y),
            var + (x - mean_x) * (x - mean_x),
        )
    });
    if variance == 0. {
        0.
    } else {
        covariance / variance
    }
}
