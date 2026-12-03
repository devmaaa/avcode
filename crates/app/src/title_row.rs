//! The title row: one row at the top of the window instead of a separate title
//! bar.
//!
//! It holds, from the left, the space for the macOS traffic lights, the sidebar
//! toggle, the app mark and name, back and forward, the working folder and the
//! thread title, and at the right the thread actions and the panel toggles. The
//! empty parts drag the window, and a double click zooms or minimises it as the
//! system setting says. The decisions about widths and what to hide are pure
//! functions in [`layout`]; drawing is in `render` and `clusters`.

pub(crate) mod layout;

mod clusters;
mod crumb;
mod label;
mod render;

use std::fmt;
use std::rc::Rc;

use gpui_kit::*;

use crate::surface::IconButton;

pub(crate) use crumb::ParentCrumb;

pub(crate) type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Window options for a window that draws its own title row: the title bar is
/// transparent, the traffic lights sit centred in the row's height, and the
/// app owns dragging so a click on a button in the row is never delayed.
#[must_use]
pub(crate) fn window_options() -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("avcode".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(layout::TRAFFIC_LIGHT_X, layout::TRAFFIC_LIGHT_Y)),
        }),
        app_owns_titlebar_drag: true,
        ..Default::default()
    }
}

/// One icon button at the right of the title row: a thread action or a panel
/// toggle.
#[derive(Clone)]
pub(crate) struct RowAction {
    id: ElementId,
    icon: &'static str,
    label: SharedString,
    selected: bool,
    disabled: bool,
    expanded: Option<bool>,
    on_click: Option<ClickHandler>,
}

impl fmt::Debug for RowAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RowAction")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("selected", &self.selected)
            .field("disabled", &self.disabled)
            .finish_non_exhaustive()
    }
}

impl RowAction {
    /// An action with an icon path and an accessible label, also its tooltip.
    #[must_use]
    pub(crate) fn new(
        id: impl Into<ElementId>,
        icon: &'static str,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            selected: false,
            disabled: false,
            expanded: None,
            on_click: None,
        }
    }

    /// Shows the action as switched on, as a toggle for an open panel.
    #[must_use]
    pub(crate) fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    #[must_use]
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Tells assistive technology whether the panel this toggles is open.
    #[must_use]
    pub(crate) fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    #[must_use]
    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    fn into_button(self) -> IconButton {
        let button = IconButton::new(self.id, self.icon, self.label)
            .selected(self.selected)
            .disabled(self.disabled);
        let button = match self.expanded {
            Some(expanded) => button.expanded(expanded),
            None => button,
        };
        match self.on_click {
            Some(handler) => button.on_click(move |event, window, cx| handler(event, window, cx)),
            None => button,
        }
    }
}

/// The title row for the current window state. Build it in the window's
/// layout and mount it as the first child of the window's column.
#[derive(IntoElement)]
pub(crate) struct TitleRow {
    sidebar_visible: bool,
    sidebar_width: Pixels,
    working_directory: Option<String>,
    title: SharedString,
    parent: Option<ParentCrumb>,
    meta: Option<SharedString>,
    can_go_back: bool,
    can_go_forward: bool,
    on_toggle_sidebar: Option<ClickHandler>,
    on_back: Option<ClickHandler>,
    on_forward: Option<ClickHandler>,
    actions: Vec<RowAction>,
    panel_toggles: Vec<RowAction>,
}

impl fmt::Debug for TitleRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TitleRow")
            .field("sidebar_visible", &self.sidebar_visible)
            .field("title", &self.title)
            .field("actions", &self.actions.len())
            .field("panel_toggles", &self.panel_toggles.len())
            .finish_non_exhaustive()
    }
}

impl TitleRow {
    /// A row whose left segment is as wide as the sidebar below it, so the
    /// divider runs the full height of the window.
    #[must_use]
    pub(crate) fn new(sidebar_visible: bool, sidebar_width: Pixels, title: SharedString) -> Self {
        Self {
            sidebar_visible,
            sidebar_width,
            working_directory: None,
            title,
            parent: None,
            meta: None,
            can_go_back: false,
            can_go_forward: false,
            on_toggle_sidebar: None,
            on_back: None,
            on_forward: None,
            actions: Vec::new(),
            panel_toggles: Vec::new(),
        }
    }

    /// The thread's working folder; the row shows its last segment and the
    /// full path as a tooltip.
    #[must_use]
    pub(crate) fn working_directory(mut self, path: Option<String>) -> Self {
        self.working_directory = path;
        self
    }

    /// In a child thread, the way back up to its parent: the row shows
    /// `Parent / <child>` in place of the title and folder.
    #[must_use]
    pub(crate) fn parent(mut self, parent: Option<ParentCrumb>) -> Self {
        self.parent = parent;
        self
    }

    /// Quiet text before the actions, such as token usage, shown on wide
    /// windows only.
    #[must_use]
    pub(crate) fn meta(mut self, meta: Option<SharedString>) -> Self {
        self.meta = meta;
        self
    }

    /// Whether back and forward have somewhere to go; both start disabled.
    #[must_use]
    pub(crate) fn history(mut self, back: bool, forward: bool) -> Self {
        self.can_go_back = back;
        self.can_go_forward = forward;
        self
    }

    #[must_use]
    pub(crate) fn on_toggle_sidebar(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle_sidebar = Some(Rc::new(handler));
        self
    }

    #[must_use]
    pub(crate) fn on_back(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_back = Some(Rc::new(handler));
        self
    }

    #[must_use]
    pub(crate) fn on_forward(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_forward = Some(Rc::new(handler));
        self
    }

    /// A thread or navigation action (switcher, copy, new child). Actions hide
    /// before the panel toggles when the row runs out of room.
    #[must_use]
    pub(crate) fn action(mut self, action: RowAction) -> Self {
        self.actions.push(action);
        self
    }

    /// A toggle for a panel, at the far right of the row.
    #[must_use]
    pub(crate) fn panel_toggle(mut self, toggle: RowAction) -> Self {
        self.panel_toggles.push(toggle);
        self
    }
}
