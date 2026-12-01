//! Quiet chrome icon button with accessible hit area, optical centering and full states.
//!
//! Use [`IconButton`] for toolbar toggles, navigation arrows, panel buttons and
//! inline row actions. Uses a single monochrome SVG recolored per state.

use std::fmt;
use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::scale::{border, control, icon, radius};
use crate::theme::tokens::Palette;

/// Group name that lets the glyph follow the button's hover.
const GROUP: &str = "icon-button";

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

/// A quiet square icon button: no fill at rest, a soft fill on hover and press,
/// the selected fill when it is a toggle that is on. Use it for the title row,
/// card headers and row actions; use the component library's `Button` for
/// labelled actions such as Send or Allow.
///
/// The hit area is 28 points (24 with [`IconButton::compact`]), the label is
/// both the accessible name and the tooltip, and a press never starts a window
/// drag. It is not yet a keyboard tab stop; [`IconButtonState::Focused`] shows
/// the ring a screen should draw when it makes one focusable.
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
    focus: Option<FocusHandle>,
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
            focus: None,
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

    /// Lets a screen move keyboard focus to this button, for example to
    /// return focus to the control that opened a form.
    #[must_use]
    pub(crate) fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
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

struct ButtonColors {
    fg: Rgba,
    bg: Option<Rgba>,
    border: Option<(Pixels, Rgba)>,
}

fn resolve_colors(
    palette: &Palette,
    hairline: Pixels,
    selected: bool,
    disabled: bool,
    preview: Option<IconButtonState>,
) -> ButtonColors {
    let state = preview.unwrap_or(if disabled {
        IconButtonState::Disabled
    } else if selected {
        IconButtonState::Selected
    } else {
        IconButtonState::Default
    });
    match state {
        IconButtonState::Default => ButtonColors {
            fg: palette.text.secondary,
            bg: None,
            border: None,
        },
        IconButtonState::Hover => ButtonColors {
            fg: palette.text.primary,
            bg: Some(palette.control.hover),
            border: None,
        },
        IconButtonState::Pressed => ButtonColors {
            fg: palette.text.primary,
            bg: Some(palette.control.active),
            border: None,
        },
        IconButtonState::Selected => ButtonColors {
            fg: palette.text.primary,
            bg: Some(palette.control.selected),
            border: Some((hairline, palette.control.selected_border)),
        },
        IconButtonState::Focused => ButtonColors {
            fg: palette.text.primary,
            bg: Some(palette.control.hover),
            border: Some((border::EMPHASIS, palette.accent.focus_ring)),
        },
        IconButtonState::Disabled => ButtonColors {
            fg: palette.text.disabled,
            bg: None,
            border: None,
        },
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let hairline = border::hairline(window.scale_factor());
        // A button that holds keyboard focus draws the focus ring.
        let focused = !self.disabled
            && self
                .focus
                .as_ref()
                .is_some_and(|focus| focus.is_focused(window));
        let resolved = resolve_colors(
            palette,
            hairline,
            self.selected,
            self.disabled,
            self.preview_state
                .or(focused.then_some(IconButtonState::Focused)),
        );
        let interactive = !self.disabled && self.preview_state.is_none();
        let primary = palette.text.primary;
        let hover = palette.control.hover;
        let active = palette.control.active;
        let tip = self.label.clone();
        // The glyph takes the hover colour through the group, since an svg
        // keeps its own colour rather than inheriting it.
        let glyph = svg()
            .path(self.icon_path)
            .size(self.icon_size)
            .flex_none()
            .text_color(resolved.fg)
            .when(interactive, |glyph| {
                glyph.group_hover(GROUP, move |style| style.text_color(primary))
            });
        // Desktop convention: controls keep the arrow cursor.
        div()
            .id(self.id)
            .test_support()
            .group(GROUP)
            .role(Role::Button)
            .aria_label(self.label)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(self.size.max(control::MIN_HIT_AREA))
            .rounded(radius::SM)
            .when_some(self.focus, |el, focus| el.track_focus(&focus))
            .when_some(self.aria_expanded, |el, expanded| {
                el.aria_expanded(expanded)
            })
            .when_some(resolved.bg, |el, bg| el.bg(bg))
            .when_some(resolved.border, |el, (width, color)| {
                el.border(width).border_color(color)
            })
            // A press on the button never starts a window drag in the title row.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .when(interactive, |el| {
                el.hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(active))
            })
            .when_some(self.on_click.filter(|_| interactive), |el, handler| {
                el.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(glyph)
    }
}
