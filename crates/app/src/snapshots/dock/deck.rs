//! The Decision Deck off-screen: the composer stays under the front card
//! with its draft; only the front card answers, and only after it settled
//! where it is drawn; a tucked deck, a card behind and a shelf in front
//! answer nothing; a request whose input does not fit the card whole waits
//! for the full review.

use avcode_events::{
    PermissionId, PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionTarget,
    ThreadEvent, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ScrollDelta, point, px, size};

use super::{DRAFT, add_request, draft, expect, press, still_waiting, waiting, write_draft};
use crate::composer::deck::Card;
use crate::snapshots::{Fixture, Result};
use crate::thread::questions::DecisionId;

fn fixture(script: &str) -> Result<Fixture> {
    Fixture::new(script, 0., size(px(1080.), px(760.)), ThemeMode::Light)
}

fn sent(fixture: &mut Fixture, id: &PermissionId) -> bool {
    fixture.read(|view| view.snapshot_permission_sent(id))
}

/// The request the prepared turn waits on.
pub(super) fn first(fixture: &mut Fixture) -> Result<PermissionId> {
    fixture
        .read(|view| {
            view.active_tab()?
                .copy
                .borrow()
                .pending_decisions()
                .into_iter()
                .find_map(|id| match id {
                    DecisionId::Permission(id) => Some(id),
                    DecisionId::Question(_) => None,
                })
        })
        .ok_or_else(|| "no waiting request".into())
}

fn front(fixture: &mut Fixture) -> Option<Card> {
    fixture.read(|view| view.snapshot_deck_front().0)
}

/// A request in front, the composer under it with the keyboard on the
/// card; Return answers nothing; Esc tucks and the draft survives the bar,
/// the deck coming back and a thread switch.
pub(super) fn front_and_composer() -> Result<()> {
    let mut fixture = fixture("permission")?;
    waiting(&mut fixture)?;
    expect(
        &mut fixture,
        &["decision-deck", "permission-decision", "composer-editor"],
        &["deck-tucked"],
        "a request in front of the composer",
    )?;
    if !fixture.window(|window, _| {
        window
            .try_find("permission-decision")
            .is_some_and(|card| card.focused() == Some(true))
    })? {
        return Err("the front card did not take the keyboard".into());
    }
    press(&mut fixture, &["enter"])?;
    still_waiting(&mut fixture, "Return on the front card")?;
    write_draft(&mut fixture)?;
    expect(
        &mut fixture,
        &["deck-tucked", "composer-editor"],
        &["permission-decision"],
        "Esc tucking the deck",
    )?;
    fixture.click("deck-tucked")?;
    fixture.frame()?;
    expect(
        &mut fixture,
        &["permission-decision", "composer-editor"],
        &["deck-tucked"],
        "the tucked bar opening the deck",
    )?;
    let thread = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("the permission thread")?;
    fixture.start("markdown-tour", None)?;
    fixture.open(&thread)?;
    fixture.permission_ready()?;
    let kept = draft(&mut fixture);
    if kept != DRAFT {
        return Err(format!("the draft changed across the deck: {kept:?}").into());
    }
    log::info!("The deck keeps the composer and its draft");
    Ok(())
}

/// While tucked, no key answers; the bar only opens the deck, and the card
/// that comes back settles before ⌘1 can answer it.
pub(super) fn tucked_answers_nothing() -> Result<()> {
    let mut fixture = fixture("permission")?;
    waiting(&mut fixture)?;
    let id = first(&mut fixture)?;
    press(&mut fixture, &["escape"])?;
    fixture.permission_ready()?;
    press(&mut fixture, &["cmd-1", "cmd-2", "cmd-3"])?;
    if sent(&mut fixture, &id) {
        return Err("a key answered a request while the deck was tucked".into());
    }
    fixture.click("deck-tucked")?;
    fixture.frame()?;
    if sent(&mut fixture, &id) {
        return Err("the tucked bar answered the request".into());
    }
    press(&mut fixture, &["cmd-1"])?;
    if sent(&mut fixture, &id) {
        return Err("⌘1 answered a card that had just come back to the front".into());
    }
    fixture.permission_ready()?;
    press(&mut fixture, &["cmd-1"])?;
    if !sent(&mut fixture, &id) {
        return Err("⌘1 did not answer the settled front card".into());
    }
    log::info!("A tucked deck answers nothing");
    Ok(())
}

/// A card behind shows its peek strip; the strip only brings it to the
/// front, which then settles; keys never reach the card that went behind.
pub(super) fn behind_answers_nothing() -> Result<()> {
    let mut fixture = fixture("permission")?;
    waiting(&mut fixture)?;
    let first = first(&mut fixture)?;
    let second = add_request(&mut fixture, "behind", "cargo test --workspace")?;
    fixture.permission_ready()?;
    let peek = format!("deck-peek-permission-{}", second.0);
    expect(
        &mut fixture,
        &[peek.as_str(), "permission-decision"],
        &[],
        "the second request peeking behind the first",
    )?;
    fixture.click(peek)?;
    fixture.frame()?;
    if sent(&mut fixture, &first) || sent(&mut fixture, &second) {
        return Err("a peek strip answered a request".into());
    }
    if front(&mut fixture) != Some(Card::Decision(DecisionId::Permission(second.clone()))) {
        return Err("the peek strip did not bring its card to the front".into());
    }
    press(&mut fixture, &["cmd-1"])?;
    if sent(&mut fixture, &second) {
        return Err("a shortcut answered a card that had just come to the front".into());
    }
    fixture.permission_ready()?;
    press(&mut fixture, &["cmd-1"])?;
    if !sent(&mut fixture, &second) || sent(&mut fixture, &first) {
        return Err("⌘1 did not answer the front card alone".into());
    }
    log::info!("Cards behind answer nothing");
    Ok(())
}

pub(super) fn a_hidden_peek_has_no_control() -> Result<()> {
    let mut fixture = fixture("permission")?;
    waiting(&mut fixture)?;
    let second = add_request(&mut fixture, "second", "ls")?;
    let third = add_request(&mut fixture, "third", "pwd")?;
    fixture.permission_ready()?;
    let (second, third) = (
        format!("deck-peek-permission-{}", second.0),
        format!("deck-peek-permission-{}", third.0),
    );
    let (shown, hidden) = fixture.window(|window, _| {
        (
            window.try_find(second).is_some(),
            window.try_find(third).is_none(),
        )
    })?;
    if shown && hidden {
        Ok(())
    } else {
        Err("the unexposed peek strip still registered a button".into())
    }
}

/// A shelf opened over a request stands in front of it: no key answers the
/// request behind; closing the shelf brings it back, settling again.
pub(super) fn shelf_in_front() -> Result<()> {
    let mut fixture = fixture("permission")?;
    waiting(&mut fixture)?;
    let id = first(&mut fixture)?;
    fixture.click("thread-permission-mode")?;
    fixture.frame()?;
    let peek = format!("deck-peek-permission-{}", id.0);
    expect(
        &mut fixture,
        &["mode-shelf", peek.as_str(), "composer-editor"],
        &["permission-decision"],
        "the mode shelf in front of the request",
    )?;
    fixture.permission_ready()?;
    press(&mut fixture, &["cmd-1", "cmd-2", "cmd-3"])?;
    if sent(&mut fixture, &id) {
        return Err("a key answered a request behind an open shelf".into());
    }
    press(&mut fixture, &["escape"])?;
    expect(
        &mut fixture,
        &["permission-decision"],
        &["mode-shelf"],
        "Esc closing the shelf",
    )?;
    press(&mut fixture, &["cmd-1"])?;
    if sent(&mut fixture, &id) {
        return Err("⌘1 answered a request the moment its shelf closed".into());
    }
    fixture.permission_ready()?;
    press(&mut fixture, &["cmd-1"])?;
    if !sent(&mut fixture, &id) {
        return Err("⌘1 did not answer the request once it settled in front".into());
    }
    log::info!("A shelf in front answers nothing");
    Ok(())
}

pub(super) fn covered_cards_are_idle() -> Result<()> {
    let mut fixture = fixture("permission")?;
    waiting(&mut fixture)?;
    press(&mut fixture, &["escape"])?;
    assert_idle(&mut fixture, "tucked")?;
    fixture.click("thread-permission-mode")?;
    fixture.frame()?;
    assert_idle(&mut fixture, "behind a shelf")
}

fn assert_idle(fixture: &mut Fixture, state: &str) -> Result<()> {
    let wakes = fixture.read(crate::view::WorkspaceView::snapshot_permission_wakes);
    for _ in 0..3 {
        fixture
            .cx
            .advance_clock(crate::view::permissions::SETTLING_TIME);
        fixture.frame()?;
        if fixture.read(crate::view::WorkspaceView::snapshot_decision_is_presented) {
            return Err(format!("a request {state} was marked presented").into());
        }
        if fixture.read(crate::view::WorkspaceView::snapshot_permission_wake_pending)
            || fixture.read(crate::view::WorkspaceView::snapshot_permission_wakes) != wakes
        {
            return Err(format!("a request {state} armed a settling wake").into());
        }
    }
    Ok(())
}

/// A settled card whose choices move under the pointer (the composer grows
/// under the deck) settles again before a key or a click answers it.
pub(super) fn moved_card_settles_again() -> Result<()> {
    let mut fixture = fixture("permission")?;
    waiting(&mut fixture)?;
    let id = first(&mut fixture)?;
    let since = fixture.read(crate::view::WorkspaceView::snapshot_decision_presented_at);
    let composer = fixture.read(|view| view.snapshot_composer());
    fixture.window(|window, cx| {
        composer.update(cx, |input, cx| {
            input.set_value("one\ntwo\nthree\nfour\nfive\nsix", window, cx);
        });
    })?;
    fixture.frame()?;
    fixture.frame()?;
    if fixture.read(crate::view::WorkspaceView::snapshot_decision_presented_at) <= since {
        return Err("moving a card did not restart the time it was presented".into());
    }
    press(&mut fixture, &["cmd-1"])?;
    if sent(&mut fixture, &id) {
        return Err("⌘1 answered a card whose choices had just moved".into());
    }
    fixture.permission_ready()?;
    press(&mut fixture, &["cmd-1"])?;
    if !sent(&mut fixture, &id) {
        return Err("⌘1 did not answer the card once it settled again".into());
    }
    log::info!("A moved card settles again");
    Ok(())
}

/// A question in front of the composer: tucked, no key answers it.
pub(super) fn question_in_front() -> Result<()> {
    let mut fixture = Fixture::new(
        "question-options",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Dark,
    )?;
    fixture.prompt("Choose the settings for the replay project.")?;
    fixture.wait("the question", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_decision_count() > 0)
    })?;
    fixture.permission_ready()?;
    expect(
        &mut fixture,
        &["question-decision", "composer-editor"],
        &[],
        "a question in front of the composer",
    )?;
    press(&mut fixture, &["escape"])?;
    expect(
        &mut fixture,
        &["deck-tucked"],
        &["question-decision"],
        "a tucked question",
    )?;
    press(&mut fixture, &["cmd-1", "cmd-enter"])?;
    if fixture.read(|view| {
        view.active_tab()
            .is_none_or(|tab| tab.copy.borrow().pending_decision_count() == 0)
    }) {
        return Err("a key answered a tucked question".into());
    }
    log::info!("A question in the deck passed");
    Ok(())
}

/// The checker's request: a typed target and six input fields, each short,
/// together far taller than the card. Opening the review leaves Allow
/// blocked until the end of the input has been shown.
pub(super) fn fits_whole_or_waits() -> Result<()> {
    let mut fixture = fixture("permission")?;
    waiting(&mut fixture)?;
    // Each field spans five lines of its own source, under any fold.
    let field = ["one", "two", "three"];
    let input = serde_json::json!({
        "command": "make release",
        "a": field, "b": field, "c": field, "d": field, "e": field, "f": field,
    });
    let input = serde_json::to_string_pretty(&input).map_err(|error| error.to_string())?;
    let id = tall_request(&mut fixture, &input)?;
    fixture.click("permission-next")?;
    fixture.permission_ready()?;
    if front(&mut fixture) != Some(Card::Decision(DecisionId::Permission(id.clone()))) {
        return Err("the tall request did not come to the front".into());
    }
    fixture.click("permission-tall-allow")?;
    press(&mut fixture, &["cmd-1", "cmd-2"])?;
    if sent(&mut fixture, &id) {
        return Err("Allow answered a request whose input did not fit the card whole".into());
    }
    expect(
        &mut fixture,
        &["permission-withheld", "permission-expand-target"],
        &[],
        "the reason and the way to the full review",
    )?;
    fixture.click("permission-expand-target")?;
    fixture.permission_ready()?;
    fixture.click("permission-tall-allow")?;
    fixture.frame()?;
    if sent(&mut fixture, &id) {
        return Err("Allow answered the open review before its input was scrolled".into());
    }
    fixture.window(|window, cx| {
        window.scroll(
            "permission-review-scrollbox",
            ScrollDelta::Pixels(point(px(0.), px(-10_000.))),
            cx,
        );
    })?;
    fixture.permission_ready()?;
    fixture.click("permission-tall-allow")?;
    if !sent(&mut fixture, &id) {
        return Err("Allow did not answer after the end of the open review was shown".into());
    }
    log::info!("A request that does not fit waits for the full review");
    Ok(())
}

/// Queue a request whose raw input is `input`.
fn tall_request(fixture: &mut Fixture, input: &str) -> Result<PermissionId> {
    let tool = ToolCallId::new("tall");
    let id = PermissionId::new("tall");
    let mut call = ToolCall::new(tool.clone(), "Run the release", ToolKind::Execute);
    call.raw_input = Some(input.into());
    crate::snapshots::thread_setup::timeline::apply(
        fixture,
        vec![
            ThreadEvent::ToolCall(call),
            ThreadEvent::PermissionRequest {
                target: Some(PermissionTarget::Review {
                    description: avcode_events::PermissionDescription::Prepared,
                    scope: None,
                    target: Some(Box::new(PermissionTarget::CommandLine {
                        command: "make release".into(),
                    })),
                }),
                id: id.clone(),
                tool_call: tool,
                options: [
                    ("tall-allow", PermissionOptionKind::AllowOnce),
                    ("tall-reject", PermissionOptionKind::RejectOnce),
                ]
                .map(|(option, kind)| PermissionOption {
                    id: PermissionOptionId::new(option),
                    label: option.into(),
                    kind,
                })
                .to_vec(),
                grant: None,
                subagent: None,
            },
        ],
    )?;
    fixture.wait("the tall request", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 2)
    })?;
    Ok(id)
}
