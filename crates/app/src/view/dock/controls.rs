//! The thread's dock assembled for drawing: the Decision Deck with its front
//! card, the cards behind and the tucked bar, the bar's triggers, the
//! turn's action, and the padding the thread keeps clear above it.

use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::Button;
use gpui_kit::*;

use super::super::WorkspaceView;
use crate::composer::deck::fit::{self, Frame};
use crate::composer::deck::layout::Limits;
use crate::composer::deck::{self, Card, Depth};
use crate::composer::deck_view::{self, Peek};
use crate::composer::{self, dock};
use crate::surface::texture_button::{self, Dress, Scale, Tone};
use crate::theme::scale;
use crate::thread::questions::DecisionId;
use crate::thread_tab::ThreadTab;

/// The dock's height before it was first measured.
const DOCK_GUESS: Pixels = px(150.);

impl WorkspaceView {
    pub(in crate::view) fn fit_dock_editor(&mut self, window: &Window, cx: &mut Context<Self>) {
        let rows = self.active_index().map_or(6, |index| {
            self.deck_limits(&self.tabs[index], window).editor_rows
        });
        if self.dock.editor_rows != Some((self.input.entity_id(), rows)) {
            self.dock.editor_rows = Some((self.input.entity_id(), rows));
            self.input
                .update(cx, |input, cx| input.set_auto_grow(1, rows, cx));
        }
    }

    fn deck_limits(&self, tab: &ThreadTab, window: &Window) -> Limits {
        let cards =
            if tab.native.is_some() || tab.conversation.deck_tucked || self.shown_shelf().is_some()
            {
                0
            } else {
                self.deck_decision_count(tab)
            };
        Limits::new(self.deck_area(window), cards)
    }

    fn deck_area(&self, window: &Window) -> Pixels {
        self.dock.measured.area().map_or(
            window.viewport_size().height - scale::control::TITLE_ROW,
            |area| area.size.height,
        )
    }

    /// Everything the thread's dock shows: the deck over the composer, the
    /// composer with its bar, and the lines under it.
    pub(in crate::view) fn thread_controls(
        &self,
        tab: &ThreadTab,
        ready: bool,
        width: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> composer::Controls {
        let notice = self.composer_notice(tab);
        let gutter = scale::deck::DOCK_X;
        let dock_width = scale::deck::dock_width(width);
        let fold = dock::bar::fold(f32::from(dock_width));
        let can_change =
            tab.ready() && self.can_use(&tab.info.driver) && !self.conversation.disconnected;
        let measured = self.dock.measured.clone();
        let dock_height = measured.dock().unwrap_or(DOCK_GUESS);
        let record_deck = self.shown_shelf().is_none() && !tab.conversation.deck_tucked;
        let pills = [
            Some(self.mode_pill(can_change, fold, cx)),
            Some(self.harness_pill(
                self.thread_model(tab),
                self.thread_reasoning(tab).filter(|_| fold.reasoning),
                cx,
            )),
            self.agents_pill(fold, cx),
        ];
        composer::Controls {
            gutter,
            action: self.turn_action(tab, (ready, fold.send), cx),
            pills: pills.into_iter().flatten().collect(),
            ready,
            notice,
            narrow: !fold.reasoning,
            mode_note: self.mode_note(tab),
            model_note: self
                .dock_models()
                .and_then(|place| self.model_note(&place))
                // A choice that waits for the next turn is said once, in the
                // shelf's footer; under the composer only a refusal speaks.
                .filter(|(_, refusal)| *refusal)
                .map(|(note, refusal)| (note.into(), refusal)),
            retry_save: tab.failed_to_save(),
            check_deletion: self.shell.deletions.unconfirmed(&tab.info.id),
            delegation: composer::delegation_controls::render(tab, self, cx),
            deck: self.deck(tab, (width, dock_width), window, cx),
            scrim: dock_height.max(scale::deck::SCRIM),
            measure: Box::new(move |height, deck_height, window| {
                measured.record_dock(height, window);
                measured.record_overlay(deck_height);
                if record_deck {
                    measured.record_persistent_deck(deck_height, window);
                }
            }),
        }
    }

    /// The thread's padding under its last line for the dock as it is.
    pub(in crate::view) fn thread_padding(&self, tab: &ThreadTab) -> Pixels {
        let decisions = self.deck_decision_count(tab) + usize::from(self.answered_decision(tab));
        deck::bottom_padding(
            deck::reserve(decisions, tab.conversation.deck_tucked),
            self.dock.measured.dock().unwrap_or(DOCK_GUESS),
            self.dock.measured.persistent_deck(),
        )
    }

    /// The deck over the composer: the tucked bar, or the front card with
    /// the cards behind it.
    fn deck(
        &self,
        tab: &ThreadTab,
        (width, dock_width): (Pixels, Pixels),
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (cards, decisions, tucked) = self.deck_cards(tab);
        if tucked {
            return Some(deck_view::render(
                deck_view::Deck {
                    behind: Vec::new(),
                    front: None,
                    tucked: Some(decisions),
                    cards: decisions,
                    width: dock_width,
                    peek: px(0.),
                },
                cx,
            ));
        }
        // An answered request keeps the front for its settling time, so the
        // next one never appears under the pointer.
        let answered = self.answered_decision(tab);
        let (front, behind) = match cards.split_first() {
            Some((Card::Shelf(_), rest)) => (self.shelf(window, cx), rest),
            _ if answered || !cards.is_empty() => {
                let rest = if answered { &cards[..] } else { &cards[1..] };
                (
                    self.front_decision(tab, (width, dock_width), window, cx),
                    rest,
                )
            }
            _ => (None, &cards[..]),
        };
        let front = front?;
        let limits = self.deck_limits(tab, window);
        let peek = if self.shown_shelf().is_some() {
            deck::place::room(decisions + 1)
        } else {
            limits.peek
        };
        let behind = behind
            .iter()
            .filter(|_| peek > px(0.))
            .take(2)
            .enumerate()
            .map(|(index, card)| self.peek(tab, card, deck::depth(index + 1, false)))
            .collect();
        Some(deck_view::render(
            deck_view::Deck {
                behind,
                front: Some(front),
                tucked: None,
                cards: decisions + usize::from(answered || self.shown_shelf().is_some()),
                width: dock_width,
                peek,
            },
            cx,
        ))
    }

    /// The front decision's card, told what the deck measured last frame
    /// and measured again as it is drawn.
    fn front_decision(
        &self,
        tab: &ThreadTab,
        (width, dock_width): (Pixels, Pixels),
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let measured = self.dock.measured.clone();
        let id = self
            .permissions
            .thread
            .value()
            .map(|(key, _, _)| key.id.clone())?;
        let front = (tab.info.id.clone(), Card::Decision(id));
        let limits = self.deck_limits(tab, window);
        let room = (self.deck_area(window) - measured.dock().unwrap_or(DOCK_GUESS) - limits.peek)
            .max(px(0.));
        *tab.conversation.deck_frame.borrow_mut() = Frame {
            deck: true,
            room: limits.body_room(room),
            key_caps: fit::key_caps(dock_width - scale::deck::INSET * 2.),
            visible: measured.visible(&tab.info.id),
        };
        let card = self.draw_decision_card(tab, width, window, cx)?;
        Some(self.measure_front(front, card))
    }

    /// Wrap a front card so the next frame knows where it was drawn.
    pub(in crate::view) fn measure_front(
        &self,
        card: (avcode_events::ThreadId, Card),
        element: AnyElement,
    ) -> AnyElement {
        let measured = self.dock.measured.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .min_h_0()
            .on_children_prepainted(move |bounds, window, cx| {
                if let Some(drawn) = bounds.first() {
                    let now = cx.background_executor().now();
                    measured.record_front(&card, *drawn, now, window);
                }
            })
            .child(element)
            .into_any_element()
    }

    /// What a card behind the front one says on its peek strip.
    fn peek(&self, tab: &ThreadTab, card: &Card, depth: Depth) -> Peek {
        let text = match card {
            Card::Decision(DecisionId::Permission(id)) => {
                composer::permission_card::peek_text(tab, id)
            }
            Card::Decision(DecisionId::Question(id)) => composer::question_card::peek_text(tab, id),
            Card::Shelf(_) => None,
        };
        Peek {
            card: card.clone(),
            depth,
            hovered: self.dock.hovered.as_ref() == Some(card),
            icon: None,
            text: text.unwrap_or_else(|| "Waiting request".into()).into(),
        }
    }

    /// Whether the open thread's shown request has just been answered.
    pub(in crate::view) fn answered_decision(&self, tab: &ThreadTab) -> bool {
        self.permissions
            .thread
            .value()
            .is_some_and(|(key, _, resolved)| resolved && key.thread == tab.info.id)
    }

    /// The one line under the composer, most pressing first; what Copy
    /// thread is doing goes with it, never hidden by it.
    /// The thread's composer takes text: the thread is loaded, not
    /// archived, its harness usable, and it is not being deleted.
    pub(in crate::view) fn composer_open(&self, tab: &ThreadTab) -> bool {
        let archived = self
            .summary(&tab.info.id)
            .is_some_and(|thread| thread.archived);
        tab.ready()
            && !archived
            && self.can_use(&tab.info.driver)
            && !self.shell.deletions.includes(&tab.info.id)
    }

    pub(in crate::view) fn composer_notice(&self, tab: &ThreadTab) -> Option<SharedString> {
        let notice = self.composer_own_notice(tab);
        match (tab.copy_status.map(|copy| copy.words()), notice) {
            (Some(copy), Some(notice)) => Some(format!("{copy} {notice}").into()),
            (Some(copy), None) => Some(copy.into()),
            (None, notice) => notice,
        }
    }

    fn composer_own_notice(&self, tab: &ThreadTab) -> Option<SharedString> {
        let archived = self
            .summary(&tab.info.id)
            .is_some_and(|thread| thread.archived);
        if self.shell.deletions.unconfirmed(&tab.info.id) {
            Some(crate::view::shell::UNCONFIRMED_DELETION.into())
        } else if self.shell.deletions.includes(&tab.info.id) {
            Some(DELETING.into())
        } else if tab.draft_limit_notice {
            Some(composer::drafts::LIMIT_NOTICE.into())
        } else if tab.return_while_running && tab.stopping() {
            Some(composer::return_key::TURN_STOPPING.into())
        } else if tab.return_while_running && tab.running() {
            Some(composer::return_key::TURN_RUNNING.into())
        } else if let Some(notice) = &tab.notice {
            Some(notice.clone())
        } else if self.preparing_threads.contains(&tab.info.id) {
            Some("Preparing this thread’s history for faster opening…".into())
        } else if archived {
            Some("Restore this thread from Archive to send another message.".into())
        } else {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| {
                    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
                });
            tab.copy
                .borrow()
                .usage_limits()
                .and_then(|limits| crate::usage_limit::notice(limits, now))
                .map(Into::into)
        }
    }

    /// Send, or Stop while a turn runs, in the composer's bar: the composer
    /// stays under the deck in every state, so Stop never moves.
    fn turn_action(
        &self,
        tab: &ThreadTab,
        (ready, label): (bool, bool),
        cx: &Context<Self>,
    ) -> AnyElement {
        if tab.can_stop() {
            let stopping = tab.stopping();
            let button =
                texture_button::texture(Button::new("stop"), Tone::Raised, Scale::Regular, cx)
                    .child(texture_button::label(if stopping {
                        "Stopping…"
                    } else {
                        "Stop"
                    }))
                    .disabled(stopping)
                    .tooltip("Stop the turn · ⌘.")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.stop_active_turn(window, cx);
                    }));
            let dress =
                Dress::new(Tone::Raised, Scale::Regular).dimmed(stopping, scale::dock::DISABLED);
            texture_button::press("stop-face", button, dress, cx).into_any_element()
        } else {
            // As the design draws it, Send keeps its look with nothing to
            // send; pressing it then does nothing. It dims only while the
            // thread cannot take a message.
            let disabled = !ready || self.conversation.disconnected || tab.sending();
            composer::bar_view::send(Button::new("send"), label, disabled, cx)
                .map(|send| {
                    send.tooltip("Send · ↵ · New line · ⇧↵")
                        .on_click(cx.listener(|this, _, window, cx| this.submit_draft(window, cx)))
                })
                .into_any_element()
        }
    }
}

/// Under a composer closed from a confirmed deletion until its answer.
pub(in crate::view) const DELETING: &str = "This thread is being deleted.";
