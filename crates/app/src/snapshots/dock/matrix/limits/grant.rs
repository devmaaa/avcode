//! The standing grant's exact rule is review content, on both surfaces.

use std::time::Duration;

use avcode_events::{
    PermissionId, PermissionOptionKind as Choice, ThreadEvent, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::component::{ActiveTheme as _, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use crate::snapshots::dock::{deck, press, review_scroll, waiting};
use crate::snapshots::{Fixture, Result};

pub(super) fn controls(fixture: &mut Fixture, card: &str, button: &str) -> Result<()> {
    let rest = fixture.window(|window, cx| {
        let rest = tooltip_quads(window, cx);
        let control = window.find(button.to_owned());
        let width = window.find(card.to_owned()).bounds().size.width;
        if control.bounds().size.width <= width {
            window.hover(button.to_owned(), cx);
        }
        rest
    })?;
    for _ in 0..3 {
        fixture.cx.advance_clock(Duration::from_millis(500));
        fixture.frame()?;
    }
    fixture.window(|window, cx| {
        let width = window.find(card.to_owned()).bounds().size.width;
        let control = window.find(button.to_owned());
        if control.bounds().size.width > width {
            return Err(format!(
                "the grant control is {:?} wide in a {width:?} card",
                control.bounds().size.width
            )
            .into());
        }
        let description = control
            .description()
            .ok_or("the grant control lacked a description")?;
        let tooltip = tooltip_quads(window, cx)
            .into_iter()
            .filter(|bounds| !rest.contains(bounds))
            .map(|bounds| bounds.size.width.0)
            .reduce(f32::max)
            .ok_or("the grant tooltip did not draw")?;
        if tooltip > f32::from(width) * window.scale_factor() {
            return Err(format!("the grant tooltip is wider than its {width:?} card").into());
        }
        if control.label() != Some("Allow in thread")
            || !matches!(
                description,
                "Covers the rule shown in the review" | "⌘2 · Covers the rule shown in the review"
            )
        {
            return Err("the grant control did not name its action and point to the review".into());
        }
        for id in [
            "permission-grant-summary",
            "permission-changed",
            "permission-withheld",
        ] {
            if window.try_find(id).is_some_and(|line| {
                line.bounds().size.width > width
                    || line
                        .label()
                        .is_some_and(|text| text.contains("Bash printf"))
            }) {
                return Err(
                    format!("the caption {id} escaped its card or repeated the scope").into(),
                );
            }
        }
        if window
            .within(card.to_owned())
            .find_all_by_role(Role::Button)
            .iter()
            .any(|button| button.bounds().size.width > width)
        {
            return Err("a control is wider than its grant card".into());
        }
        Ok(())
    })?
}

pub(super) fn attention(dimensions: Size<Pixels>) -> Result<()> {
    let mut fixture = super::prepared("limit-grant", dimensions, ThemeMode::Light)?;
    let id = deck::first(&mut fixture)?;
    let thread = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("missing grant thread")?;
    let card = format!("attention-card-{thread}-{}", id.0);
    let button = format!("answer-{thread}-{}-always", id.0);
    fixture.click("needs-you")?;
    fixture.wait("the Needs you review", |view| {
        view.snapshot_attention_reviews_ready()
    })?;
    fixture.permission_ready()?;
    controls(&mut fixture, &card, &button)?;
    if !fixture.window(|window, _| {
        window
            .find("permission-grant-scope")
            .label()
            .is_some_and(|text| text.contains(&super::grant_key()))
    })? {
        return Err("Needs you lost the exact grant scope in the review".into());
    }
    disabled(&mut fixture, &button)?;
    super::open_folded(&mut fixture)?;
    disabled(&mut fixture, &button)?;
    super::scroll_to_end(&mut fixture, "permission-review-scrollbox")?;
    fixture.click(button)?;
    super::resolved(&mut fixture, false)
}

pub(in crate::snapshots::dock) fn version_changes() -> Result<()> {
    let version = |fixture: &mut Fixture, id: &PermissionId| {
        fixture
            .read(|view| view.active_tab()?.permission_review(id)?.version())
            .ok_or("missing grant version")
    };
    let grant = super::grant_key();
    let mut fixture = version_fixture(&grant)?;
    let id = deck::first(&mut fixture)?;
    let before = version(&mut fixture, &id)?;
    let mut other = version_fixture(&format!("{grant} changed"))?;
    let other_id = deck::first(&mut other)?;
    if before == version(&mut other, &other_id)? {
        return Err("a different grant kept the same displayed review version".into());
    }

    let allow = super::choice(&mut fixture, Choice::AllowAlways)?;
    review_scroll::read_to_allow(&mut fixture, &allow)?;
    let tool = ToolCallId::new("other-matching-grant");
    let mut call = ToolCall::new(tool.clone(), "Other request", ToolKind::Execute);
    call.raw_input = Some(r#"{"command":"ls"}"#.into());
    crate::snapshots::thread_setup::timeline::apply(
        &mut fixture,
        vec![
            ThreadEvent::ToolCall(call),
            ThreadEvent::PermissionRequest {
                id: PermissionId::new("other-matching-grant"),
                tool_call: tool,
                options: super::choices(true),
                grant: Some(grant),
                subagent: None,
                target: None,
            },
        ],
    )?;
    fixture.permission_ready()?;
    if before == version(&mut fixture, &id)? {
        return Err("a new matching waiting request kept the grant's review version".into());
    }
    if deck::first(&mut fixture)? != id {
        return Err("the matching request displaced the reviewed card".into());
    }
    disabled(&mut fixture, &allow)?;
    press(&mut fixture, &["cmd-2"])?;
    if fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err("the changed scope answered without a new review".into());
    }
    review_scroll::read_to_allow(&mut fixture, &allow)?;
    press(&mut fixture, &["cmd-2"])?;
    if !fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err("the newly read grant did not answer".into());
    }
    Ok(())
}

fn version_fixture(grant: &str) -> Result<Fixture> {
    let mut fixture = Fixture::with_config(
        review_scroll::tool_config(1, Some(grant)),
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    fixture.start("scroll-review", None)?;
    waiting(&mut fixture)?;
    Ok(fixture)
}

fn disabled(fixture: &mut Fixture, button: &str) -> Result<()> {
    if fixture.window(|window, _| window.find(button.to_owned()).disabled())? != Some(true) {
        return Err("Allow in thread enabled before the current scope was read".into());
    }
    Ok(())
}

pub(super) fn alignment(fixture: &mut Fixture, reference: &str) -> Result<()> {
    fixture.window(|window, _| {
        let x = |id: &str| painted(window, id).first().map(|text| text.bounds().left());
        let body_x = x(reference).ok_or("review text was not drawn")?;
        let scope_x = x("permission-grant-scope").ok_or("grant scope was not drawn")?;
        let slot_x = [
            "permission-changed",
            "permission-withheld",
            "permission-grant-summary",
        ]
        .into_iter()
        .find_map(x)
        .ok_or("missing slot caption")?;
        if scope_x != body_x || slot_x != body_x {
            return Err(format!(
                "text starts at {body_x:?}, scope at {scope_x:?}, slot at {slot_x:?}"
            )
            .into());
        }
        Ok(())
    })?
}

fn painted(window: &Window, id: &str) -> Vec<base::test_support::TextSnapshot> {
    let id = ElementId::from(id.to_owned());
    base::test_support::texts(window)
        .into_iter()
        .filter(|text| text.path().contains(&id))
        .collect()
}

fn tooltip_quads(window: &Window, cx: &App) -> Vec<Bounds<ScaledPixels>> {
    let color = solid_background(cx.theme().tokens.popover);
    window
        .painted_quads()
        .into_iter()
        .filter(|quad| quad.background == color)
        .map(|quad| quad.bounds)
        .collect()
}
