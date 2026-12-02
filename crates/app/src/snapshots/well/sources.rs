//! A cohort whose sources disagree unless every surface reads the same
//! one (`well-mixed`): threads made in another order than requested, made
//! later than requested, a cancellation only the parent knows and a blank
//! title, and endings the parent records less precisely than the child (a
//! limit and a refusal are failures to the parent). The sidebar, the
//! Recessed Well and the Agents shelf read one order, one time, one state
//! and one mark per child, the same with the parent loaded or not.

use avcode_events::ThreadId;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, Pixels, px, size};

use super::parity::{Picture, named, title_of, well_rows};
use super::{cohort, mixed};
use crate::snapshots::{Fixture, Result};
use crate::theme::tokens::{Palette, StateKind};

/// The children in the one order: made at 0, 10, 20, 30, 40 and 50 seconds.
pub(super) const ORDER: [(usize, &str); 6] = [
    (3, "Measure the sidebar list"),
    (1, "Verify replay order"),
    (2, "Untitled agent"),
    (0, "Review storage recovery"),
    (4, "Summarise the long log"),
    (5, "Draft the risky migration"),
];

/// What one surface says of one child: its title, time and state word.
#[derive(Debug, PartialEq)]
struct Said {
    title: String,
    time: String,
    word: String,
}

/// What every surface says of each child, in the one order: how its last
/// turn ended, from the child's own summary.
const SAID: [&str; 6] = [
    "Failed",
    "Working",
    "Cancelled",
    "Done",
    "Limit reached",
    "Declined",
];

fn words(said: &[Said]) -> Vec<&str> {
    said.iter().map(|said| said.word.as_str()).collect()
}

/// The titles and times, without the words.
fn lines(said: &[Said]) -> Vec<(&str, &str)> {
    said.iter()
        .map(|said| (said.title.as_str(), said.time.as_str()))
        .collect()
}

pub(super) fn check() -> Result<()> {
    let mut fixture = cohort(&mixed(), size(px(1280.), px(860.)), ThemeMode::Light)?;
    fixture.click("thread-agents")?;
    fixture.frame()?;
    let well = in_the_well(&mut fixture)?;
    let sidebar = in_the_sidebar(&mut fixture)?;
    drawn_marks(
        &mut fixture,
        ("status-", "", "sidebar"),
        &[(0, true), (2, false), (4, false), (5, false)],
    )?;
    let shelf = on_the_shelf(&mut fixture)?;
    let expected: Vec<_> = ORDER.iter().map(|(_, title)| *title).collect();
    for (surface, said) in [("well", &well), ("sidebar", &sidebar), ("shelf", &shelf)] {
        let titles: Vec<_> = lines(said).into_iter().map(|(title, _)| title).collect();
        if titles != expected {
            return Err(format!("the {surface} reads {titles:?}").into());
        }
    }
    if lines(&well) != lines(&sidebar) || lines(&well) != lines(&shelf) {
        return Err(format!("one cohort, three times: {well:?} {sidebar:?} {shelf:?}").into());
    }
    if words(&well) != SAID || words(&sidebar) != SAID || words(&shelf) != SAID {
        return Err(format!("the states read {well:?} {sidebar:?} {shelf:?}").into());
    }
    one_reading_whatever_the_parent_recorded(&mut fixture)?;
    super::marks::check(&mut fixture)?;
    without_the_parent(&mut fixture, &sidebar, &shelf)
}

/// The word each of the three places says of `child`: the well's row,
/// the sidebar's mark and the shelf's mark.
pub(super) fn three_words(
    fixture: &mut Fixture,
    child: usize,
    title: &str,
) -> Result<[Option<String>; 3]> {
    let well = well_rows(fixture)?
        .into_iter()
        .find(|(_, label, _)| label.starts_with(&format!("{title}, ")))
        .and_then(|(_, label, _)| label.split(", ").nth(1).map(str::to_owned));
    let marks = fixture.window(|window, _| {
        let word = |id: String| {
            window
                .try_find(named(id))
                .and_then(|mark| mark.label().map(str::to_owned))
        };
        [
            word(format!("status-well-child-{child}")),
            word(format!("agent-well-child-{child}-mark")),
        ]
    })?;
    let [sidebar, shelf] = marks;
    Ok([well, sidebar, shelf])
}

/// Whether the well's row titled `title` offers Cancel.
pub(super) fn offers_cancel(fixture: &mut Fixture, title: &str) -> Result<bool> {
    let item = well_rows(fixture)?
        .into_iter()
        .find(|(_, label, _)| label.starts_with(&format!("{title}, ")))
        .map(|(item, _, _)| item)
        .ok_or_else(|| format!("no well row for {title}"))?;
    fixture.window(|window, _| window.try_find(("cancel-delegation", item)).is_some())
}

/// Sends `child`'s summary changed by `change`, reads the three places and
/// whether the well's row offers Cancel, and puts the summary back.
pub(super) fn with_summary(
    fixture: &mut Fixture,
    (child, title): (usize, &str),
    change: impl FnOnce(&mut avcode_events::ThreadSummary),
) -> Result<([Option<String>; 3], bool)> {
    let id = ThreadId::new(format!("well-child-{child}"));
    let saved = fixture
        .read(|view| view.delegation_summary(&id).cloned())
        .ok_or("no summary of the child")?;
    let mut changed = saved.clone();
    change(&mut changed);
    let send = |fixture: &mut Fixture, summary| {
        fixture.update(|view, window, cx| {
            view.apply_batch(
                vec![avcode_events::EngineEvent::ThreadSummaryChanged { summary }],
                window,
                cx,
            );
        })?;
        fixture.frame().map(|_| ())
    };
    send(fixture, changed)?;
    let words = three_words(fixture, child, title)?;
    let cancel = offers_cancel(fixture, title)?;
    send(fixture, saved)?;
    Ok((words, cancel))
}

/// Where the parent's record and the child's summary disagree, the well,
/// the sidebar and the shelf all read the summary: a child saved before
/// avcode kept its ending reads "Ended"; a settled child the person
/// continues reads "Working"; a running delegation whose child's turn ended
/// reads that ending. None of those rows offers Cancel: each says its
/// thread's turn is over, or the parent recorded the delegation settled.
fn one_reading_whatever_the_parent_recorded(fixture: &mut Fixture) -> Result<()> {
    // The shelf back at its top, where both children are drawn.
    fixture.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
    for _ in 0..ORDER.len() + 1 {
        fixture.window(|window, cx| window.press("up", cx))?;
        fixture.frame()?;
    }
    let done = (0, "Review storage recovery");
    let cases: [(
        &str,
        (usize, &str),
        &str,
        Box<dyn FnOnce(&mut avcode_events::ThreadSummary)>,
    ); 3] = [
        (
            "saved before the ending was kept",
            done,
            "Ended",
            Box::new(|summary| {
                summary.last_turn_end = None;
                summary.last_attention_seq = Some(avcode_events::Seq(4));
            }),
        ),
        (
            "continued by the person",
            done,
            "Working",
            Box::new(|summary| {
                summary.activity = avcode_events::ThreadActivity::Running;
                summary.last_turn_end = None;
            }),
        ),
        (
            "ended while the parent still records it running",
            (1, "Verify replay order"),
            "Done",
            Box::new(|summary| {
                summary.activity = avcode_events::ThreadActivity::Idle;
                summary.last_turn_end = Some(avcode_events::TurnEnding {
                    reason: avcode_events::StopReason::Completed,
                    origin: None,
                });
            }),
        ),
    ];
    // A running child the parent records running offers Cancel.
    if !offers_cancel(fixture, "Verify replay order")? {
        return Err("a running delegation offers no Cancel".into());
    }
    for (case, child, expected, change) in cases {
        let (words, cancel) = with_summary(fixture, child, change)?;
        if words.iter().any(|word| word.as_deref() != Some(expected)) {
            return Err(format!("a child {case} reads {words:?} (well, sidebar, shelf)").into());
        }
        if cancel {
            return Err(format!("a child {case} offers Cancel beside {expected:?}").into());
        }
    }
    Ok(())
}

/// With the parent's thread not loaded, the sidebar and the shelf (opened
/// from a child) read every child exactly as they did with it loaded.
fn without_the_parent(fixture: &mut Fixture, sidebar: &[Said], shelf: &[Said]) -> Result<()> {
    let parent = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no parent thread")?;
    fixture.update(|view, _, _| view.unload_active_thread())?;
    fixture.frame()?;
    let unloaded = in_the_sidebar(fixture)?;
    fixture.click(named("sidebar-well-child-1".into()))?;
    fixture.frame()?;
    fixture.click("thread-agents")?;
    fixture.frame()?;
    let from_a_child = on_the_shelf(fixture)?;
    if fixture.read(|view| view.snapshot_has_tab(&parent)) {
        return Err("opening a child loaded the parent's thread".into());
    }
    if words(&unloaded) != words(sidebar) || words(&from_a_child) != words(shelf) {
        return Err(format!(
            "without the parent loaded the sidebar reads {:?} and the shelf {:?}",
            words(&unloaded),
            words(&from_a_child)
        )
        .into());
    }
    // A stop reaches the child: its summary alone says so.
    super::marks::stop_child(fixture)?;
    let child = super::marks::STOPPING.0;
    let stopping = fixture.window(|window, _| {
        [
            format!("status-well-child-{child}"),
            format!("agent-well-child-{child}-mark"),
        ]
        .map(|id| {
            window
                .try_find(named(id))
                .and_then(|mark| mark.label().map(str::to_owned))
        })
    })?;
    if stopping
        .iter()
        .any(|word| word.as_deref() != Some("Stopping"))
    {
        return Err(format!("without the parent a stopping child reads {stopping:?}").into());
    }
    Ok(())
}

fn in_the_well(fixture: &mut Fixture) -> Result<Vec<Said>> {
    Ok(well_rows(fixture)?
        .into_iter()
        .map(|(_, label, _)| {
            // "Title, State, 18s. Open thread"
            let mut parts = label.splitn(3, ", ");
            let title = parts.next().unwrap_or_default().to_owned();
            let word = parts.next().unwrap_or_default().to_owned();
            let time = parts.next().unwrap_or_default();
            let time = time.split(". ").next().unwrap_or_default().to_owned();
            Said { title, time, word }
        })
        .collect())
}

fn in_the_sidebar(fixture: &mut Fixture) -> Result<Vec<Said>> {
    let mut rows = fixture.window(|window, _| {
        ORDER
            .iter()
            .filter_map(|(index, _)| {
                let child = ThreadId::new(format!("well-child-{index}"));
                let read = |id: String| {
                    let element = window.try_find(named(id))?;
                    Some((element.bounds(), element.label()?.to_owned()))
                };
                let (bounds, label) = read(format!("sidebar-{child}"))?;
                let (_, time) = read(format!("sidebar-time-{child}"))?;
                let (_, word) = read(format!("status-{child}"))?;
                Some((
                    bounds.origin.y,
                    Said {
                        title: title_of(&label).to_owned(),
                        time,
                        word,
                    },
                ))
            })
            .collect::<Vec<_>>()
    })?;
    rows.sort_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
    Ok(rows.into_iter().map(|(_, said)| said).collect())
}

/// The shelf rows drawn now, by their place in [`ORDER`]; an error when
/// the drawn rows stand in another order.
fn shelf_rows(fixture: &mut Fixture) -> Result<Vec<(usize, Said)>> {
    let mut rows = fixture.window(|window, _| {
        ORDER
            .iter()
            .enumerate()
            .filter_map(|(place, (index, _))| {
                let id = format!("agent-well-child-{index}");
                let row = window.try_find(named(id.clone()))?;
                let word = window
                    .try_find(named(format!("{id}-mark")))?
                    .label()?
                    .to_owned();
                // "Title, Codex · 18s, State"
                let label = row.label()?.to_owned();
                let mut parts = label.splitn(3, ", ");
                let title = parts.next()?.to_owned();
                let time = parts.next()?.rsplit(" · ").next()?.to_owned();
                Some((row.bounds().origin.y, place, Said { title, time, word }))
            })
            .collect::<Vec<_>>()
    })?;
    rows.sort_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
    if !rows.windows(2).all(|pair| pair[0].1 < pair[1].1) {
        let titles: Vec<_> = rows.iter().map(|(_, _, said)| said.title.clone()).collect();
        return Err(format!("the shelf reads {titles:?}").into());
    }
    Ok(rows
        .into_iter()
        .map(|(_, place, said)| (place, said))
        .collect())
}

/// Every child on the shelf, read at its top and again scrolled to its end
/// (it shows about five rows), in [`ORDER`].
fn on_the_shelf(fixture: &mut Fixture) -> Result<Vec<Said>> {
    let mut seen: Vec<Option<Said>> = ORDER.iter().map(|_| None).collect();
    for (place, said) in shelf_rows(fixture)? {
        seen[place] = Some(said);
    }
    drawn_marks(
        fixture,
        ("agent-", "-mark", "shelf"),
        &[(0, true), (2, false)],
    )?;
    fixture.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
    for _ in 0..ORDER.len() + 1 {
        fixture.window(|window, cx| window.press("down", cx))?;
        fixture.frame()?;
    }
    for (place, said) in shelf_rows(fixture)? {
        seen[place] = Some(said);
    }
    drawn_marks(
        fixture,
        ("agent-", "-mark", "shelf"),
        &[(4, false), (5, false)],
    )?;
    seen.into_iter()
        .enumerate()
        .map(|(place, said)| {
            said.ok_or_else(|| format!("the shelf never drew child {place}").into())
        })
        .collect()
}

/// Whether `bounds` holds a pixel of `ink`, within a little.
pub(super) fn holds(picture: &Picture, bounds: Bounds<Pixels>, ink: [i32; 3]) -> bool {
    let s = picture.scale;
    let (left, top) = (
        f32::from(bounds.origin.x) * s,
        f32::from(bounds.origin.y) * s,
    );
    let (width, height) = (
        f32::from(bounds.size.width) * s,
        f32::from(bounds.size.height) * s,
    );
    (0..height as u32).any(|y| {
        (0..width as u32).any(|x| {
            picture
                .at(left + x as f32, top + y as f32)
                .is_some_and(|pixel| {
                    pixel
                        .iter()
                        .zip(ink)
                        .map(|(a, b)| (a - b).abs())
                        .sum::<i32>()
                        < 60
                })
        })
    })
}

/// The done child's mark draws its check in the success ink; a cancelled,
/// limited or declined child's draws none. `children` are the drawn ones to
/// look at, each with whether it is done.
fn drawn_marks(
    fixture: &mut Fixture,
    (prefix, suffix, surface): (&str, &str, &str),
    children: &[(usize, bool)],
) -> Result<()> {
    let success = fixture.window(|_, cx| {
        let ink = Palette::of(cx).state.tone(StateKind::Success).mark;
        [ink.r, ink.g, ink.b].map(|channel| (channel * 255.).round() as i32)
    })?;
    let picture = Picture::of(fixture)?;
    for &(child, done) in children {
        let id = format!("{prefix}well-child-{child}{suffix}");
        let Some(mark) = fixture.window(|window, _| {
            window
                .try_find(named(id.clone()))
                .map(|element| element.bounds())
        })?
        else {
            return Err(format!("the {surface} draws no mark for {id}").into());
        };
        if holds(&picture, mark, success) != done {
            return Err(format!(
                "the {surface}'s mark for {id} {} the done check",
                if done { "lacks" } else { "draws" }
            )
            .into());
        }
    }
    Ok(())
}
