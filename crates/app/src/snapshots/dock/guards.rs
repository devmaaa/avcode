//! Observe each covered-card guard at the boundary where it acts.

use avcode_events::PermissionOptionKind;
use gpui_kit::component::ThemeMode;
use gpui_kit::{InputEvent as _, KeyDownEvent, Keystroke, px, size};

use super::{add_request, deck::first, press, waiting};
use crate::composer::deck::Card;
use crate::composer::dock::shelf::Shelf;
use crate::snapshots::{Fixture, Result};
use crate::thread::questions::DecisionId;

#[derive(Clone, Copy, Debug)]
enum Cover {
    Tuck,
    Shelf,
    Promote,
}

pub(super) fn stale_choice_after_cover() -> Result<()> {
    for cover in [Cover::Tuck, Cover::Shelf, Cover::Promote] {
        let mut fixture = Fixture::new(
            "permission",
            0.,
            size(px(1080.), px(760.)),
            ThemeMode::Light,
        )?;
        waiting(&mut fixture)?;
        let id = first(&mut fixture)?;
        let next = Card::Decision(DecisionId::Permission(add_request(
            &mut fixture,
            "next",
            "pwd",
        )?));
        fixture.permission_ready()?;
        let captured = fixture
            .read(|view| view.snapshot_permission_command(PermissionOptionKind::AllowOnce))
            .ok_or("no settled choice to capture")?;
        fixture.update(|view, window, cx| {
            match cover {
                Cover::Tuck => view.tuck_deck(window, cx),
                Cover::Shelf => view.toggle_shelf(Shelf::Mode, window, cx),
                Cover::Promote => view.promote_card(&next, window, cx),
            }
            view.answer_permission(captured.0, captured.1, window, cx);
        })?;
        if fixture.read(|view| view.snapshot_permission_sent(&id)) {
            return Err(format!("the send guard accepted the old choice after {cover:?}").into());
        }
    }
    Ok(())
}

pub(super) fn covered_shortcuts_stop_at_dispatch() -> Result<()> {
    for cover in [Cover::Tuck, Cover::Shelf] {
        let mut fixture = Fixture::new(
            "permission",
            0.,
            size(px(1080.), px(760.)),
            ThemeMode::Light,
        )?;
        waiting(&mut fixture)?;
        match cover {
            Cover::Tuck => press(&mut fixture, &["escape"])?,
            _ => {
                fixture.click("thread-permission-mode")?;
                fixture.frame()?;
            }
        }
        press(&mut fixture, &["cmd-1", "cmd-2", "cmd-3"])?;
        if fixture.read(|view| view.snapshot_permission_key_dispatches()) != 0 {
            return Err(
                format!("answer shortcuts reached permission dispatch after {cover:?}").into(),
            );
        }
    }
    Ok(())
}

pub(super) fn a_moved_card_guards_the_previous_paint() -> Result<()> {
    let mut fixture = Fixture::new(
        "permission",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    waiting(&mut fixture)?;
    let id = first(&mut fixture)?;
    let captured = fixture
        .read(|view| view.snapshot_permission_command(PermissionOptionKind::RejectOnce))
        .ok_or("no settled refusal to capture")?;
    let view = fixture.view.clone();
    fixture.window(|window, cx| -> Result<()> {
        let measured = view.update(cx, |view, cx| {
            if !view.snapshot_measure_front_movement(cx) {
                return false;
            }
            view.answer_permission(captured.0, captured.1, window, cx);
            true
        });
        if !measured {
            return Err("the front card had no measured bounds".into());
        }
        let keystroke = Keystroke::parse("cmd-3")?;
        window.dispatch_event(
            KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            }
            .to_platform_input(),
            cx,
        );
        Ok(())
    })??;
    if fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err("the send guard accepted a refusal after the choices moved".into());
    }
    if fixture.read(|view| view.snapshot_permission_key_dispatches()) != 0 {
        return Err("a shortcut reached permission dispatch after the choices moved".into());
    }
    Ok(())
}

pub(super) fn the_pager_uses_only_drawn_decisions() -> Result<()> {
    use avcode_events::{QuestionId, QuestionRequest, ThreadEvent};
    let mut fixture = Fixture::new(
        "permission",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    waiting(&mut fixture)?;
    let first = first(&mut fixture)?;
    crate::snapshots::thread_setup::timeline::apply(
        &mut fixture,
        vec![ThreadEvent::QuestionRequested {
            id: QuestionId("between".into()),
            question: QuestionRequest::default(),
        }],
    )?;
    let second = add_request(&mut fixture, "after-question", "pwd")?;
    fixture.update(|view, _, cx| view.snapshot_lag_decision_history(cx))?;
    fixture.frame()?;
    for (pager, id) in [("permission-next", second), ("permission-prev", first)] {
        fixture.click(pager)?;
        fixture.frame()?;
        let front = fixture.read(|view| view.snapshot_deck_front().0);
        if front != Some(Card::Decision(DecisionId::Permission(id))) {
            return Err(format!("{pager} stepped onto a question the deck did not draw").into());
        }
    }
    Ok(())
}

pub(super) fn streaming_text_keeps_the_decision_projection() -> Result<()> {
    let mut fixture = Fixture::new(
        "permission",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    waiting(&mut fixture)?;
    add_request(&mut fixture, "extra", "pwd")?;
    fixture.frame()?;
    let records = fixture.read(crate::view::WorkspaceView::snapshot_decision_records_inspected);
    crate::snapshots::thread_setup::timeline::apply(
        &mut fixture,
        vec![
            avcode_events::ThreadEvent::MessageChunk {
                text: "Reviewing the report.".into(),
            },
            avcode_events::ThreadEvent::MessageChunk {
                text: " Checking the fields.".into(),
            },
        ],
    )?;
    fixture.frame()?;
    if records.is_none_or(|n| n < 2)
        || fixture.read(crate::view::WorkspaceView::snapshot_decision_records_inspected) != records
    {
        return Err("a batch containing only text inspected the waiting decisions again".into());
    }
    Ok(())
}

pub(super) fn a_paged_away_refusal_cannot_answer_the_new_front() -> Result<()> {
    let mut fixture = Fixture::new(
        "permission",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    waiting(&mut fixture)?;
    let old = first(&mut fixture)?;
    let next = add_request(&mut fixture, "new-front", "ls")?;
    let (command, presented) = fixture
        .read(|view| view.snapshot_permission_command(PermissionOptionKind::RejectOnce))
        .ok_or("no refusal command")?;
    fixture.click("permission-next")?;
    fixture.permission_ready()?;
    if fixture.read(|view| view.snapshot_deck_front().0)
        != Some(Card::Decision(DecisionId::Permission(next)))
    {
        return Err("the pager did not draw the new request".into());
    }
    fixture.update(|view, window, cx| view.answer_permission(command, presented, window, cx))?;
    if fixture.read(|view| view.snapshot_permission_sent(&old)) {
        return Err("the send guard refused the request that was paged away".into());
    }
    Ok(())
}

pub(super) fn a_new_front_shortcut_stops_before_dispatch() -> Result<()> {
    let mut fixture = Fixture::new(
        "permission",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    waiting(&mut fixture)?;
    let next = add_request(&mut fixture, "new-front", "ls")?;
    fixture.click("permission-next")?;
    fixture.frame()?;
    let count = fixture.read(crate::view::WorkspaceView::snapshot_permission_key_dispatches);
    press(&mut fixture, &["cmd-3"])?;
    if fixture.read(crate::view::WorkspaceView::snapshot_permission_key_dispatches) != count {
        return Err("the new front shortcut reached dispatch during settling".into());
    }
    fixture.permission_ready()?;
    press(&mut fixture, &["cmd-3"])?;
    if !fixture.read(|view| view.snapshot_permission_sent(&next)) {
        return Err("the shortcut could not refuse the new front after settling".into());
    }
    Ok(())
}
