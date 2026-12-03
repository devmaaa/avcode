use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// An answer control accepts a pointer, touch or Space activation.
pub(crate) fn accept_answer_click(event: &ClickEvent) -> bool {
    !matches!(event, ClickEvent::Keyboard(key) if key.button == KeyboardButton::Enter)
}

use crate::conversation::note;
use crate::conversation::turn::{self, State};
use crate::surface::press::Press;
use crate::surface::texture_button::{self, Tone};
use crate::surface::{EtchedSeparator, appear, banner};
use crate::theme::scale::dock as measure;
use crate::theme::scale::{column, control, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind, shadow};
use crate::thread_tab::ThreadTab;
use crate::view::WorkspaceView;

pub(crate) mod bar_view;
pub(crate) mod deck;
pub(crate) mod deck_view;
pub(crate) mod delegation_controls;
pub(crate) mod dock;
pub(crate) mod drafts;
pub(crate) mod editors;
pub(crate) mod glyph_coverage;
pub(crate) mod paste;
pub(crate) mod permission_card;
pub(crate) mod question_card;
pub(crate) mod recall;
pub(crate) mod return_key;
pub(crate) mod reviewed_value;
pub(crate) mod search_bar;
pub(crate) mod shelf_view;
pub(crate) mod status_strip;
pub(crate) mod submission;

/// Where the dock reports its drawn height each frame.
pub(crate) type Measure = Box<dyn Fn(Pixels, Pixels, &mut Window) + 'static>;

pub(crate) struct Controls {
    /// Send, or Stop while a turn runs.
    pub(crate) action: AnyElement,
    /// The space at the dock's sides for the window's width.
    pub(crate) gutter: Pixels,
    /// The shelf triggers, in the bar's order.
    pub(crate) pills: Vec<AnyElement>,
    pub(crate) ready: bool,
    pub(crate) notice: Option<SharedString>,
    /// Why the mode in force differs from the one chosen, in quiet words.
    pub(crate) mode_note: Option<SharedString>,
    /// The dock is at most `dock::bar::NARROW` wide: the bar tightens.
    pub(crate) narrow: bool,
    /// A model choice the harness has not confirmed, or its refusal (true).
    pub(crate) model_note: Option<(SharedString, bool)>,
    pub(crate) retry_save: bool,
    /// A deletion with no outcome past its bound: Check again.
    pub(crate) check_deletion: bool,
    pub(crate) delegation: Option<delegation_controls::Dock>,
    /// The Decision Deck over the composer, when anything is in it.
    pub(crate) deck: Option<AnyElement>,
    /// The scrim's height behind the composer and the lines under it.
    pub(crate) scrim: Pixels,
    /// Told the drawn height of the composer and the lines under it.
    pub(crate) measure: Measure,
}

/// The floating dock over the thread's bottom: the deck, the composer and
/// the quiet lines under it, on a scrim that fades the thread out behind
/// the composer only. The wrapper and its gutters take no pointer, so the
/// thread behind them scrolls and takes clicks; only the cards, the tucked
/// bar and the composer do.
pub(crate) fn render(
    tab: &ThreadTab,
    input: &Entity<TextareaState>,
    controls: Controls,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let show_turn_state = shows_state_line(tab) && !shows_delegation_state(tab, &controls);
    let detached = !tab.list.is_following_tail() && !tab.copy.borrow().items().is_empty();
    let report = controls.measure;
    let has_footer = show_turn_state
        || controls.notice.is_some()
        || controls.mode_note.is_some()
        || controls.model_note.is_some()
        || controls.delegation.is_some();
    let footer = v_flex()
        .w_full()
        .gap(space::SM)
        .pt(space::SM)
        .bg(Palette::of(cx).surface.window.background)
        .when(show_turn_state, |base| base.child(state_line(tab, cx)))
        .children(controls.notice.map(|notice| {
            let key = SharedString::from(format!("composer-notice-{}-{notice}", tab.info.id));
            let message = note::titled(
                note::Kind::new("icons/circle-x.svg", StateKind::Failure),
                notice,
                None,
                cx,
            );
            let retry = notice_action(controls.retry_save, controls.check_deletion, cx);
            let line = banner(message, retry);
            appear(key, line)
        }))
        .children(controls.mode_note.map(|note| mode_note(note, cx)))
        .children(
            controls
                .model_note
                .map(|(note, refusal)| model_note(note, refusal, cx)),
        )
        .children(controls.delegation.map(|dock| dock.element));
    let base = v_flex()
        .w_full()
        .flex_none()
        .child(
            div().id("composer-editor-dock").w_full().child(editor_card(
                "composer-editor",
                Textarea::new(input)
                    .appearance(false)
                    .aria_label("Message")
                    .disabled(!controls.ready),
                Bar {
                    pills: controls.pills,
                    limit: limit_note(input.read(cx).text().len(), cx),
                    action: Some(controls.action),
                    narrow: controls.narrow,
                },
            )),
        )
        .when(has_footer, |base| base.child(footer));
    // The way back to the latest message floats above the deck, so
    // leaving the tail never moves the list.
    let above = div()
        .relative()
        .w_full()
        .flex()
        .flex_col()
        .min_h_0()
        .when(detached, |above| {
            above.child(
                div()
                    .absolute()
                    .top(-control::BUTTON_SM - space::XS)
                    .right_0()
                    .child(jump_latest(tab, cx)),
            )
        })
        .children(controls.deck);
    let bottom = crate::theme::scale::deck::DOCK_BOTTOM;
    div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .justify_end()
        .items_center()
        .child(scrim(controls.scrim, cx))
        .child(
            v_flex()
                .on_children_prepainted(move |bounds, window, _| {
                    if let [above, base] = bounds.as_slice() {
                        report(
                            base.size.height + bottom,
                            (base.top() - above.top()).max(px(0.)),
                            window,
                        );
                    }
                })
                .id("composer-dock")
                .test_support()
                .relative()
                .w_full()
                .min_h_0()
                .max_h_full()
                .max_w(crate::theme::scale::deck::DOCK_WIDTH + controls.gutter * 2.)
                .px(controls.gutter)
                .pb(bottom)
                .child(above)
                .child(base),
        )
}

fn shows_delegation_state(tab: &ThreadTab, controls: &Controls) -> bool {
    !tab.stopping()
        && !tab.sending()
        && controls
            .delegation
            .as_ref()
            .is_some_and(|dock| dock.shows_waiting_state)
}

/// The fade behind the composer: transparent at its top, the paper at 80 %
/// by its middle and whole from 82 % down, so the thread dissolves before
/// the composer's margin and the deck's corners stay clear.
fn scrim(height: Pixels, cx: &App) -> impl IntoElement {
    let paper = Palette::of(cx).surface.window.background;
    let faint = paper.alpha(0.);
    let mid = paper.alpha(crate::theme::scale::deck::SCRIM_MID_ALPHA);
    let full = crate::theme::scale::deck::SCRIM_FULL;
    let middle = crate::theme::scale::deck::SCRIM_MID;
    v_flex()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(height)
        .child(div().w_full().h(relative(middle)).bg(linear_gradient(
            180.,
            linear_color_stop(faint, 0.),
            linear_color_stop(mid, 1.),
        )))
        .child(
            div()
                .w_full()
                .h(relative(full - middle))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(mid, 0.),
                    linear_color_stop(paper, 1.),
                )),
        )
        .child(div().w_full().flex_1().bg(paper))
}

/// What the empty editor says: who the message goes to (`Message Claude
/// Code…`).
pub(crate) fn placeholder(driver: &avcode_events::DriverSpec) -> String {
    format!("Message {}…", crate::discovery::label(driver))
}

/// A reasoning level as the model control shows it: its first letter
/// raised ("high" → "High"), nothing for an empty level.
pub(crate) fn reasoning_word(level: &str) -> Option<String> {
    let level = level.trim();
    let mut letters = level.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

/// The composer's bar under the editor.
pub(crate) struct Bar {
    pub(crate) pills: Vec<AnyElement>,
    pub(crate) limit: Option<Div>,
    pub(crate) action: Option<AnyElement>,
    /// The dock is at most `dock::bar::NARROW` wide: the bar tightens.
    pub(crate) narrow: bool,
}

/// The grounded composer: the editor, an etched seam, then the bar. The
/// New Thread screen draws its first-message field with the same card.
pub(crate) fn editor_card(id: &'static str, editor: Textarea, bar: Bar) -> AnyElement {
    let gap = if bar.narrow {
        measure::BAR_GAP_NARROW
    } else {
        measure::BAR_GAP
    };
    div()
        .id(id)
        .test_support()
        .w_full()
        .occlude()
        .child(
            grounded_card()
                .child(
                    div()
                        .id("composer-draft-viewport")
                        .test_support()
                        .overflow_hidden()
                        .pt(measure::EDITOR_TOP)
                        .px(measure::EDITOR_X)
                        .pb(measure::EDITOR_BOTTOM)
                        .min_h(measure::EDITOR_MIN + measure::EDITOR_TOP + measure::EDITOR_BOTTOM)
                        .child(
                            editor
                                .xsmall()
                                .text_size(typography::PROSE.size)
                                .line_height(measure::EDITOR_LINE),
                        ),
                )
                .child(EtchedSeparator)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .map(|line| {
                            if bar.narrow {
                                line.pt(measure::BAR_TOP_NARROW)
                                    .px(measure::BAR_X_NARROW)
                                    .pb(measure::BAR_BOTTOM_NARROW)
                            } else {
                                line.pt(measure::BAR_TOP)
                                    .px(measure::BAR_X)
                                    .pb(measure::BAR_BOTTOM)
                            }
                        })
                        .gap(gap)
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(gap)
                                .children(bar.pills),
                        )
                        .children(bar.limit)
                        .children(bar.action.map(|action| div().flex_none().child(action))),
                ),
        )
        .into_any_element()
}

/// The dock's card: radius 18, pure paper falling to paper, grounded by
/// a hairline ring and a soft drop (`.composer-card`). A permission card
/// drawn outside the deck, as in a native timeline, uses the same card.
pub(crate) fn grounded_card() -> GroundedCard {
    GroundedCard::default()
}

/// See [`grounded_card`].
#[derive(Default, IntoElement)]
pub(crate) struct GroundedCard {
    children: Vec<AnyElement>,
}

impl ParentElement for GroundedCard {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for GroundedCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let raised = palette.surface.raised;
        v_flex()
            .relative()
            .w_full()
            .rounded(radius::XL)
            .bg(linear_gradient(
                180.,
                linear_color_stop(raised.gradient_top, 0.),
                linear_color_stop(raised.gradient_bottom, 1.),
            ))
            .shadow(shadow::composer(palette.dark))
            .children(self.children)
    }
}

/// The size limit, shown only when the draft comes near it.
fn limit_note(bytes: usize, cx: &App) -> Option<Div> {
    let share = bytes as f32 / submission::MAX_BYTES as f32;
    if share < column::LIMIT_NOTE_SHARE {
        return None;
    }
    let tone = Palette::of(cx).state.tone(if submission::too_long(bytes) {
        StateKind::Failure
    } else {
        StateKind::Attention
    });
    Some(
        div()
            .ml_auto()
            .min_h(control::BUTTON_SM)
            .flex()
            .items_center()
            .text_size(typography::SMALL.size)
            .text_color(tone.foreground)
            .child(format!(
                "{} of {} KiB",
                bytes.div_ceil(1024),
                submission::MAX_BYTES / 1024
            )),
    )
}

fn state_line(tab: &ThreadTab, cx: &Context<WorkspaceView>) -> impl IntoElement {
    let copy = tab.copy.borrow();
    let running = tab.running();
    let elapsed = tab.display_elapsed();
    tab.conversation
        .drawn_elapsed_second
        .set(elapsed.map(|elapsed| elapsed / 1000));
    let state = if tab.failed_to_save() {
        State::SaveFailed
    } else if tab.stopping() {
        State::Stopping
    } else if tab.sending() {
        State::Sending
    } else {
        State::new(
            running,
            tab.stopping(),
            tab.decisions.order().len(),
            elapsed,
        )
        .stalled(copy.stalled())
    };
    let ending = (state == State::Settled)
        .then(|| settled_status(copy.items()))
        .flatten();
    let kind = ending.map_or_else(
        || match state {
            State::Stopping | State::SaveFailed | State::Stalled => StateKind::Attention,
            State::Working | State::Sending => StateKind::Working,
            _ => StateKind::Neutral,
        },
        |(_, kind)| kind,
    );
    let detail = (state == State::Working)
        .then(|| copy.active_step())
        .flatten()
        .map(|step| SharedString::from(step.to_owned()))
        .or_else(|| {
            (!tab.conversation.deck_tucked || !matches!(state, State::Waiting(_)))
                .then(|| state.waiting_detail())
                .flatten()
                .map(SharedString::from)
        });
    let word = ending.map_or_else(|| state.label(), |(word, _)| word.to_owned());
    let spoken = SharedString::from(match &detail {
        Some(detail) => format!("{word}. {detail}"),
        None => word.clone(),
    });
    status_strip::render(
        status_strip::Strip {
            state: kind,
            word: word.into(),
            elapsed: elapsed.map(|elapsed| turn::elapsed_label(elapsed).into()),
            detail,
            mark: match state {
                State::Waiting(_) => Some("icons/circle-pause.svg"),
                State::Stalled => Some("icons/circle-alert.svg"),
                _ => None,
            },
        },
        cx,
    )
    .id("turn-state")
    .test_support()
    .role(Role::Status)
    .aria_label(spoken)
}

fn settled_status(items: &[crate::thread::Item]) -> Option<(&'static str, StateKind)> {
    use crate::thread::Item;
    let Item::TurnEnd { reason, detail, .. } = items.last()? else {
        return None;
    };
    let ending = turn::ending(*reason, detail.as_deref());
    if ending.error {
        Some((ending.title, StateKind::Failure))
    } else if ending.next.is_some() {
        Some((ending.title, StateKind::Attention))
    } else {
        None
    }
}

/// The state line is there while a turn runs, is paused or waits, and
/// after a turn that ended badly; a turn that ended well leaves none (its
/// time is in the reply's meta line).
fn shows_state_line(tab: &ThreadTab) -> bool {
    tab.can_stop()
        || tab.sending()
        || tab.stopping()
        || tab.failed_to_save()
        || settled_status(tab.copy.borrow().items()).is_some()
}

/// Why the mode in force differs from the one chosen, in quiet words.
fn mode_note(note: SharedString, cx: &Context<WorkspaceView>) -> impl IntoElement {
    div()
        .id("mode-note")
        .test_support()
        .px(space::MD)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child(note)
}

/// The model choice's quiet line: a refusal carries the attention mark and
/// says what happened in words, so it never rests on colour.
fn model_note(note: SharedString, refusal: bool, cx: &Context<WorkspaceView>) -> impl IntoElement {
    let palette = Palette::of(cx);
    h_flex()
        .id("model-note")
        .test_support()
        .role(Role::Status)
        .px(space::MD)
        .gap(space::XS)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(if refusal {
            palette.text.secondary
        } else {
            palette.text.muted
        })
        .when(refusal, |line| {
            line.child(
                svg()
                    .path("icons/circle-alert.svg")
                    .size(crate::theme::scale::icon::GLYPH)
                    .flex_none()
                    .text_color(palette.state.attention.mark),
            )
        })
        .child(div().min_w_0().child(note))
}

/// Try again after a turn failed to save.
fn retry_save(cx: &Context<WorkspaceView>) -> AnyElement {
    let button = Button::new("retry-thread-save")
        .small()
        .flex_none()
        .label("Try again")
        .tooltip("Save this turn again")
        .on_click(cx.listener(|view, _, window, cx| {
            view.retry_after_save_failure(window, cx);
        }));
    texture_button::adopt("retry-thread-save", button, Tone::Raised, radius::SM, cx)
        .into_any_element()
}

/// The button beside a composer notice: retry a failed save, or check a
/// deletion that has no outcome yet.
fn notice_action(
    retry: bool,
    check_deletion: bool,
    cx: &Context<WorkspaceView>,
) -> Option<AnyElement> {
    if retry {
        Some(retry_save(cx))
    } else {
        check_deletion.then(|| self::check_deletion(cx))
    }
}

fn check_deletion(cx: &Context<WorkspaceView>) -> AnyElement {
    let button = Button::new("check-deletion")
        .small()
        .flex_none()
        .label("Check again")
        .tooltip("Ask the engine whether the thread is gone")
        .on_click(cx.listener(|view, _, _, cx| view.check_deletions(cx)));
    texture_button::adopt("check-deletion", button, Tone::Raised, radius::SM, cx).into_any_element()
}

/// The way back to the latest message while the reader is above it.
fn jump_latest(tab: &ThreadTab, cx: &Context<WorkspaceView>) -> Press<Button> {
    let button = Button::new("jump-latest")
        .small()
        .flex_none()
        .icon(Icon::default().path("icons/arrow-down.svg"))
        .label(if tab.conversation.new_reply.get() {
            "New reply"
        } else {
            "Latest"
        })
        .tooltip("Go to latest message · ⌘End")
        .on_click(cx.listener(|view, _, _, cx| view.latest_reply(cx)));
    texture_button::adopt("jump-latest", button, Tone::Ghost, radius::SM, cx)
}

#[cfg(test)]
mod tests {
    use avcode_events::DriverSpec;

    use super::{placeholder, reasoning_word};

    #[test]
    fn the_empty_editor_names_the_harness() {
        assert_eq!(placeholder(&DriverSpec::Claude), "Message Claude Code…");
        assert_eq!(placeholder(&DriverSpec::Codex), "Message Codex…");
    }

    #[test]
    fn a_reasoning_level_reads_as_a_word() {
        let cases = [
            ("high", Some("High")),
            ("xhigh", Some("Xhigh")),
            ("Medium", Some("Medium")),
            (" low ", Some("Low")),
            ("", None),
            ("  ", None),
        ];
        for (level, word) in cases {
            assert_eq!(reasoning_word(level).as_deref(), word, "{level:?}");
        }
    }
}
