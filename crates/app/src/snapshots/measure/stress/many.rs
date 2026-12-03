use std::time::{Duration, Instant};

use avcode_engine::stress_data::chunk;
use avcode_events::{ThreadActivity, ThreadEvent};
use serde_json::json;

use super::*;
use crate::memory_trend::{self, Sample};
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
/// A focused text field's caret blinks for five seconds after the last
/// activity, then holds still (`theme::caret_policy`).
const CARET_SETTLES: Duration = Duration::from_millis(5_100);

/// An idle app: no turn running, nothing waiting. It may not wake at all;
/// any wake-up fails the check and is named by its source. Two windows
/// are idle: a focused one whose sidebar was hidden while one of its ages
/// had a deadline armed (a hidden label may not wake it), and one in the
/// background (a headless window is never focused until told).
fn idle(fixture: &mut Fixture, clock: &Cell<u64>, seconds: usize) -> Result<()> {
    if fixture.window(|window, _| window.is_window_active())? {
        return Err("the idle check needs a window in the background".into());
    }
    fixture.focus_window()?;
    fixture.frame()?;
    if fixture.read(|view| view.snapshot_clock().1).is_none() {
        return Err("no sidebar age armed a deadline to hide".into());
    }
    let sidebar = |fixture: &mut Fixture| {
        fixture.update(|view, window, cx| {
            view.set_snapshot_pref(crate::preferences::Change::ToggleSidebar, window, cx);
        })?;
        fixture.frame().map(drop)
    };
    sidebar(fixture)?;
    // The frame that hid the sidebar drew no label: nothing may stay armed.
    if let Some(stale) = fixture.read(|view| view.snapshot_clock().1) {
        return Err(format!("a hidden sidebar age kept a deadline armed for {stale}").into());
    }
    count_idle(fixture, clock, seconds, "idle-sidebar-hidden")?;
    sidebar(fixture)?;
    fixture.blur_window()?;
    fixture.frame()?;
    count_idle(fixture, clock, seconds, "idle")
}

fn count_idle(fixture: &mut Fixture, clock: &Cell<u64>, seconds: usize, case: &str) -> Result<()> {
    // Let the last scroll's fade end in real time and the caret settle,
    // and draw that, so the count below holds only what the app itself
    // schedules while nothing happens.
    std::thread::sleep(SCROLLBAR_FADE);
    advance(fixture, clock, CARET_SETTLES);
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
        "case": case, "seconds": seconds, "window_clock_wakes": woke[..3].iter().map(|(_, n)| n).sum::<usize>(),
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
            "the {case} app woke: {}; next deadline {next:?}",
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

pub(super) fn soak(plan: Soak) -> Result<()> {
    let data = Data::new()?;
    let _ = data.seed(&vec![session(700, false); plan.threads], false, false)?;
    let (mut fixture, clock) = setup(&data, soak_script())?;
    let mut samples = Vec::new();
    let mut others = Vec::new();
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
        let heap = heap_in_use()?;
        samples.push(Sample {
            memory: heap as f64,
            charge: charge as f64,
        });
        others.push((rss as f64, footprint as f64));
        emit(&json!({"case": "soak-minute", "minute": minute, "rss": rss,
            "process_peak_rss": peak, "footprint": footprint, "heap_in_use": heap,
            "held_entries": held.entries,
            "held_bytes": held.bytes, "estimated_history_charge": charge}))?;
    }
    judge(plan, &samples, &others)
}

/// The memory gate, `memory_trend::judge`: the allocator's live bytes less
/// the accounted charge, once the charge has reached a verified plateau,
/// judged on the median of six stretches, and the charge's ceiling. The
/// footprint and resident size are printed beside it; they keep the
/// allocator's slack and the system compresses idle pages, so a leak can
/// stay out of sight in them for hours.
fn judge(plan: Soak, samples: &[Sample], others: &[(f64, f64)]) -> Result<()> {
    let (verdict, failure) = memory_trend::judge(samples, plan.warmup, CACHE_BYTES as f64);
    let judged = others.get(verdict.plateau..).unwrap_or_default();
    let rss: Vec<f64> = judged.iter().map(|(rss, _)| *rss).collect();
    let footprint: Vec<f64> = judged.iter().map(|(_, footprint)| *footprint).collect();
    emit(
        &json!({"case": "soak", "threads": plan.threads, "minutes": plan.minutes,
        "warmup_minutes": plan.warmup, "plateau_minute": verdict.plateau + 1,
        "judged_minutes": verdict.judged,
        "rss_bytes_per_minute": memory_trend::slope(&rss),
        "footprint_bytes_per_minute": memory_trend::slope(&footprint),
        "stretch_bytes_per_minute": verdict.piece_slopes,
        "growth_bytes_per_minute": verdict.growth,
        "allowed_growth_bytes_per_minute": memory_trend::ALLOWED_GROWTH,
        "maximum_estimated_history_charge": verdict.highest_charge,
        "allowed_history_charge": CACHE_BYTES}),
    )?;
    failure.map_or(Ok(()), |failure| Err(failure.words().into()))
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
