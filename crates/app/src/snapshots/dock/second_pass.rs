//! Layout and click regressions at the Decision Deck and Needs you.

use std::time::Duration;

use avcode_events::PermissionOptionKind;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use super::{press, waiting};
use crate::composer::deck::Card;
use crate::snapshots::{Fixture, Result, worst};
use crate::thread::questions::DecisionId;

pub(super) fn long_assignment_settles() -> Result<()> {
    for theme in [ThemeMode::Light, ThemeMode::Dark] {
        let mut fixture =
            worst::prepared_scene("break-worst-launch-open", size(px(670.), px(440.)), theme)?;
        let Some(Card::Decision(DecisionId::Permission(id))) =
            fixture.read(|view| view.snapshot_deck_front().0)
        else {
            return Err("the long assignment did not reach the front".into());
        };
        let bytes = fixture.read(|view| {
            view.active_tab()
                .and_then(|tab| tab.permission_review(&id))
                .map_or(0, |review| review.details.target.len())
        });
        if bytes < 16_000 {
            return Err(format!("expected the near-limit assignment, saw {bytes} bytes").into());
        }
        let before = stable_card(&mut fixture, "permission-decision")?;
        let zones = review_zones(&mut fixture)?;
        if fixture.window(|window, _| window.find("permission-allow").disabled())? != Some(true) {
            return Err("the long assignment enabled Allow before the end of the review".into());
        }
        let body = zones[1].ok_or("the opened assignment had no scrolling body")?;
        if body.size.height < crate::theme::scale::typography::CODE_SMALL.line_height * 4. {
            return Err(format!(
                "the opened assignment at 670 × 440 had only {:?} of body room",
                body.size.height
            )
            .into());
        }
        fixture.window(|window, cx| {
            window.scroll(
                "permission-review-scrollbox",
                ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
                cx,
            );
        })?;
        fixture.permission_ready()?;
        if stable_card(&mut fixture, "permission-decision")? != before
            || review_zones(&mut fixture)? != zones
        {
            return Err("reading to the end moved the card".into());
        }
        press(&mut fixture, &["cmd-1"])?;
        if !fixture.read(|view| view.snapshot_permission_sent(&id)) {
            return Err("the long assignment could not be allowed after reading to the end".into());
        }
    }
    Ok(())
}

fn stable_card(fixture: &mut Fixture, name: &str) -> Result<Bounds<Pixels>> {
    let bounds = |fixture: &mut Fixture| {
        fixture.window(|window, _| {
            (
                window.find(name.to_owned()).bounds(),
                window.find("title-bar-main").bounds().bottom(),
                window.find("composer-editor").bounds().top(),
            )
        })
    };
    let first = bounds(fixture)?;
    for step in 0..8 {
        if step >= 5 {
            fixture.cx.advance_clock(Duration::from_millis(400));
        }
        fixture.frame()?;
        let (card, title, composer) = bounds(fixture)?;
        if card.top() < title || card.bottom() > composer + crate::theme::scale::deck::TUCK {
            return Err(format!(
                "{name} was outside its room on step {step}: {card:?}, {title:?}–{composer:?}"
            )
            .into());
        }
        if (card, title, composer) != first {
            return Err(
                format!("{name} moved without input on step {step}: {first:?} → {card:?}").into(),
            );
        }
    }
    Ok(first.0)
}

fn review_zones(fixture: &mut Fixture) -> Result<Vec<Option<Bounds<Pixels>>>> {
    fixture.window(|window, _| {
        ["deck-header", "permission-review-scrollbox", "deck-choices"]
            .into_iter()
            .map(|id| window.try_find(id).map(|zone| zone.bounds()))
            .collect()
    })
}

pub(super) fn attention_refuses_only_after_choices_settle() -> Result<()> {
    let mut fixture = Fixture::with_config(
        super::review_scroll::configured(),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    let mut requests = Vec::new();
    for _ in 0..2 {
        let thread = fixture.start("permission", None)?;
        waiting(&mut fixture)?;
        fixture.wait("the saved permission summary", |view| {
            view.delegation_summary(&thread)
                .is_some_and(|summary| !summary.pending_permissions.is_empty())
        })?;
        let request = fixture
            .read(|view| {
                Some(
                    view.delegation_summary(&thread)?
                        .pending_permissions
                        .first()?
                        .clone(),
                )
            })
            .ok_or("missing summary")?;
        let option = request
            .options
            .iter()
            .find(|option| option.kind == PermissionOptionKind::RejectOnce)
            .ok_or("missing refusal")?;
        requests.push((
            request.id.clone(),
            format!("answer-{thread}-{}-{}", request.id.0, option.id.0),
        ));
    }
    fixture.click("needs-you")?;
    fixture.wait("Needs you reviews to load", |view| {
        view.snapshot_attention_reviews_ready()
    })?;
    fixture.permission_ready()?;
    let bounds = |fixture: &mut Fixture| {
        fixture.window(|window, _| {
            requests
                .iter()
                .map(|(_, control)| window.try_find(control.clone()).map(|node| node.bounds()))
                .collect::<Vec<_>>()
        })
    };
    let before = bounds(&mut fixture)?;
    fixture.window(|window, cx| {
        window.resize(size(px(820.), px(760.)));
        window.bounds_changed(cx);
    })?;
    fixture.frame()?;
    let after = bounds(&mut fixture)?;
    let moved = before
        .iter()
        .zip(after)
        .position(|(a, b)| b.is_some() && *a != b)
        .ok_or("the resize did not move a visible refusal")?;
    let (id, button) = &requests[moved];
    fixture.click(button.clone())?;
    if fixture.read(|view| view.snapshot_permission_sent(id)) {
        return Err("Needs you refused immediately after a choice moved".into());
    }
    fixture.permission_ready()?;
    fixture.click(button.clone())?;
    if !fixture.read(|view| view.snapshot_permission_sent(id)) {
        return Err("Needs you could not refuse after the moved choice settled".into());
    }
    Ok(())
}

pub(super) fn reading_survives_resize_draft_and_pager() -> Result<()> {
    let mut fixture = Fixture::with_config(
        super::review_scroll::configured(),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    fixture.start("scroll-review", None)?;
    waiting(&mut fixture)?;
    let id = super::deck::first(&mut fixture)?;
    super::add_request(&mut fixture, "next", "ls")?;
    fixture.click("permission-expand-target")?;
    fixture.permission_ready()?;
    fixture.window(|window, cx| {
        window.scroll(
            "permission-review-scrollbox",
            ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
            cx,
        );
    })?;
    fixture.permission_ready()?;
    enabled(&mut fixture, "after the end")?;

    resize(&mut fixture, size(px(1080.), px(620.)))?;
    press(&mut fixture, &["cmd-1"])?;
    if fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err("the review answered before its moved controls settled".into());
    }
    fixture.permission_ready()?;
    enabled(&mut fixture, "after resizing")?;

    fixture.update(|view, window, cx| {
        view.snapshot_composer().update(cx, |editor, cx| {
            editor.set_value(worst::DRAFT.to_owned(), window, cx);
        });
    })?;
    fixture.permission_ready()?;
    enabled(&mut fixture, "after growing the draft")?;
    fixture.click("permission-next")?;
    fixture.permission_ready()?;
    fixture.click("permission-prev")?;
    fixture.permission_ready()?;
    enabled(&mut fixture, "after returning from another request")?;
    press(&mut fixture, &["cmd-1"])?;
    if !fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err("the remembered review did not send".into());
    }
    Ok(())
}

fn enabled(fixture: &mut Fixture, label: &str) -> Result<()> {
    if !fixture.window(|window, _| {
        window
            .try_find("permission-allow")
            .is_some_and(|node| node.disabled() != Some(true))
    })? {
        return Err(format!("the current review was not enabled {label}").into());
    }
    Ok(())
}

fn resize(fixture: &mut Fixture, dimensions: Size<Pixels>) -> Result<()> {
    fixture.window(|window, cx| {
        window.resize(dimensions);
        window.bounds_changed(cx);
    })?;
    fixture.frame()?;
    Ok(())
}

pub(super) fn draft_paints_inside_its_editor() -> Result<()> {
    for theme in [ThemeMode::Light, ThemeMode::Dark] {
        for scene in ["break-empty-deck", "break-max-deck"] {
            let mut fixture = worst::prepared_scene(scene, size(px(670.), px(440.)), theme)?;
            let draft = "🟩🟩🟩\n".repeat(48);
            let editor = fixture.read(|view| view.snapshot_composer());
            fixture.window(|window, cx| {
                editor.update(cx, |editor, cx| editor.set_value(draft.clone(), window, cx));
            })?;
            fixture.permission_ready()?;
            let (viewport, composer) = fixture.window(|window, _| {
                (
                    window.find("composer-draft-viewport").bounds(),
                    window.find("composer-editor").bounds(),
                )
            })?;
            let image = fixture.cx.capture_screenshot(fixture.window.into())?;
            let scale = image.width() as f32 / 670.;
            let pixel = |at: Pixels| (f32::from(at) * scale).round() as u32;
            let x = pixel(composer.left() + px(10.))..pixel(composer.right() - px(10.));
            let y = pixel(composer.top() - px(36.))..pixel(composer.bottom());
            let (top, bottom) = (pixel(viewport.top()), pixel(viewport.bottom()));
            let mut visible = 0;
            let mut escaped = 0;
            for row in y {
                for column in x.clone() {
                    let [r, g, b, _] = image.get_pixel(column, row).0;
                    if g > r.saturating_add(48) && g > b.saturating_add(48) {
                        if row >= top && row < bottom {
                            visible += 1;
                        } else {
                            escaped += 1;
                        }
                    }
                }
            }
            if escaped != 0 || visible == 0 {
                return Err(format!(
                    "{scene} {theme:?}: draft paint inside={visible}, outside={escaped}"
                )
                .into());
            }
            if !fixture
                .cx
                .update(|cx| editor.read(cx).value().as_ref() == draft)
            {
                return Err("capping the editor changed the draft".into());
            }
        }
    }
    Ok(())
}

pub(super) fn the_revealed_well_stays_above_the_dock() -> Result<()> {
    for dimensions in [size(px(670.), px(440.)), size(px(1280.), px(800.))] {
        let mut fixture = worst::prepared_scene("break-worst-well", dimensions, ThemeMode::Light)?;
        let item = fixture
            .read(|view| {
                view.active_tab()?
                    .copy
                    .borrow()
                    .delegations
                    .ordered()
                    .find_map(|(_, card)| card.item)
            })
            .ok_or("there was no requested delegation")?;
        let title = fixture.window(|window, _| window.find("title-bar-main").bounds().bottom())?;
        for _ in 0..5 {
            fixture.frame()?;
            let (well, dock) = fixture.window(|window, _| {
                let well = window
                    .try_find(("recessed-well-head", item))
                    .map(|node| node.bounds());
                let dock = window
                    .try_find("decision-deck")
                    .unwrap_or_else(|| window.find("composer-editor"))
                    .bounds();
                (well, dock)
            })?;
            if !well.is_some_and(|well| well.top() >= title && well.bottom() <= dock.top()) {
                return Err(format!("the revealed well disappeared behind the dock at {dimensions:?}: {well:?}, dock={dock:?}").into());
            }
        }
    }
    Ok(())
}

pub(super) fn find_reveals_the_line_above_the_dock() -> Result<()> {
    let mut fixture = worst::prepared_scene(
        "break-worst-launch-open",
        size(px(1080.), px(440.)),
        ThemeMode::Light,
    )?;
    fixture.window(|_, cx| {
        component::Theme::global_mut(cx).selection = rgb(0xFA0BCC).into();
    })?;
    fixture.window(|window, cx| window.press("cmd-f", cx))?;
    fixture.frame()?;
    fixture.window(|window, cx| window.input("Priya and Jo", cx))?;
    fixture.wait("the parsed Find match", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.conversation.search.count() == "1 of 1")
    })?;
    for _ in 0..5 {
        fixture.frame()?;
    }
    let (thread, dock) = fixture.window(|window, _| {
        (
            window.find("conversation").bounds(),
            window
                .try_find("decision-deck")
                .or_else(|| window.try_find("deck-tucked-bar"))
                .map_or_else(
                    || window.find("composer-editor").bounds(),
                    |node| node.bounds(),
                ),
        )
    })?;
    if thread.bottom() > dock.top() {
        return Err(
            format!("Find's viewport reached behind the dock: {thread:?}, {dock:?}").into(),
        );
    }
    let image = fixture.cx.capture_screenshot(fixture.window.into())?;
    let scale = image.width() as f32 / 1080.;
    let pixel = |at: Pixels| (f32::from(at) * scale).round() as u32;
    let x = pixel(thread.left())..pixel(thread.right());
    let y = pixel(thread.top())..pixel(dock.top());
    if !y.into_iter().any(|row| {
        x.clone().any(|column| {
            let [r, g, b, _] = image.get_pixel(column, row).0;
            r > 230 && g < 35 && b > 170
        })
    }) {
        return Err(
            format!("Find highlighted no text above the dock: {thread:?}, {dock:?}").into(),
        );
    }
    Ok(())
}
