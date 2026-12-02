//! What `well-mixed` draws for each state, beyond its words:
//! - every ended state's mark has its own shape, in the sidebar and on the
//!   Agents shelf (compared as drawn ink, not as names);
//! - the well's meter draws Failed, Declined, Cancelled and Limit reached
//!   as four different pills, and its header says those groups in words and
//!   every count to assistive technology;
//! - once the parent records a stop, the well's row reads "Stopping" with
//!   no Cancel, while the sidebar and the shelf, which read only the child's
//!   summary, still read "Working".

use avcode_events::{DelegationId, DelegationState, ThreadEvent};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, Pixels};

use super::parity::{Picture, named};
use super::sources::{offers_cancel, three_words};
use super::{CLOCK, first_item};
use crate::snapshots::thread_setup::timeline;
use crate::snapshots::{Fixture, Result};

/// The ended children of `well-mixed`: (child index, its state).
const ENDED: [(usize, &str); 5] = [
    (3, "Failed"),
    (2, "Cancelled"),
    (0, "Done"),
    (4, "Limit reached"),
    (5, "Declined"),
];

pub(super) fn check(fixture: &mut Fixture) -> Result<()> {
    shapes(fixture, "status-", "", "sidebar", &ENDED)?;
    // The shelf shows about five rows: its top holds the first three.
    shapes(fixture, "agent-", "-mark", "shelf", &ENDED[..3])?;
    meter(fixture)?;
    stopping(fixture)
}

/// The cells of `bounds` that hold ink: pixels that differ from the ground
/// at the box's corner.
fn ink(picture: &Picture, bounds: Bounds<Pixels>) -> Vec<bool> {
    let s = picture.scale;
    let (left, top) = (
        f32::from(bounds.origin.x) * s,
        f32::from(bounds.origin.y) * s,
    );
    let (width, height) = (
        (f32::from(bounds.size.width) * s) as u32,
        (f32::from(bounds.size.height) * s) as u32,
    );
    let ground = picture.at(left, top).unwrap_or_default();
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| {
            picture
                .at(left + x as f32, top + y as f32)
                .is_some_and(|pixel| {
                    pixel
                        .iter()
                        .zip(ground)
                        .map(|(a, b)| (a - b).abs())
                        .sum::<i32>()
                        > 90
                })
        })
        .collect()
}

/// Every pair of `children`'s marks differs in shape: at least a tenth of
/// the inked cells of either is not inked in the other.
fn shapes(
    fixture: &mut Fixture,
    prefix: &str,
    suffix: &str,
    surface: &str,
    children: &[(usize, &str)],
) -> Result<()> {
    let picture = Picture::of(fixture)?;
    let mut masks = Vec::new();
    for &(child, state) in children {
        let id = format!("{prefix}well-child-{child}{suffix}");
        let bounds = fixture
            .window(|window, _| window.try_find(named(id.clone())).map(|mark| mark.bounds()))?
            .ok_or_else(|| format!("the {surface} draws no mark for {state}"))?;
        masks.push((state, ink(&picture, bounds)));
    }
    for (index, (a, left)) in masks.iter().enumerate() {
        for (b, right) in &masks[index + 1..] {
            let differ = left.iter().zip(right).filter(|(l, r)| l != r).count();
            let inked = left.iter().filter(|&&cell| cell).count().max(1);
            if differ * 10 < inked {
                return Err(format!("the {surface} draws {a} and {b} with one shape").into());
            }
        }
    }
    Ok(())
}

/// The pills of the failed, cancelled, limited and declined rows differ in
/// what they draw (fill and edge), and the header says what is not going
/// well, in words.
fn meter(fixture: &mut Fixture) -> Result<()> {
    let key = first_item(fixture)?;
    // The pills follow the rows: Failed, Working, Cancelled, Done, Limit
    // reached, Declined.
    let picture = Picture::of(fixture)?;
    let mut drawn = Vec::new();
    for (pill, state) in [
        (0, "Failed"),
        (2, "Cancelled"),
        (4, "Limit reached"),
        (5, "Declined"),
    ] {
        let bounds = fixture
            .window(|window, _| {
                window
                    .try_find(named(format!("well-pill-{key}-{pill}")))
                    .map(|pill| pill.bounds())
            })?
            .ok_or_else(|| format!("the meter draws no pill for {state}"))?;
        let s = picture.scale;
        let middle = f32::from(bounds.origin.y + bounds.size.height / 2.) * s;
        let (left, centre) = (
            f32::from(bounds.origin.x) * s + 1.,
            f32::from(bounds.origin.x + bounds.size.width / 2.) * s,
        );
        drawn.push((
            state,
            (picture.at(left, middle), picture.at(centre, middle)),
        ));
    }
    for (index, (a, left)) in drawn.iter().enumerate() {
        for (b, right) in &drawn[index + 1..] {
            if left == right {
                return Err(format!("the meter draws {a} and {b} as one pill").into());
            }
        }
    }
    let words = "· 1 failed · 1 declined · 1 hit a limit · …";
    let (drawn, spoken) = fixture.window(|window, _| {
        // The words as painted and visible, not as a label says them.
        let drawn = gpui_kit::base::test_support::texts(window)
            .iter()
            .any(|text| text.text() == words && text.visible());
        (
            drawn,
            window
                .try_find(("recessed-well-head", key))
                .and_then(|head| head.label().map(str::to_owned)),
        )
    })?;
    if !drawn
        || !spoken.as_deref().is_some_and(|spoken| {
            spoken.ends_with("1 done, 1 working, 1 failed, 1 declined, 1 hit a limit, 1 cancelled")
        })
    {
        return Err(format!("the well's header draws {words:?}: {drawn}; says {spoken:?}").into());
    }
    Ok(())
}

/// The parent records that "Verify replay order" is being stopped while
/// its child still runs.
fn stopping(fixture: &mut Fixture) -> Result<()> {
    let title = "Verify replay order";
    timeline::apply_at(
        fixture,
        vec![ThreadEvent::DelegationChanged {
            delegation: DelegationId("well-1".into()),
            state: DelegationState::Stopping,
        }],
        CLOCK,
    )?;
    fixture.frame()?;
    let words = three_words(fixture, 1, title)?;
    let expected = [Some("Stopping"), Some("Working"), Some("Working")];
    if words.iter().map(Option::as_deref).ne(expected) || offers_cancel(fixture, title)? {
        return Err(format!(
            "a stopping child reads {words:?} (well, sidebar, shelf) and offers Cancel: {}",
            offers_cancel(fixture, title)?
        )
        .into());
    }
    Ok(())
}
