//! What the well, the sidebar and the clocks spend, each counted where the
//! work is done:
//! - a folded well places and builds no row;
//! - a frame reads as many delegation records with a long history behind
//!   the visible well as without it;
//! - a running row's time moves only while it is drawn, by the window's
//!   one-second clock, and a folded well asks for no second;
//! - an untouched window in the background wakes for nothing in ten
//!   minutes; focused, a sidebar time wakes it exactly when its words
//!   change, and coming back reads the time anew and looks at the folders;
//! - a summary that leaves the tree as it was patches one sidebar row.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use avcode_events::{EngineEvent, Harness, Seq, ThreadEvent, ThreadId, TurnId};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use super::{Agent, CLOCK, Kind, agent, cohort, demo, end, first_item, requested, settled};
use crate::conversation::delegation::well_work as work;
use crate::snapshots::thread_setup::timeline;
use crate::snapshots::{Fixture, Result};
use crate::thread_index;

pub(super) fn check() -> Result<()> {
    folded_places_nothing()?;
    a_frame_reads_no_history()?;
    running_rows_count_seconds()?;
    an_idle_window_wakes_for_nothing()?;
    a_summary_change_patches_the_sidebar()?;
    lookups_ignore_unrelated_threads()?;
    Ok(())
}

/// The well counts of one more frame of the window.
fn one_frame(fixture: &mut Fixture) -> Result<work::Counts> {
    fixture.frame()?;
    let _ = work::take();
    fixture.update(|_, _, cx| cx.notify())?;
    fixture.frame()?;
    Ok(work::take())
}

fn folded_places_nothing() -> Result<()> {
    let mut fixture = cohort(&demo(), size(px(1280.), px(860.)), ThemeMode::Light)?;
    let open = one_frame(&mut fixture)?;
    if open.wells == 0 || open.measured != 4 * open.wells {
        return Err(format!("an open well of four placed {open:?}").into());
    }
    let key = first_item(&mut fixture)?;
    fixture.click(("recessed-well-head", key))?;
    let folded = one_frame(&mut fixture)?;
    if folded.wells == 0 || folded.measured != 0 || folded.rows != 0 {
        return Err(format!("a folded well still placed or built rows: {folded:?}").into());
    }
    Ok(())
}

/// Delegation records the open thread's copy handed out so far.
fn records_read(fixture: &mut Fixture) -> usize {
    fixture.read(|view| {
        view.active_tab()
            .map_or(0, |tab| tab.copy.borrow().delegations.records_read())
    })
}

/// `turns` more turns after the first cohort, each with a settled cohort
/// of four, the last of them at the thread's end.
fn with_history(turns: usize) -> Result<Fixture> {
    let mut fixture = cohort(&demo(), size(px(1080.), px(760.)), ThemeMode::Light)?;
    for turn in 0..turns {
        let id = fixture
            .read(|view| {
                view.active_tab()
                    .map(|tab| TurnId(tab.copy.borrow().last_seq().map_or(Seq::FIRST, Seq::next)))
            })
            .ok_or("no parent thread")?;
        let mut events = vec![ThreadEvent::UserMessage {
            text: format!("Turn {turn}."),
        }];
        for (index, agent) in demo().iter().enumerate() {
            let index = 10 * (turn + 1) + index;
            events.extend(requested(index, agent, id));
            events.extend(settled(index, &done(agent)));
        }
        events.push(end());
        timeline::apply_at(&mut fixture, events, CLOCK)?;
    }
    fixture.frame()?;
    Ok(fixture)
}

fn done(agent: &Agent) -> Agent {
    super::agent(agent.title, agent.harness, Kind::Done, agent.elapsed)
}

/// Records read by one frame with the thread's end in view.
fn reads_per_frame(fixture: &mut Fixture) -> Result<usize> {
    fixture.frame()?;
    let before = records_read(fixture);
    fixture.update(|_, _, cx| cx.notify())?;
    fixture.frame()?;
    Ok(records_read(fixture) - before)
}

fn a_frame_reads_no_history() -> Result<()> {
    // The same turns are in view in both: only the history behind differs.
    let short = reads_per_frame(&mut with_history(3)?)?;
    let long = reads_per_frame(&mut with_history(30)?)?;
    if short == 0 || long != short {
        return Err(format!(
            "a frame read {short} delegation records after three turns and {long} after thirty"
        )
        .into());
    }
    Ok(())
}

/// The running row's label in the well.
fn working_label(fixture: &mut Fixture) -> Result<Option<String>> {
    fixture.window(|window, _| {
        (0..400_usize).find_map(|item| {
            let label = window
                .try_find(("open-delegation", item))?
                .label()?
                .to_owned();
            label.contains(", Working, ").then_some(label)
        })
    })
}

/// A wall clock the check moves, and the window's executor moved with it.
fn stepped(fixture: &mut Fixture) -> Result<Rc<Cell<u64>>> {
    let now = Rc::new(Cell::new(CLOCK));
    let clock = Rc::clone(&now);
    fixture.update(move |view, _, cx| view.set_snapshot_clock(move || clock.get(), cx))?;
    fixture.frame()?;
    Ok(now)
}

/// Moves the clock by `by` and lets the platform ask for a frame: the
/// window draws only if something made it dirty (a forced draw would count
/// a frame every time).
fn step(fixture: &mut Fixture, now: &Cell<u64>, by: Duration) -> Result<()> {
    now.set(now.get() + u64::try_from(by.as_millis()).unwrap_or(0));
    fixture.cx.advance_clock(by);
    fixture.cx.run_until_parked();
    fixture
        .window(|window, cx| window.simulate_next_frame(cx))
        .map(|_| ())
}

fn wakes(fixture: &mut Fixture) -> crate::view::Wakes {
    fixture.read(|view| view.snapshot_clock().0)
}

/// One running child and one finished: no request waits for the person.
fn running() -> Vec<Agent> {
    vec![
        agent(
            "Verify replay order",
            Harness::Antigravity,
            Kind::Working,
            132,
        ),
        agent("Review storage recovery", Harness::Codex, Kind::Done, 48),
    ]
}

fn running_rows_count_seconds() -> Result<()> {
    let mut fixture = cohort(&running(), size(px(1280.), px(860.)), ThemeMode::Light)?;
    // Without the sidebar, the well's running row is the only time in
    // seconds on screen.
    fixture.update(|view, window, cx| {
        view.set_snapshot_pref(crate::preferences::Change::ToggleSidebar, window, cx);
    })?;
    let now = stepped(&mut fixture)?;
    let before = working_label(&mut fixture)?;
    step(&mut fixture, &now, Duration::from_secs(1))?;
    let after = working_label(&mut fixture)?;
    let open = (before.as_deref(), after.as_deref());
    if !open.0.is_some_and(|label| label.contains(", 2m 12s."))
        || !open.1.is_some_and(|label| label.contains(", 2m 13s."))
    {
        return Err(format!("the running row read {:?}, then {:?}", open.0, open.1).into());
    }
    let key = first_item(&mut fixture)?;
    fixture.click(("recessed-well-head", key))?;
    fixture.window(|window, cx| window.blur(cx))?;
    fixture.frame()?;
    // The seconds the open row asked for before the fold pass; then
    // nothing is due.
    step(&mut fixture, &now, Duration::from_secs(1))?;
    step(&mut fixture, &now, Duration::from_secs(1))?;
    let folded = wakes(&mut fixture);
    for _ in 0..5 {
        step(&mut fixture, &now, Duration::from_secs(1))?;
    }
    let later = wakes(&mut fixture);
    if later.seconds != folded.seconds {
        return Err(
            format!("a folded well kept the clock going: {folded:?}, then {later:?}").into(),
        );
    }
    Ok(())
}

/// A cohort with nothing running: every row's time stands still.
fn finished() -> Vec<Agent> {
    vec![
        agent("Review storage recovery", Harness::Codex, Kind::Done, 48),
        agent(
            "Measure the sidebar list",
            Harness::ClaudeCode,
            Kind::Failed,
            21,
        ),
    ]
}

fn an_idle_window_wakes_for_nothing() -> Result<()> {
    let mut fixture = cohort(&finished(), size(px(1080.), px(760.)), ThemeMode::Dark)?;
    let now = stepped(&mut fixture)?;
    // No text field holds the caret: the keyboard moves to the sidebar.
    fixture.window(|window, cx| window.press("f6", cx))?;
    fixture.frame()?;
    // A window left in the background wakes for nothing at all: no label,
    // no look at the working folders.
    let before = wakes(&mut fixture);
    for _ in 0..600 {
        step(&mut fixture, &now, Duration::from_secs(1))?;
    }
    let after = wakes(&mut fixture);
    if idle(after) != idle(before) {
        return Err(format!("ten idle minutes woke the window: {before:?}, then {after:?}").into());
    }
    // Coming back looks at the folders once and reads the time anew.
    fixture.focus_window()?;
    let back = wakes(&mut fixture);
    if back.folders != after.folders + 1 {
        return Err(
            format!("focus did not look at the folders once: {after:?}, then {back:?}").into(),
        );
    }
    let focused = wakes(&mut fixture);
    for _ in 0..60 {
        step(&mut fixture, &now, Duration::from_secs(1))?;
    }
    let minute = wakes(&mut fixture);
    if (minute.seconds, minute.folders) != (focused.seconds, focused.folders) {
        return Err(
            format!("a focused idle minute woke the window: {focused:?}, then {minute:?}").into(),
        );
    }
    // A thread made just now reads "now", and "1m" a minute later: the
    // focused window wakes once for it, at that minute.
    let mut fresh = avcode_events::ThreadSummary::new(
        avcode_events::ThreadInfo {
            id: ThreadId::new("fresh"),
            parent: None,
            driver: avcode_events::DriverSpec::Codex,
        },
        "Fresh".into(),
        now.get(),
    );
    fresh.updated_at_ms = now.get();
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged { summary: fresh }],
            window,
            cx,
        );
    })?;
    fixture.frame()?;
    let before = wakes(&mut fixture);
    for _ in 0..59 {
        step(&mut fixture, &now, Duration::from_secs(1))?;
    }
    let early = wakes(&mut fixture);
    step(&mut fixture, &now, Duration::from_secs(1))?;
    let at_minute = wakes(&mut fixture);
    if early.deadlines != before.deadlines || at_minute.deadlines != before.deadlines + 1 {
        return Err(format!(
            "a sidebar time woke {} times before its minute and {} at it",
            early.deadlines - before.deadlines,
            at_minute.deadlines - early.deadlines
        )
        .into());
    }
    if !shows(&mut fixture, "1m")? {
        return Err("a focused sidebar time did not turn to 1m".into());
    }
    // In the background the "1m" waits: its change to "2m" names no
    // deadline, and five minutes pass with no wake.
    fixture.blur_window()?;
    let away = wakes(&mut fixture);
    if fixture.read(|view| view.snapshot_clock().1).is_some() {
        return Err("a window in the background kept a label deadline".into());
    }
    for _ in 0..300 {
        step(&mut fixture, &now, Duration::from_secs(1))?;
    }
    let later = wakes(&mut fixture);
    if idle(later) != idle(away) {
        return Err(format!("a label woke the background window: {away:?}, then {later:?}").into());
    }
    // On return the label reads the current time at once.
    fixture.focus_window()?;
    fixture.frame()?;
    if !shows(&mut fixture, "6m")? {
        return Err("coming back did not bring the sidebar time up to date".into());
    }
    Ok(())
}

/// The wake-ups an idle window may not have: every one of them.
fn idle(wakes: crate::view::Wakes) -> (usize, usize, usize, usize) {
    (
        wakes.seconds,
        wakes.deadlines,
        wakes.folders,
        wakes.folder_redraws,
    )
}

/// Whether a drawn text reads exactly `text`.
fn shows(fixture: &mut Fixture, text: &str) -> Result<bool> {
    fixture.window(|window, _| {
        gpui_kit::base::test_support::texts(window)
            .iter()
            .any(|drawn| drawn.visible() && drawn.text() == text)
    })
}

fn a_summary_change_patches_the_sidebar() -> Result<()> {
    let mut fixture = cohort(&demo(), size(px(1280.), px(860.)), ThemeMode::Light)?;
    let parent = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no parent thread")?;
    let mut summary = summary_of(&mut fixture, &parent)?;
    // A streamed reply: the newest thread stays the newest.
    summary.activity_order += 1;
    summary.updated_at_ms += 1;
    let _ = thread_index::work::take();
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged { summary }],
            window,
            cx,
        );
    })?;
    let streamed = thread_index::work::take();
    // A child becoming ready changes its row and its folder's totals.
    let mut child = summary_of(&mut fixture, &ThreadId::new("well-child-1"))?;
    child.activity = avcode_events::ThreadActivity::Idle;
    child.unread = true;
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged { summary: child }],
            window,
            cx,
        );
    })?;
    let ready = thread_index::work::take();
    let patched = thread_index::work::Counts {
        rebuilds: 0,
        patches: 1,
    };
    if streamed != patched || ready != patched {
        return Err(format!("summary changes rebuilt the sidebar: {streamed:?}, {ready:?}").into());
    }
    Ok(())
}

fn summary_of(fixture: &mut Fixture, id: &ThreadId) -> Result<avcode_events::ThreadSummary> {
    fixture
        .read(|view| view.delegation_summary(id).cloned())
        .ok_or_else(|| format!("no summary of {id}").into())
}

/// With a thousand unrelated threads, each in a family of its own, a frame
/// with the Agents trigger reads a few entries of the parent index, and a
/// child's change walks only its own line of parents.
fn lookups_ignore_unrelated_threads() -> Result<()> {
    let mut fixture = cohort(&demo(), size(px(1080.), px(760.)), ThemeMode::Light)?;
    // Their ids sort before every other: a walk in id order meets them
    // all before it finds this thread.
    let unrelated = (0..1_000u64)
        .flat_map(|index| {
            let parent = ThreadId::new(format!("!other-{index}"));
            let mut child = avcode_events::ThreadSummary::new(
                avcode_events::ThreadInfo {
                    id: ThreadId::new(format!("!other-child-{index}")),
                    parent: Some(parent.clone()),
                    driver: avcode_events::DriverSpec::Codex,
                },
                "Other".into(),
                CLOCK - 86_400_000,
            );
            child.delegated_harness = Some(Harness::Codex);
            let root = avcode_events::ThreadSummary::new(
                avcode_events::ThreadInfo {
                    id: parent,
                    parent: None,
                    driver: avcode_events::DriverSpec::Codex,
                },
                "Other".into(),
                CLOCK - 86_400_000,
            );
            [root, child]
        })
        .map(|summary| EngineEvent::ThreadSummaryChanged { summary })
        .collect();
    fixture.update(|view, window, cx| view.apply_batch(unrelated, window, cx))?;
    fixture.frame()?;
    let (reads, walks, _) = fixture.read(|view| view.snapshot_index_work());
    fixture.update(|_, _, cx| cx.notify())?;
    fixture.frame()?;
    let (after, walked_after, steps) = fixture.read(|view| view.snapshot_index_work());
    let mut child = summary_of(&mut fixture, &ThreadId::new("well-child-0"))?;
    child.activity = avcode_events::ThreadActivity::Running;
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged { summary: child }],
            window,
            cx,
        );
    })?;
    let (_, _, walked) = fixture.read(|view| view.snapshot_index_work());
    // Two thousand threads are kept: a frame that walks them all reads
    // them all.
    let summaries = walked_after - walks;
    if after - reads > 16 || summaries > 200 || walked - steps > 4 {
        return Err(format!(
            "with a thousand unrelated families a frame read {} index entries and {summaries} summaries, and a change walked {} parents",
            after - reads,
            walked - steps
        )
        .into());
    }
    Ok(())
}
