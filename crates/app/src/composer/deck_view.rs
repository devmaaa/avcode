//! The Decision Deck as drawn above the composer: the front card on its
//! sheet, the cards behind it as narrower sheets raised by their offset
//! with their peek strips, or the tucked bar. What goes where is decided in
//! `composer::deck`; this file only draws it.

use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::deck::place::{self, PEEK, Placement};
use super::deck::{self as model, Card, Depth};
use crate::surface::press::{self, Press, looks};
use crate::surface::{Edge, EdgeOf as _, IconButton, attention_dot, tweened};
use crate::theme::motion;
use crate::theme::scale::{border, deck, icon, typography};
use crate::theme::tokens::{Palette, shadow};
use crate::view::WorkspaceView;

/// The decision sheet has three zones. Only the body can shrink.
pub(super) fn decision<E: Styled + InteractiveElement + ParentElement>(
    frame: E,
    header: impl IntoElement,
    body: impl IntoElement,
    choices: impl IntoElement,
    cx: &App,
) -> E {
    sheet(frame, cx)
        .min_h_0()
        .child(
            div()
                .id("deck-header")
                .test_support()
                .flex_none()
                .child(header),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_auto()
                .min_h_0()
                .max_h(model::layout::review_body())
                .child(body),
        )
        .child(
            div()
                .id("deck-choices")
                .test_support()
                .flex_none()
                .child(choices),
        )
}

/// The single scroll viewport for a decision body. The next layout records
/// whether an open review has actually exposed all its content.
pub(super) struct ReviewViewport {
    pub(super) scroll: crate::permission::scroll::OpenReview,
    pub(super) paint: crate::permission::scroll::ReviewPaint,
    pub(super) observed: Box<ReviewObserver>,
}

type ReviewObserver = dyn Fn(crate::permission::scroll::Exposure, bool, &App);

pub(super) fn body(
    area: Stateful<Div>,
    id: &'static str,
    scroll: &ScrollHandle,
    review: Option<ReviewViewport>,
    cx: &App,
) -> AnyElement {
    let bar = crate::surface::vertical_scrollbar(scroll, cx);
    div()
        .on_children_prepainted(move |bounds, window, cx| {
            if let (Some(review), Some(viewport)) = (&review, bounds.first()) {
                let moved = review.scroll.measure(*viewport, &review.paint, window, cx);
                (review.observed)(review.scroll.exposure(), moved, cx);
            }
        })
        .id(id)
        .test_support()
        .relative()
        .flex()
        .flex_col()
        .flex_auto()
        .min_h_0()
        .child(
            area.min_h_0()
                .flex_auto()
                .overflow_y_scroll()
                .track_scroll(scroll),
        )
        .child(div().absolute().inset_0().child(bar))
        .into_any_element()
}

/// The sheet a front card is drawn on: 5 in from the composer's sides, its
/// top corners rounded, running 14 under the composer's top edge. The
/// element keeps its id, role and focus; it gets the sheet's look.
pub(crate) fn sheet<E: Styled + InteractiveElement>(element: E, cx: &App) -> E {
    let palette = Palette::of(cx);
    let raised = palette.surface.raised;
    element
        .relative()
        .flex()
        .flex_col()
        .mx(deck::INSET)
        .mb(-deck::TUCK)
        .pb(deck::TUCK)
        .rounded_t(deck::RADIUS)
        .border(border::EMPHASIS)
        .border_color(transparent_black())
        .bg(linear_gradient(
            180.,
            linear_color_stop(raised.gradient_top, 0.),
            linear_color_stop(raised.gradient_bottom, 1.),
        ))
        .shadow(shadow::deck_front(palette.dark))
        .occlude()
}

/// The front card's tuck control: the deck folds into its bar.
pub(crate) fn tuck_button(cx: &Context<WorkspaceView>) -> IconButton {
    IconButton::new(
        "deck-tuck",
        "icons/chevron-down.svg",
        "Tuck the decisions · Esc",
    )
    .compact()
    .on_click(cx.listener(|view, _, window, cx| view.tuck_deck(window, cx)))
}

/// What a card behind the front one says on its peek strip.
pub(crate) struct Peek {
    pub(crate) card: Card,
    pub(crate) depth: Depth,
    pub(crate) hovered: bool,
    /// The attention dot for a decision, else the shelf's icon.
    pub(crate) icon: Option<&'static str>,
    pub(crate) text: SharedString,
}

/// The deck to draw.
pub(crate) struct Deck {
    /// Front first; only the cards at depth 1 and 2 are drawn here.
    pub(crate) behind: Vec<Peek>,
    pub(crate) front: Option<AnyElement>,
    /// The tucked bar's count, when the deck is tucked.
    pub(crate) tucked: Option<usize>,
    pub(crate) cards: usize,
    /// The deck's width, for the narrower sheets behind.
    pub(crate) width: Pixels,
    pub(crate) peek: Pixels,
}

pub(crate) fn render(deck: Deck, cx: &Context<WorkspaceView>) -> AnyElement {
    if let Some(count) = deck.tucked {
        return tucked_bar(count, cx);
    }
    let Some(front) = deck.front else {
        return div().id("decision-deck").into_any_element();
    };
    let room = deck.peek;
    let width = deck.width - deck::INSET * 2.;
    div()
        .id("decision-deck")
        .test_support()
        .role(Role::Group)
        .aria_label(model::waiting_words(deck.cards))
        .relative()
        .w_full()
        .flex()
        .flex_col()
        .min_h_0()
        .pt(room)
        // The cards behind come first, so the front card paints over them.
        .children(
            deck.behind
                .into_iter()
                .rev()
                .filter_map(|peek| behind(&peek, (room, width), cx)),
        )
        .child(front)
        .into_any_element()
}

/// A card behind the front one: a narrower sheet raised by its offset,
/// whose peek strip shows above the card in front and only brings it to
/// the front.
fn behind(
    peek: &Peek,
    (room, width): (Pixels, Pixels),
    cx: &Context<WorkspaceView>,
) -> Option<AnyElement> {
    let rest = place::place(peek.depth, false, width)?;
    let raised = place::place(peek.depth, true, width)?;
    let palette = Palette::of(cx);
    let key = card_key(&peek.card);
    let hovered = peek.card.clone();
    let strip = peek_strip(peek, cx);
    let sheet = div()
        .id(SharedString::from(format!("deck-behind-{key}")))
        .test_support()
        .absolute()
        .h(room + deck::RADIUS + PEEK)
        .rounded_t(deck::RADIUS)
        .bg(palette.surface.raised.background)
        .shadow(shadow::deck_back(palette.dark))
        .occlude()
        .on_hover(cx.listener(move |view, over: &bool, _, cx| {
            view.hover_deck_card(&hovered, *over, cx);
        }))
        .children(strip);
    let target = if peek.hovered { 1. } else { 0. };
    Some(
        tweened(
            SharedString::from(format!("deck-raise-{key}")),
            sheet,
            (target, motion::DELIBERATE),
            move |sheet, raise| {
                let at = mix(rest, raised, raise);
                sheet
                    .top(room - at.lift)
                    .left(deck::INSET + at.inset)
                    .right(deck::INSET + at.inset)
                    .opacity(at.opacity)
            },
        )
        .into_any_element(),
    )
}

/// The peek strip: the mark, what the card is, and what a click does; at
/// its natural text size, taking the sheet's top corners.
fn peek_strip(peek: &Peek, cx: &Context<WorkspaceView>) -> Option<AnyElement> {
    let palette = Palette::of(cx);
    let shown = place::place(peek.depth, peek.hovered, px(0.))?.peek;
    if !shown {
        return None;
    }
    let key = card_key(&peek.card);
    let card = peek.card.clone();
    let mark = match peek.icon {
        Some(path) => svg()
            .path(path)
            .size(icon::GLYPH)
            .flex_none()
            .text_color(palette.text.muted)
            .into_any_element(),
        None => attention_dot(cx).into_any_element(),
    };
    Some(
        h_flex()
            .id(SharedString::from(format!("deck-peek-{key}")))
            .test_support()
            .role(Role::Button)
            .aria_label(format!("{}. Bring it to the front", peek.text))
            .tab_index(0)
            .w_full()
            .h(PEEK)
            .px(deck::PEEK_X)
            .gap(deck::PEEK_GAP)
            .edge_of(Edge::Top, deck::RADIUS)
            .bg(palette.surface.paper_soft)
            .border_b(border::STANDARD)
            .border_color(palette.surface.edge_soft)
            .text_size(typography::STAMP.size)
            .line_height(PEEK)
            .font_weight(FontWeight(550.))
            .text_color(palette.text.muted)
            .cursor_pointer()
            .child(mark)
            .child(div().flex_1().min_w_0().truncate().child(peek.text.clone()))
            .child(div().flex_none().child("Click to review"))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.promote_card(&card, window, cx);
            })),
    )
    .map(|strip| {
        Press::new(
            SharedString::from(format!("deck-peek-{key}-face")),
            strip,
            looks::row(palette, palette.text.muted),
            motion::INSTANT,
        )
        .corners(Corners {
            top_left: deck::RADIUS,
            top_right: deck::RADIUS,
            ..Corners::default()
        })
        .into_any_element()
    })
}

/// The deck folded into one bar over the composer: how many decisions wait,
/// and the way to open it again. It never answers anything.
fn tucked_bar(count: usize, cx: &Context<WorkspaceView>) -> AnyElement {
    let palette = Palette::of(cx);
    let words = model::waiting_words(count);
    let bar = h_flex()
        .id("deck-tucked")
        .test_support()
        .role(Role::Button)
        .aria_label(format!("{words}. Open the decisions"))
        .tab_index(0)
        .w_full()
        .h(deck::BAR - deck::BAR_TUCK)
        .px(deck::BAR_X)
        .gap(deck::PEEK_GAP)
        .text_size(typography::CONTROL.size)
        .cursor_pointer()
        .child(attention_dot(cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text.primary)
                .child(words),
        )
        .child(press::inked(
            svg()
                .path("icons/chevron-up.svg")
                .size(icon::GLYPH)
                .flex_none()
                .text_color(palette.text.muted),
        ))
        .on_click(cx.listener(|view, _, window, cx| view.untuck_deck(window, cx)));
    let bar = Press::new(
        "deck-tucked-face",
        bar,
        looks::row(palette, palette.text.primary),
        motion::INSTANT,
    )
    .corners(Corners {
        top_left: deck::BAR_RADIUS,
        top_right: deck::BAR_RADIUS,
        ..Corners::default()
    });
    div()
        .id("deck-tucked-bar")
        .test_support()
        .mx(deck::INSET + deck::BAR_INSET)
        .mb(-deck::BAR_TUCK)
        .h(deck::BAR)
        .pt(deck::BAR_TOP)
        .pb(deck::BAR_TUCK)
        .rounded_t(deck::BAR_RADIUS)
        .bg(palette.surface.sidebar.background)
        .shadow(shadow::deck_back(palette.dark))
        .occlude()
        .child(bar)
        .into_any_element()
}

/// A stable key for a card's element ids.
fn card_key(card: &Card) -> String {
    match card {
        Card::Decision(crate::thread::questions::DecisionId::Permission(id)) => {
            format!("permission-{}", id.0)
        }
        Card::Decision(crate::thread::questions::DecisionId::Question(id)) => {
            format!("question-{}", id.0)
        }
        Card::Shelf(shelf) => format!("shelf-{shelf:?}"),
    }
}

/// The placement `share` of the way from `rest` to `raised`.
fn mix(rest: Placement, raised: Placement, share: f32) -> Placement {
    let share = share.clamp(0., 1.);
    Placement {
        lift: rest.lift + (raised.lift - rest.lift) * share,
        inset: rest.inset + (raised.inset - rest.inset) * share,
        opacity: rest.opacity + (raised.opacity - rest.opacity) * share,
        peek: if share > 0.5 { raised.peek } else { rest.peek },
    }
}
