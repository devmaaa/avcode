//! Quiet chrome icon button with accessible hit area, optical centering and full states.
//!
//! Use [`IconButton`] for toolbar toggles, navigation arrows, panel buttons and
//! inline row actions. Uses a single monochrome SVG recolored per state.

use std::fmt;
use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::press::{self, Face, Forced, Look, Press, looks};
use crate::theme::motion;
use crate::theme::scale::{border, control, icon, radius};
use crate::theme::tokens::Palette;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Visual interaction state preview override, useful for design galleries and tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IconButtonState {
    Default,
    Hover,
    Pressed,
    Selected,
    Focused,
    Disabled,
}

/// A quiet square icon button: no fill at rest, a soft fill fading in under
/// the pointer, the selected fill when it is a toggle that is on, and the
/// prototype's press (the face sinks, the inset shadow) from
/// [`press::Press`]. Use it for the title row,
/// card headers and row actions; use the component library's `Button` for
/// labelled actions such as Send or Allow.
///
/// The hit area is 28 points (24 with [`IconButton::compact`]), the label is
/// both the accessible name and the tooltip, and a press never starts a window
/// drag. A tab stop is opt-in for controls that are part of a keyboard flow.
#[derive(IntoElement)]
pub(crate) struct IconButton {
    id: ElementId,
    icon_path: &'static str,
    label: SharedString,
    size: Pixels,
    icon_size: Pixels,
    selected: bool,
    disabled: bool,
    aria_expanded: Option<bool>,
    preview_state: Option<IconButtonState>,
    keyboard_focus: bool,
    on_click: Option<ClickHandler>,
}

impl fmt::Debug for IconButton {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IconButton")
            .field("id", &self.id)
            .field("icon_path", &self.icon_path)
            .field("label", &self.label)
            .field("selected", &self.selected)
            .field("disabled", &self.disabled)
            .finish()
    }
}

impl IconButton {
    /// Create a standard `28x28px` quiet icon button with an accessible name.
    #[must_use]
    pub(crate) fn new(
        id: impl Into<ElementId>,
        icon_path: &'static str,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            icon_path,
            label: label.into(),
            size: control::ICON_BUTTON,
            icon_size: icon::SM,
            selected: false,
            disabled: false,
            aria_expanded: None,
            preview_state: None,
            keyboard_focus: false,
            on_click: None,
        }
    }

    /// Compact `24x24px` hit area (the desktop floor) with a `14px` glyph.
    #[must_use]
    pub(crate) fn compact(mut self) -> Self {
        self.size = control::MIN_HIT_AREA;
        self.icon_size = icon::XS;
        self
    }

    #[must_use]
    pub(crate) fn keyboard_focus(mut self) -> Self {
        self.keyboard_focus = true;
        self
    }

    /// Mark the control as currently active/toggled (e.g. an open side panel).
    #[must_use]
    pub(crate) fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Mark the control as disabled (reduced contrast, no pointer hover or click).
    #[must_use]
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Tells assistive technology whether the panel or disclosure this button
    /// controls is open.
    #[must_use]
    pub(crate) fn expanded(mut self, expanded: bool) -> Self {
        self.aria_expanded = Some(expanded);
        self
    }

    /// Force a static visual state for gallery snapshots without mutating behavior.
    #[must_use]
    pub(crate) fn preview_state(mut self, state: IconButtonState) -> Self {
        self.preview_state = Some(state);
        if state == IconButtonState::Disabled {
            self.disabled = true;
        }
        self
    }

    /// Attach a click listener; ignored when [`Self::disabled`] is true.
    #[must_use]
    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let preview = self.preview_state;
        let disabled = self.disabled || preview == Some(IconButtonState::Disabled);
        let selected = self.selected || preview == Some(IconButtonState::Selected);
        let focus = (self.keyboard_focus && !disabled).then(|| {
            window
                .use_keyed_state((self.id.clone(), "icon-focus"), cx, |_, cx| {
                    cx.focus_handle().tab_stop(true)
                })
                .read(cx)
                .clone()
        });
        // A button that holds keyboard focus draws the focus ring; a
        // pointer click never leaves one behind.
        let focused = !disabled
            && (preview == Some(IconButtonState::Focused)
                || (window.last_input_was_keyboard()
                    && focus.as_ref().is_some_and(|focus| focus.is_focused(window))));
        let look = if disabled {
            Look::held(Face::clear().ink(palette.text.disabled), 1.)
        } else if selected {
            looks::chosen(palette)
        } else {
            looks::quiet(palette, palette.text.secondary)
        };
        let forced = match preview {
            Some(IconButtonState::Hover) => Some(Forced::Hover),
            Some(IconButtonState::Pressed) => Some(Forced::Pressed),
            _ => None,
        };
        let interactive = !disabled && preview.is_none();
        let tip = self.label.clone();
        // The glyph takes the face's ink as the hover fades in, since an svg
        // keeps its own colour rather than inheriting it.
        let glyph = press::inked(
            svg()
                .path(self.icon_path)
                .size(self.icon_size)
                .flex_none()
                .text_color(palette.text.secondary),
        );
        // Desktop convention: controls keep the arrow cursor.
        let control = div()
            .id(self.id.clone())
            .test_support()
            .role(Role::Button)
            .aria_label(self.label)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(self.size.max(control::MIN_HIT_AREA))
            .rounded(radius::SM)
            .when_some(focus, |el, focus| el.track_focus(&focus))
            .when_some(self.aria_expanded, |el, expanded| {
                el.aria_expanded(expanded)
            })
            .when(focused, |el| {
                el.border(border::EMPHASIS)
                    .border_color(palette.accent.focus_ring)
            })
            // A press on the button never starts a window drag in the title row.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .when_some(self.on_click.filter(|_| interactive), |el, handler| {
                el.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(glyph);
        Press::new(self.id, control, look, motion::CONTROL)
            .rounded(radius::SM)
            .disabled(disabled)
            .forced(forced)
    }
}
