//! The one empty state: what this place is for, in a title and one
//! sentence, then the next action with its shortcut. Calm and small, no
//! illustration; it sits where the content will be.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::KeyCap;
use crate::theme::scale::{column, control, space, typography};
use crate::theme::tokens::Palette;

/// Widest an empty state's sentence grows, so it reads as one short line
/// or two (360px).
const MEASURE: Pixels = px(360.);

/// An empty place: a title, a sentence on what will appear here, then
/// actions and quiet shortcut hints.
#[derive(IntoElement)]
pub(crate) struct EmptyState {
    title: SharedString,
    detail: Option<SharedString>,
    actions: Vec<AnyElement>,
    hints: Vec<(SharedString, SharedString)>,
    compact: bool,
}

impl EmptyState {
    #[must_use]
    pub(crate) fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            detail: None,
            actions: Vec::new(),
            hints: Vec::new(),
            compact: false,
        }
    }

    /// The one sentence on what this place is for.
    #[must_use]
    pub(crate) fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// A button; the first one is the next action.
    #[must_use]
    pub(crate) fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    /// A quiet hint: a shortcut cap and what it does.
    #[must_use]
    pub(crate) fn hint(
        mut self,
        keys: impl Into<SharedString>,
        does: impl Into<SharedString>,
    ) -> Self {
        self.hints.push((keys.into(), does.into()));
        self
    }

    /// Left-aligned and smaller, for a list or a panel rather than a page.
    #[must_use]
    pub(crate) fn compact(mut self) -> Self {
        self.compact = true;
        self
    }
}

/// One quiet hint line: the cap, then what it does.
fn hint(keys: impl Into<SharedString>, does: impl Into<SharedString>, cx: &App) -> Div {
    h_flex()
        .gap(space::XS)
        .min_h(control::KEY_CAP)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child(KeyCap::new(keys))
        .child(does.into())
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let title = if self.compact {
            typography::LABEL
        } else {
            typography::HEADING
        };
        v_flex()
            .id("empty-state")
            .test_support()
            .role(Role::Group)
            .aria_label(self.title.clone())
            .max_w(MEASURE)
            .gap(space::XS)
            .when(!self.compact, |state| {
                state.items_center().text_align(TextAlign::Center)
            })
            .child(
                div()
                    .text_size(title.size)
                    .line_height(title.line_height)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text.primary)
                    .child(self.title),
            )
            .children(self.detail.map(|detail| {
                div()
                    .text_size(if self.compact {
                        typography::SMALL.size
                    } else {
                        typography::LABEL.size
                    })
                    .line_height(if self.compact {
                        typography::SMALL.line_height
                    } else {
                        typography::LABEL.line_height
                    })
                    .text_color(palette.text.muted)
                    .whitespace_normal()
                    .child(detail)
            }))
            .when(!self.actions.is_empty(), |state| {
                state.child(
                    h_flex()
                        .pt(column::CARD_INSET)
                        .gap(space::SM)
                        .flex_wrap()
                        .when(!self.compact, |row| row.justify_center())
                        .children(self.actions),
                )
            })
            .when(!self.hints.is_empty(), |state| {
                state.child(
                    v_flex()
                        .pt(space::XS)
                        .gap(space::XS)
                        .when(!self.compact, |hints| hints.items_center())
                        .children(
                            self.hints
                                .into_iter()
                                .map(|(keys, does)| hint(keys, does, cx)),
                        ),
                )
            })
    }
}
