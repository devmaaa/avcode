//! Off-screen approval checks for what the person sees in the review now.

use std::{cell::Cell, rc::Rc, time::Duration};

use avcode_events::PermissionId;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use super::{deck, press, review_scroll, waiting};
use crate::snapshots::{Fixture, Result, worst};

type Check = (&'static str, fn() -> Result<()>);

mod visibility;

pub(in crate::snapshots) fn check() -> Result<()> {
    let checks: &[Check] = &[
        ("brief_whole", brief_whole),
        ("brief_drag", brief_drag),
        ("clipped_viewport", visibility::clipped),
        ("end_must_hold", visibility::hold),
        ("launch_context", launch_context),
        (
            "grant_version",
            super::matrix::limits::grant::version_changes,
        ),
        ("opened_disclosure", opened_disclosure),
        ("folded_text_is_shortened", folded_text_is_shortened),
        ("blocked_explanation", blocked_explanation),
        ("settling_semantics", settling_semantics),
        ("idle_caret", idle_caret),
    ];
    let failures: Vec<_> = checks
        .iter()
        .filter_map(|(name, check)| match check() {
            Ok(()) => {
                log::info!("{name} passed");
                None
            }
            Err(error) => Some(format!("{name}: {error}")),
        })
        .collect();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n").into())
    }
}

fn tool_review() -> Result<(Fixture, PermissionId)> {
    let mut fixture = Fixture::with_config(
        review_scroll::configured_lines(9),
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    fixture.start("scroll-review", None)?;
    waiting(&mut fixture)?;
    let id = deck::first(&mut fixture)?;
    fixture.click("permission-expand-target")?;
    fixture.permission_ready()?;
    assert_unread(&mut fixture, &id, "before resizing")?;
    Ok((fixture, id))
}

fn brief_whole() -> Result<()> {
    let (mut fixture, id) = tool_review()?;
    resize(&mut fixture, size(px(1280.), px(800.)))?;
    resize(&mut fixture, size(px(670.), px(440.)))?;
    fixture.permission_ready()?;
    assert_unread(&mut fixture, &id, "after one whole frame")
}

fn brief_drag() -> Result<()> {
    let (mut fixture, id) = tool_review()?;
    let heights: Vec<_> = (0_u8..=8)
        .map(|step| px(440. + 40. * f32::from(step)))
        .collect();
    for &height in heights.iter().chain(heights.iter().rev()) {
        resize(&mut fixture, size(px(670.), height))?;
    }
    fixture.permission_ready()?;
    assert_unread(&mut fixture, &id, "after dragging larger and back")
}

fn resize(fixture: &mut Fixture, dimensions: Size<Pixels>) -> Result<()> {
    fixture.window(|window, cx| {
        window.resize(dimensions);
        window.bounds_changed(cx);
    })?;
    fixture.frame()?;
    Ok(())
}

fn assert_unread(fixture: &mut Fixture, id: &PermissionId, when: &str) -> Result<()> {
    let disabled = fixture.window(|window, _| window.find("permission-allow").disabled())?;
    press(fixture, &["cmd-1"])?;
    if disabled != Some(true) || fixture.read(|view| view.snapshot_permission_sent(id)) {
        return Err(format!("a never-scrolled review could be allowed {when}").into());
    }
    Ok(())
}

fn launch_context() -> Result<()> {
    super::matrix::limits::launch_context(size(px(670.), px(440.)))
}

fn opened_disclosure() -> Result<()> {
    let mut fixture = worst::prepared_scene(
        "break-worst-launch-open",
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    if !fixture.window(|window, _| {
        let choice = window.find("deck-choices").bounds();
        window
            .try_find("delegation-assignment-preview")
            .is_some_and(|toggle| {
                toggle.visible()
                    && toggle.expanded() == Some(true)
                    && toggle.bounds().bottom() <= choice.bottom()
            })
    })? {
        return Err("Show less assignment could not be reached from the top of the review".into());
    }
    fixture.click("delegation-assignment-preview")?;
    let (mut tool, _) = tool_review()?;
    tool.click("permission-expand-target")
}

fn folded_text_is_shortened() -> Result<()> {
    let mut fixture = Fixture::with_config(
        review_scroll::configured(),
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    fixture.start("scroll-review", None)?;
    waiting(&mut fixture)?;
    for attention in [false, true] {
        if attention {
            fixture.click("needs-you")?;
            fixture.wait("the review in Needs you", |view| {
                view.snapshot_attention_reviews_ready()
            })?;
            fixture.permission_ready()?;
        }
        if !fixture.window(|window, _| {
            window
                .try_find("permission-withheld")
                .and_then(|note| note.label().map(str::to_owned))
                .is_some_and(|reason| reason.contains("folded away"))
        })? {
            return Err(format!(
                "the cut tool input was not reported as shortened (Needs you={attention})"
            )
            .into());
        }
    }
    Ok(())
}

fn blocked_explanation() -> Result<()> {
    let mut fixture = Fixture::with_config(
        review_scroll::tool_config(30, Some("ls")),
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    fixture.update(|view, window, cx| {
        view.set_snapshot_pref(crate::preferences::Change::SidebarWidth(280), window, cx);
    })?;
    fixture.start("scroll-review", None)?;
    waiting(&mut fixture)?;
    fixture.click("permission-expand-target")?;
    fixture.permission_ready()?;
    let mut update =
        avcode_events::ToolCallUpdate::new(avcode_events::ToolCallId::new("scroll-review"));
    update.raw_input =
        Some(serde_json::json!({ "command": "printf 'changed\\n'\n".repeat(30) }).to_string());
    crate::snapshots::thread_setup::timeline::apply(
        &mut fixture,
        vec![avcode_events::ThreadEvent::ToolCallUpdate(update)],
    )?;
    fixture.permission_ready()?;
    let blocked = fixture.window(|window, _| {
        let reason = window.find("permission-changed");
        let words = reason.label().unwrap_or_default();
        if !words.starts_with("This request changed.") || !words.contains("Scroll to the end") {
            return Err(format!("the changed notice lost the blocking reason: {words:?}").into());
        }
        Ok::<_, Box<dyn std::error::Error>>(reason.bounds().size.height)
    })??;
    review_scroll::read_to_allow(&mut fixture, "permission-allow")?;
    let (scope, note) = fixture.window(|window, _| {
        (
            window.find("permission-grant-summary").bounds().size.height,
            window.find("deck-permission-note").bounds().size.height,
        )
    })?;
    if scope >= blocked || note != blocked {
        return Err(format!("the narrower grant scope did not retain the long reason's height: {scope:?} {blocked:?} {note:?}").into());
    }
    Ok(())
}

fn settling_semantics() -> Result<()> {
    use avcode_events::PermissionOptionKind::AllowOnce;
    let mut fixture = Fixture::with_config(
        review_scroll::configured_lines(1),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    fixture.start("scroll-review", None)?;
    waiting(&mut fixture)?;
    super::add_request(&mut fixture, "next", "ls")?;
    fixture.click("permission-next")?;
    fixture.frame()?;
    let allow = review_scroll::choice_id(&mut fixture, AllowOnce)
        .ok_or("the new request did not offer Allow")?;
    disabled_while_settling(&mut fixture, &allow, "paging")?;
    fixture.permission_ready()?;
    if fixture.window(|window, _| window.find(allow.clone()).disabled())? == Some(true) {
        return Err("Allow was still disabled after settling a whole request".into());
    }
    resize(&mut fixture, size(px(1000.), px(710.)))?;
    disabled_while_settling(&mut fixture, &allow, "resizing")?;
    fixture.permission_ready()?;
    press(&mut fixture, &["escape"])?;
    fixture.click("deck-tucked")?;
    fixture.frame()?;
    disabled_while_settling(&mut fixture, &allow, "untucking")
}

fn disabled_while_settling(fixture: &mut Fixture, allow: &str, after: &str) -> Result<()> {
    if fixture.window(|window, _| window.find(allow.to_owned()).disabled())? != Some(true) {
        return Err(
            format!("Allow did not report itself disabled while settling after {after}").into(),
        );
    }
    Ok(())
}

fn idle_caret() -> Result<()> {
    let dimensions = size(px(1080.), px(760.));
    for active in [true, false] {
        for focused in [true, false] {
            let mut fixture = Fixture::new("permission", 0., dimensions, ThemeMode::Light)?;
            fixture.wait("the idle thread", |view| {
                view.active_tab()
                    .is_some_and(crate::thread_tab::ThreadTab::ready)
            })?;
            caret_idle_while(fixture, active, focused)?;
        }
    }
    // An input that is not mounted can still have a running caret timer.
    // Preserve the deactivation check before any blur can reach that input.
    let fixture = Fixture::with_config(
        avcode_engine::EngineConfig::default(),
        dimensions,
        ThemeMode::Light,
    )?;
    caret_idle_while(fixture, false, true)
}

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn caret_idle_while(mut fixture: Fixture, active: bool, focused: bool) -> Result<()> {
    fixture.window(|window, _| window.activate_window())?;
    fixture.frame()?;
    let composer = fixture.read(|view| view.snapshot_composer());
    fixture.window(|window, cx| composer.update(cx, |editor, cx| editor.focus(window, cx)))?;
    fixture.frame()?;
    if !focused {
        fixture.window(|window, cx| window.blur(cx))?;
        fixture.frame()?;
    }
    if fixture.window(|window, cx| composer.read(cx).focus_handle(cx).is_focused(window))?
        != focused
    {
        return Err("the off-screen composer did not change focus".into());
    }
    if active && focused {
        fixture.cx.advance_clock(Duration::from_secs(5));
    }
    if !active {
        let other = fixture
            .cx
            .open_window(size(px(100.), px(100.)), |_, cx| cx.new(|_| Blank))?;
        fixture
            .cx
            .update_window(other.into(), |_, window, _| window.activate_window())?;
    }
    fixture.frame()?;
    if fixture.window(|window, _| window.is_window_active())? != active {
        return Err("the off-screen window did not change activation".into());
    }
    let count = Rc::new(Cell::new(0));
    let notices = count.clone();
    let redraws = count.clone();
    let view = fixture.view.clone();
    let _observing = fixture.cx.update(|cx| {
        (
            cx.observe(&composer, move |_, _| notices.set(notices.get() + 1)),
            cx.observe(&view, move |_, _| redraws.set(redraws.get() + 1)),
        )
    });
    for _ in 0..120 {
        fixture.cx.advance_clock(Duration::from_millis(500));
        fixture.cx.run_until_parked();
        if fixture.window(|window, cx| window.simulate_next_frame(cx))? != 0 {
            return Err(format!(
                "the idle window requested a frame (active={active}, focused={focused})"
            )
            .into());
        }
    }
    if count.get() != 0 {
        return Err(format!(
            "the idle composer asked for {} redraws in a minute (active={active}, focused={focused})",
            count.get()
        )
        .into());
    }
    Ok(())
}
