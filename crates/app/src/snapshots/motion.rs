//! Off-screen checks of the press and hover motion, on the prototype's
//! scene with motion on and the clock in hand: a held press reaches the
//! pressed look and a release returns to rest, a fade turns back without a
//! jump, a click acts on its first frame, a key press shows the press,
//! reduced motion arrives at once, and a settled window asks for no frame.

mod pictures;

use std::time::Duration;

use gpui_kit::*;

use super::prototype::Scene;
use super::{Fixture, Result};
use crate::surface::press::{Progress, probe};
use crate::theme::motion;

pub(super) use pictures::captures;

/// `snapshot motion-checks`.
pub(super) fn check() -> Result<()> {
    let mut fixture = scene(Scene::Closed)?;
    fixture.cx.update(|cx| cx.set_reduce_motion(false));
    hover_fades_in_and_back(&mut fixture)?;
    press_sinks_and_returns(&mut fixture)?;
    click_acts_at_once(&mut fixture)?;
    keyboard_shows_the_press(&mut fixture)?;
    settles(&mut fixture)?;
    reduced_motion_arrives_at_once()?;
    every_control_is_on_the_press()?;
    log::info!("motion checks passed");
    Ok(())
}

/// No library button or clickable element in the app's sources is left
/// off the shared press.
fn every_control_is_on_the_press() -> Result<()> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let found = crate::surface::press::coverage::scan(&root)?;
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!("controls off the shared press:\n{}", found.join("\n")).into())
    }
}

fn scene(scene: Scene) -> Result<Fixture> {
    let mut fixture = scene.fixture(size(px(1280.), px(860.)), component::ThemeMode::Light)?;
    scene.play(&mut fixture)?;
    Ok(fixture)
}

/// Where the control with `id` sits.
fn center(fixture: &mut Fixture, id: &'static str) -> Result<Point<Pixels>> {
    fixture.window(|window, _| {
        use gpui_kit::test::TestWindowExt as _;
        window
            .try_find(id)
            .filter(|target| target.visible())
            .map(|target| target.bounds().center())
            .ok_or_else(|| format!("{id} is not on screen").into())
    })?
}

pub(super) fn pointer(fixture: &mut Fixture, input: PlatformInput) -> Result<()> {
    fixture.window(|window, cx| {
        window.dispatch_event(input, cx);
    })
}

pub(super) fn move_to(fixture: &mut Fixture, position: Point<Pixels>) -> Result<()> {
    pointer(
        fixture,
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }),
    )
}

pub(super) fn down(fixture: &mut Fixture, position: Point<Pixels>) -> Result<()> {
    pointer(
        fixture,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
    )
}

pub(super) fn up(fixture: &mut Fixture, position: Point<Pixels>) -> Result<()> {
    pointer(
        fixture,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
    )
}

/// Let `time` pass and draw.
fn after(fixture: &mut Fixture, time: Duration) -> Result<()> {
    fixture.cx.advance_clock(time);
    fixture.frame().map(|_| ())
}

fn read(id: &str) -> Result<Progress> {
    probe::read(id).ok_or_else(|| format!("{id} was not painted").into())
}

fn expect(label: &str, value: f32, low: f32, high: f32) -> Result<()> {
    if (low..=high).contains(&value) {
        Ok(())
    } else {
        Err(format!("{label}: {value} is outside {low}..={high}").into())
    }
}

fn hover_fades_in_and_back(fixture: &mut Fixture) -> Result<()> {
    let at = center(fixture, "new-thread")?;
    move_to(fixture, at)?;
    fixture.frame()?;
    fixture.frame()?;
    expect("hover at its start", read("new-thread")?.hover, 0., 0.2)?;
    after(fixture, motion::CONTROL / 3)?;
    let halfway = read("new-thread")?.hover;
    expect("hover a third of the way", halfway, 0.3, 0.99)?;
    // The pointer leaves halfway: the fade turns back from where it is.
    move_to(fixture, point(px(900.), px(300.)))?;
    fixture.frame()?;
    expect(
        "hover turning back",
        read("new-thread")?.hover,
        0.,
        halfway + 0.01,
    )?;
    after(fixture, motion::CONTROL)?;
    expect("hover gone", read("new-thread")?.hover, 0., 0.)?;
    Ok(())
}

fn press_sinks_and_returns(fixture: &mut Fixture) -> Result<()> {
    let at = center(fixture, "new-thread")?;
    move_to(fixture, at)?;
    after(fixture, motion::CONTROL)?;
    down(fixture, at)?;
    fixture.frame()?;
    fixture.frame()?;
    after(fixture, motion::PRESS / 2)?;
    expect("press halfway", read("new-thread")?.press, 0.3, 0.99)?;
    after(fixture, motion::PRESS)?;
    let held = read("new-thread")?;
    expect("press held", held.press, 1., 1.)?;
    expect("hover while held", held.hover, 1., 1.)?;
    // Released away from the control, so it does not act.
    move_to(fixture, point(px(900.), px(300.)))?;
    up(fixture, point(px(900.), px(300.)))?;
    fixture.frame()?;
    after(fixture, motion::PRESS + motion::CONTROL)?;
    expect("press released", read("new-thread")?.press, 0., 0.)?;
    Ok(())
}

fn click_acts_at_once(fixture: &mut Fixture) -> Result<()> {
    let at = center(fixture, "new-thread")?;
    move_to(fixture, at)?;
    down(fixture, at)?;
    up(fixture, at)?;
    if !fixture.read(|view| view.new_thread_draft().is_some()) {
        return Err("New thread did not act on the click itself".into());
    }
    fixture.window(|window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.press("escape", cx);
    })?;
    after(fixture, motion::CONTROL)?;
    Ok(())
}

fn keyboard_shows_the_press(fixture: &mut Fixture) -> Result<()> {
    move_to(fixture, point(px(900.), px(300.)))?;
    after(fixture, motion::CONTROL)?;
    fixture.update(|view, window, cx| view.snapshot_focus_harness_pill(window, cx))?;
    fixture.frame()?;
    fixture.window(|window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.press("space", cx);
    })?;
    fixture.frame()?;
    after(fixture, motion::PRESS / 2)?;
    expect("key press", read("thread-model")?.press, 0.2, 1.)?;
    // The pulse ends one press after the key; the face then comes back.
    after(fixture, motion::PRESS)?;
    after(fixture, motion::PRESS * 2)?;
    expect("key press over", read("thread-model")?.press, 0., 0.)?;
    fixture.window(|window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.press("escape", cx);
    })?;
    after(fixture, motion::SHELF_IN)
}

/// Once every fade has arrived, the window asks for no further frame.
fn settles(fixture: &mut Fixture) -> Result<()> {
    move_to(fixture, point(px(900.), px(300.)))?;
    after(fixture, motion::FOLD * 2)?;
    after(fixture, motion::FOLD * 2)?;
    let queued = fixture.window(|window, cx| window.simulate_next_frame(cx))?;
    if queued > 0 {
        return Err(format!("{queued} frames were asked for after the motion settled").into());
    }
    Ok(())
}

fn reduced_motion_arrives_at_once() -> Result<()> {
    let mut fixture = scene(Scene::Closed)?;
    let at = center(&mut fixture, "new-thread")?;
    move_to(&mut fixture, at)?;
    fixture.frame()?;
    fixture.frame()?;
    expect("reduced hover", read("new-thread")?.hover, 1., 1.)?;
    down(&mut fixture, at)?;
    fixture.frame()?;
    expect("reduced press", read("new-thread")?.press, 1., 1.)?;
    let queued = fixture.window(|window, cx| window.simulate_next_frame(cx))?;
    if queued > 0 {
        return Err("reduced motion still asked for frames".into());
    }
    Ok(())
}
