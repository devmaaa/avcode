//! The harness shelf: Pinned and the harnesses as tabs along the top with
//! the filter, the models on the left and the Pip Meter for reasoning on
//! the right, a line for a choice waiting or refused, and the harness's
//! read-only state from discovery in the footer.

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::super::dock::harness_tab::{HarnessTab, ShelfTab};
use super::super::dock::meter::Meter;
use super::{ShelfView, close_button, model_row, reasoning};
use crate::surface::press::{self, Press, looks};
use crate::surface::texture_button;
use crate::surface::{Edge, EdgeOf as _, EtchedSeparator, scroll_area};
use crate::theme::motion;
use crate::theme::scale::{control, icon, overlay, radius, shelf, space, typography};
use crate::theme::tokens::{Palette, StateKind, shadow};
use crate::view::WorkspaceView;

pub(crate) struct HarnessShelf {
    pub(crate) tab: ShelfTab,
    pub(crate) tabs: Vec<TabState>,
    /// The filter field, while it shows.
    pub(crate) filter: Option<Entity<InputState>>,
    pub(crate) meter: Meter,
    pub(crate) reasoning_scroll: ScrollHandle,
    /// Whether a level on the meter can be chosen here.
    pub(crate) meter_enabled: bool,
    /// What the list says when it has no rows.
    pub(crate) empty: SharedString,
    pub(crate) notice: Option<Notice>,
    pub(crate) footer: ShelfFooter,
    /// The reasoning column's width for the dock (`dock::bar::reasoning_column`).
    pub(crate) column: Pixels,
    /// The dock is wide enough for the provider in the footer.
    pub(crate) roomy: bool,
    /// The dock is wide enough for key caps and the Pinned tab's word.
    pub(crate) keys: bool,
}

/// One tab, whether it can be chosen here, and whether its harness needs
/// the person (signed out, missing, update needed).
#[derive(Clone, Copy)]
pub(crate) struct TabState {
    pub(crate) tab: ShelfTab,
    pub(crate) enabled: bool,
    pub(crate) warn: bool,
}

/// A choice the harness has not confirmed, or one it refused, in words.
pub(crate) struct Notice {
    pub(crate) text: SharedString,
    pub(crate) refusal: bool,
}

/// The harness's state as discovery found it; avcode never changes it here.
pub(crate) struct ShelfFooter {
    pub(crate) name: SharedString,
    pub(crate) provider: &'static str,
    /// The harness's version, in monospace after its state.
    pub(crate) version: Option<SharedString>,
    pub(crate) status: SharedString,
    pub(crate) search_order_note: Option<SharedString>,
    pub(crate) state: StateKind,
    /// The harness's own setup page, while it is not ready.
    pub(crate) help: Option<&'static str>,
}

pub(super) fn render(
    view: &ShelfView<'_>,
    harness: &HarnessShelf,
    cx: &Context<WorkspaceView>,
) -> Vec<AnyElement> {
    let mut parts = vec![
        tabs(harness, cx).into_any_element(),
        EtchedSeparator.into_any_element(),
        h_flex()
            .h(control::SHELF_BODY)
            .items_start()
            .child(
                scroll_area(models(view, harness, cx), view.scroll, cx)
                    .flex_1()
                    .min_w_0()
                    .h_full(),
            )
            // The design's 2-point column between the two: its groove
            // collapses to nothing there, so only the gap shows.
            .child(div().flex_none().w(shelf::COLUMN_GAP).h_full())
            .child(reasoning::render(
                &reasoning::Column {
                    meter: &harness.meter,
                    width: harness.column,
                    enabled: harness.meter_enabled,
                    scroll: &harness.reasoning_scroll,
                },
                cx,
            ))
            .into_any_element(),
    ];
    let refusal = harness.notice.as_ref().filter(|notice| notice.refusal);
    if let Some(notice) = refusal {
        parts.push(EtchedSeparator.into_any_element());
        parts.push(notice_line(notice, cx).into_any_element());
    }
    // A choice that waits for the next turn takes the footer's status place
    // instead of a line of its own.
    let waiting = harness
        .notice
        .as_ref()
        .is_some_and(|notice| !notice.refusal);
    parts.push(EtchedSeparator.into_any_element());
    parts.push(footer(&harness.footer, (harness.roomy, waiting), cx).into_any_element());
    if let Some(note) = harness.footer.search_order_note.clone() {
        let palette = Palette::of(cx);
        parts.push(
            div()
                .id("harness-search-order")
                .test_support()
                .role(Role::Status)
                .px(shelf::FOOT_PAD)
                .pb(space::XS)
                .min_w_0()
                .bg(palette.surface.paper_soft)
                .text_size(typography::MICRO.size)
                .line_height(typography::MICRO.line_height)
                .text_color(palette.text.muted)
                .child(note)
                .into_any_element(),
        );
    }
    parts
}

/// The list: each row, with a group's heading above its first row. The
/// list's children are the rows and headings in order, so the keyboard
/// scrolls to a row by counting the headings before it.
fn models(
    view: &ShelfView<'_>,
    harness: &HarnessShelf,
    cx: &Context<WorkspaceView>,
) -> impl StatefulInteractiveElement + Styled + IntoElement + 'static {
    let palette = Palette::of(cx);
    let mut digit = 0;
    let mut children = Vec::new();
    for (index, row) in view.rows.iter().enumerate() {
        if let Some(section) = row.section {
            children.push(
                div()
                    .flex_none()
                    .px(shelf::ROW_X)
                    .pt(shelf::SECTION_TOP)
                    .pb(shelf::SECTION_BOTTOM)
                    .text_size(typography::MICRO.size)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text.muted)
                    .child(section)
                    .into_any_element(),
            );
        }
        let key = (row.enabled && harness.keys && digit < 9).then(|| {
            digit += 1;
            digit
        });
        children.push(model_row::render(
            row,
            &model_row::Place {
                index,
                highlighted: view.highlighted == Some(index),
                key,
            },
            cx,
        ));
    }
    v_flex()
        .id("harness-models")
        .test_support()
        .py(shelf::MODELS_Y)
        .px(shelf::MODELS_X)
        .gap(shelf::MODELS_GAP)
        .role(Role::ListBox)
        .aria_label("Models")
        .children(children)
        .when(view.rows.is_empty(), |list| {
            list.child(
                div()
                    .id("harness-models-empty")
                    .test_support()
                    .p(space::SM)
                    .text_color(palette.text.muted)
                    .child(harness.empty.clone()),
            )
        })
}

fn tabs(harness: &HarnessShelf, cx: &Context<WorkspaceView>) -> impl IntoElement {
    let palette = Palette::of(cx);
    h_flex()
        .id("harness-tabs")
        .h(shelf::BAR)
        .edge_of(Edge::Top, crate::theme::scale::deck::RADIUS)
        .pl(shelf::TABS_PAD_LEFT)
        .pr(shelf::TABS_PAD_RIGHT)
        .gap(shelf::TABS_GAP)
        .bg(palette.surface.sidebar.background)
        .role(Role::TabList)
        .aria_label("Harnesses")
        .children(
            harness
                .tabs
                .iter()
                .map(|state| tab_pill(*state, harness, cx)),
        )
        .child(div().flex_1())
        .children(
            harness
                .filter
                .as_ref()
                .map(|filter| filter_field(filter, cx)),
        )
        .child(close_button(cx))
}

fn tab_pill(
    state: TabState,
    harness: &HarnessShelf,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let palette = Palette::of(cx);
    let TabState { tab, enabled, warn } = state;
    let active = tab == harness.tab;
    let pinned = tab == ShelfTab::Pinned;
    let ink = if !enabled {
        palette.text.disabled
    } else if active {
        palette.text.primary
    } else {
        palette.text.muted
    };
    let pill = h_flex()
        .id(SharedString::from(format!("harness-tab-{}", tab.label())))
        .test_support()
        .role(Role::Tab)
        .aria_selected(active)
        .aria_label(if warn {
            format!("{}, needs you", tab.label())
        } else {
            tab.label().to_owned()
        })
        .flex_none()
        .h(shelf::TAB)
        .px(shelf::TAB_PAD)
        .gap(shelf::TAB_GAP)
        .rounded(shelf::TAB_RADIUS)
        .text_size(typography::CAPTION.size)
        .font_weight(FontWeight::MEDIUM)
        .text_color(ink)
        .when(active, |pill| pill.font_weight(FontWeight::SEMIBOLD))
        .when(pinned, |pill| {
            pill.child(press::inked(
                svg()
                    .path("icons/star.svg")
                    .size(icon::GLYPH)
                    .flex_none()
                    .text_color(ink),
            ))
        })
        .children(tab_mark(tab, palette))
        .when(!pinned || harness.keys, |pill| pill.child(tab.label()))
        .when(warn, |pill| {
            pill.child(
                svg()
                    .path("icons/circle-alert.svg")
                    .size(icon::GLYPH)
                    .text_color(palette.state.attention.mark),
            )
        })
        .when(enabled && !active, |pill| {
            pill.cursor_pointer()
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.show_shelf_tab(tab, window, cx);
                }))
        });
    // The active tab is the raised thumb (`.h-pill[data-active]`); the
    // others take the hover fill at once, as the prototype's do.
    let look = looks::listed(
        palette,
        active.then_some(palette.surface.window.background),
        if active {
            shadow::thumb(palette.dark)
        } else {
            Vec::new()
        },
        ink,
    );
    Press::new(
        SharedString::from(format!("harness-tab-face-{}", tab.label())),
        pill,
        look,
        motion::INSTANT,
    )
    .rounded(shelf::TAB_RADIUS)
    .disabled(!enabled || active)
    .inked()
}

fn tab_mark(tab: ShelfTab, palette: &Palette) -> Option<Svg> {
    use avcode_events::Harness;
    let harness = match tab {
        ShelfTab::Harness(HarnessTab::Claude) => Harness::ClaudeCode,
        ShelfTab::Harness(HarnessTab::Codex) => Harness::Codex,
        ShelfTab::Harness(HarnessTab::Antigravity) => Harness::Antigravity,
        ShelfTab::Harness(HarnessTab::Demos) | ShelfTab::Pinned => return None,
    };
    Some(crate::surface::harness_mark(harness, icon::GLYPH, palette))
}

/// The filter (`.top-search`): a search glyph and a borderless field.
fn filter_field(filter: &Entity<InputState>, cx: &Context<WorkspaceView>) -> impl IntoElement {
    let palette = Palette::of(cx);
    h_flex()
        .id("harness-filter")
        .test_support()
        .flex_shrink(1.)
        .h(crate::theme::scale::deck::FILTER_HEIGHT)
        .px(space::XS)
        .rounded(radius::SM)
        .bg(palette.surface.sunken.background)
        .shadow(shadow::sunken(palette.dark))
        .w(shelf::FILTER)
        .min_w(shelf::FILTER_MIN)
        .gap(shelf::TAB_GAP)
        .text_size(typography::CAPTION.size)
        .text_color(palette.text.primary)
        .child(
            svg()
                .path("icons/search.svg")
                .size(icon::GLYPH)
                .flex_none()
                .text_color(palette.text.muted),
        )
        .child(
            div().flex_1().min_w_0().child(
                Input::new(filter)
                    .appearance(false)
                    .xsmall()
                    .px_0()
                    .text_size(typography::CAPTION.size),
            ),
        )
}

fn notice_line(notice: &Notice, cx: &Context<WorkspaceView>) -> impl IntoElement {
    let palette = Palette::of(cx);
    h_flex()
        .id("harness-shelf-notice")
        .test_support()
        .role(Role::Status)
        .h(shelf::NOTICE)
        .px(shelf::FOOT_PAD)
        .gap(shelf::TAB_GAP)
        .bg(palette.surface.paper_soft)
        .text_size(typography::MICRO.size)
        .text_color(if notice.refusal {
            palette.text.secondary
        } else {
            palette.text.muted
        })
        .when(notice.refusal, |line| {
            line.child(
                svg()
                    .path("icons/circle-alert.svg")
                    .size(icon::GLYPH)
                    .flex_none()
                    .text_color(palette.state.attention.mark),
            )
        })
        .child(div().min_w_0().truncate().child(notice.text.clone()))
}

fn footer(
    footer: &ShelfFooter,
    (roomy, waiting): (bool, bool),
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let palette = Palette::of(cx);
    let status: SharedString = if waiting {
        "Applies with the next turn".into()
    } else {
        footer.status.clone()
    };
    let tone = palette.state.tone(footer.state);
    h_flex()
        .id("harness-shelf-status")
        .h(shelf::STATUS)
        .px(shelf::FOOT_PAD)
        .gap(shelf::TAB_GAP)
        .bg(palette.surface.paper_soft)
        .text_size(typography::MICRO.size)
        .role(Role::Status)
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight(550.))
                .text_color(palette.text.secondary)
                .child(footer.name.clone()),
        )
        .when(roomy, |row| {
            row.child(
                div()
                    .flex_none()
                    .text_color(palette.text.muted)
                    .child(format!("· {}", footer.provider)),
            )
        })
        .child(div().flex_1())
        .when(!waiting, |row| {
            row.child(
                div()
                    .flex_none()
                    .size(overlay::DOT)
                    .rounded(radius::PILL)
                    .bg(tone.mark),
            )
        })
        .child(
            div()
                .id(if waiting {
                    "harness-shelf-waiting"
                } else {
                    "harness-shelf-state"
                })
                .test_support()
                .min_w_0()
                .truncate()
                .text_color(palette.text.muted)
                .child(status),
        )
        .when_some(footer.version.clone().filter(|_| roomy), |row, version| {
            row.child(
                div()
                    .flex_none()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(palette.text.muted)
                    .child(version),
            )
        })
        .children(footer.help.map(|url| {
            let button = Button::new("harness-setup-help")
                .xsmall()
                .flex_none()
                .label("Setup help")
                .tooltip("Open the harness’s own setup instructions")
                .on_click(move |_, _, cx| cx.open_url(url));
            texture_button::link("harness-setup-help", button, radius::SM, cx)
        }))
}
