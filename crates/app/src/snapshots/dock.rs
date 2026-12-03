//! Off-screen checks and scenes for the dock: the Decision Deck over the
//! composer (its front card, the cards behind with their peek strips, the
//! tucked bar, a question in front), the shelves opening as the deck's
//! front card, the thread's padding by the dock's state, and the bar and
//! the card's choices on narrow windows.

use avcode_events::{
    PermissionId, PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionTarget,
    ThreadEvent, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::test::TestWindowExt as _;

use super::{Fixture, Result};
use crate::composer::dock::shelf::Shelf;

mod deck;
mod extremes;
mod guards;
mod layout;
pub(super) mod matrix;
mod models;
mod navigator;
mod return_keys;
pub(super) mod review_scroll;
mod second_pass;
mod shelves;
pub(super) mod third_pass;

const DRAFT: &str = "Also check the replay notes before the next turn.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scene {
    /// Two requests in the deck, the second peeking behind the first, a
    /// draft in the composer under them.
    Deck,
    /// The same deck tucked into its bar.
    DeckTucked,
    /// The permission mode shelf opened in front of the waiting requests.
    DeckShelf,
    /// An open thread's harness shelf.
    HarnessShelf,
    /// The New Thread screen's Demos tab: the demo models, then the scripts.
    NewThreadDemos,
}

pub(super) fn play(scene: Scene, fixture: &mut Fixture) -> Result<()> {
    match scene {
        Scene::Deck | Scene::DeckTucked | Scene::DeckShelf => {
            waiting(fixture)?;
            add_request(fixture, "second", "cargo test --workspace")?;
            write_draft(fixture)?;
            match scene {
                Scene::Deck => fixture.click("deck-tucked")?,
                Scene::DeckShelf => {
                    fixture.click("deck-tucked")?;
                    fixture.frame()?;
                    fixture.click("thread-permission-mode")?;
                }
                _ => {}
            }
            fixture.permission_ready()
        }
        Scene::HarnessShelf => {
            fixture.prompt("Summarize the notes.")?;
            fixture.wait("the turn to end", super::scenes::ended)?;
            fixture.click("thread-model")?;
            fixture.frame()?;
            Ok(())
        }
        Scene::NewThreadDemos => {
            press(fixture, &["cmd-n"])?;
            fixture.click("new-thread-harness")?;
            fixture.frame()?;
            fixture.click("harness-tab-Demos")?;
            fixture.frame()?;
            fixture.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
            press(fixture, &["down", "down", "down", "down"])?;
            Ok(())
        }
    }
}

pub(super) fn check() -> Result<()> {
    let checks: &[fn() -> Result<()>] = &[
        third_pass::check,
        second_pass::find_reveals_the_line_above_the_dock,
        second_pass::long_assignment_settles,
        second_pass::attention_refuses_while_moved_choices_settle,
        second_pass::reading_survives_resize_draft_and_pager,
        second_pass::draft_paints_inside_its_editor,
        second_pass::the_revealed_well_stays_above_the_dock,
        return_keys::check,
        deck::front_and_composer,
        deck::tucked_answers_nothing,
        deck::behind_answers_nothing,
        deck::a_hidden_peek_has_no_control,
        deck::shelf_in_front,
        deck::covered_cards_are_idle,
        guards::stale_choice_after_cover,
        guards::a_paged_away_refusal_cannot_answer_the_new_front,
        guards::a_new_front_shortcut_stops_before_dispatch,
        guards::covered_shortcuts_stop_at_dispatch,
        guards::a_moved_card_guards_the_previous_paint,
        guards::the_pager_uses_only_drawn_decisions,
        guards::streaming_text_keeps_the_decision_projection,
        deck::moved_card_settles_again,
        deck::question_in_front,
        deck::fits_whole_or_waits,
        review_scroll::attention_scroll,
        review_scroll::outside_thread_area,
        review_scroll::the_send_guard_rechecks_the_area,
        review_scroll::the_minimum_window_keeps_short_requests_whole,
        layout::padding_by_state,
        layout::composer_and_choices_match_the_handoff,
        layout::tucked_count_is_only_in_the_bar,
        layout::the_grant_choice_points_to_its_scope,
        extremes::reachable_at_the_minimum_height,
        extremes::scrollbars_and_control_focus,
        extremes::the_pager_shows_keyboard_focus,
        extremes::failed_turn_marks_the_failure,
        layout::narrow_card,
        shelves::check,
        shelves::closing_a_thread_discards_its_shelf,
        shelves::narrow,
        models::check,
        navigator::check,
    ];
    let failures: Vec<_> = checks
        .iter()
        .filter_map(|check| check().err().map(|error| error.to_string()))
        .collect();
    if !failures.is_empty() {
        return Err(failures.join("\n").into());
    }
    log::info!("Dock checks passed.");
    Ok(())
}

/// Start the prepared permission turn and wait until its card has settled.
pub(super) fn waiting(fixture: &mut Fixture) -> Result<()> {
    fixture.prompt("Review the report and the replay checks.")?;
    fixture.wait("pending permission", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() > 0)
    })?;
    fixture.permission_ready()
}

/// Esc in the front card tucks the deck; the draft goes into the composer.
pub(super) fn write_draft(fixture: &mut Fixture) -> Result<()> {
    press(fixture, &["escape"])?;
    fixture.window(|window, cx| window.input(DRAFT, cx))?;
    fixture.frame()?;
    Ok(())
}

/// The composer's text, which nothing in the deck may change.
pub(super) fn draft(fixture: &mut Fixture) -> String {
    let composer = fixture.read(|view| view.snapshot_composer());
    fixture
        .cx
        .update(|cx| composer.read(cx).value().to_string())
}

/// Queue one more request whose typed target is `command`.
pub(super) fn add_request(
    fixture: &mut Fixture,
    name: &str,
    command: &str,
) -> Result<PermissionId> {
    let tool = ToolCallId::new(format!("strip-{name}"));
    let id = PermissionId::new(format!("strip-{name}"));
    let before = fixture.read(|view| {
        view.active_tab()
            .map_or(0, |tab| tab.copy.borrow().pending_count())
    });
    let mut call = ToolCall::new(tool.clone(), "Run a command", ToolKind::Execute);
    if name == "withheld" {
        // The log's preview of a call whose raw input was over its budget.
        call.payload.raw_input_bytes = Some(70_000);
    }
    super::thread_setup::timeline::apply(
        fixture,
        vec![
            ThreadEvent::ToolCall(call),
            ThreadEvent::PermissionRequest {
                target: Some(PermissionTarget::Review {
                    description: avcode_events::PermissionDescription::Prepared,
                    scope: None,
                    target: Some(Box::new(PermissionTarget::CommandLine {
                        command: command.into(),
                    })),
                }),
                id: id.clone(),
                tool_call: tool,
                options: vec![
                    PermissionOption {
                        id: PermissionOptionId::new(format!("strip-{name}-allow")),
                        label: "Allow".into(),
                        kind: PermissionOptionKind::AllowOnce,
                    },
                    PermissionOption {
                        id: PermissionOptionId::new(format!("strip-{name}-deny")),
                        label: "Deny".into(),
                        kind: PermissionOptionKind::RejectOnce,
                    },
                ],
                grant: None,
                subagent: None,
            },
        ],
    )?;
    fixture.wait("the added request", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == before + 1)
    })?;
    Ok(id)
}

pub(super) fn still_waiting(fixture: &mut Fixture, label: &str) -> Result<()> {
    if fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() > 0)
    }) {
        Ok(())
    } else {
        Err(format!("{label} answered the request").into())
    }
}

pub(super) fn press(fixture: &mut Fixture, keys: &[&str]) -> Result<()> {
    for key in keys {
        fixture.window(|window, cx| window.press(key, cx))?;
        fixture.frame()?;
    }
    Ok(())
}

/// The ids that must show and those that must not.
pub(super) fn expect(
    fixture: &mut Fixture,
    shown: &[&str],
    hidden: &[&str],
    label: &str,
) -> Result<()> {
    let (missing, extra) = fixture.window(|window, _| {
        let visible = |id: &&str| {
            window
                .try_find((*id).to_owned())
                .is_some_and(|node| node.visible())
        };
        (
            shown
                .iter()
                .copied()
                .filter(|id| !visible(id))
                .collect::<Vec<_>>(),
            hidden
                .iter()
                .copied()
                .filter(|id| visible(id))
                .collect::<Vec<_>>(),
        )
    })?;
    if missing.is_empty() && extra.is_empty() {
        Ok(())
    } else {
        Err(format!("{label}: missing {missing:?}, unexpected {extra:?}").into())
    }
}

/// The shelf the window has open, for the shelf checks.
pub(super) fn open_shelf(fixture: &mut Fixture) -> Option<Shelf> {
    fixture.read(crate::view::WorkspaceView::snapshot_open_shelf)
}
