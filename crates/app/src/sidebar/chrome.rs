//! The sidebar's footer (Settings) and the list's view and appearance menu.

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Selectable as _, h_flex, v_flex};
use gpui_kit::*;

use super::{WorkspaceView, tool, tool_face};
use crate::preferences::{Appearance, Change, Grouping, Sort};
use crate::surface::press;
use crate::surface::texture_button::{self, glyph, label};
use crate::surface::{EtchedSeparator, KeyCap};
use crate::theme;
use crate::theme::scale::{control, sidebar_top, space, typography};

impl WorkspaceView {
    /// The footer holds one thing: Settings, with its shortcut.
    pub(super) fn sidebar_footer(&self, _window: &Window, cx: &Context<Self>) -> Div {
        let palette = theme::tokens::Palette::of(cx);
        let settings = texture_button::clear(Button::new("open-settings"), cx)
            .w_full()
            .h(control::BUTTON_SM)
            .px(space::SM)
            .rounded(sidebar_top::FOOTER_RADIUS)
            .accessibility_label("Settings")
            .tooltip("Settings and harnesses · ⌘,")
            .selected(self.shell.settings_open())
            .child(
                h_flex()
                    .w_full()
                    .gap(sidebar_top::CONTENT_GAP)
                    .text_size(typography::CONTROL.size)
                    .font_weight(FontWeight::MEDIUM)
                    .child(press::inked(glyph(
                        "icons/sliders-horizontal.svg",
                        palette.text.muted,
                    )))
                    .child(label("Settings").flex_1())
                    .child(KeyCap::new("⌘,")),
            )
            .on_click(cx.listener(|this, _, _, cx| this.open_settings_modal(cx)));
        let settings = texture_button::quiet_button(
            "open-settings",
            settings,
            sidebar_top::FOOTER_RADIUS,
            self.shell.settings_open(),
            cx,
        );
        v_flex().w_full().flex_none().child(EtchedSeparator).child(
            h_flex()
                .h(control::SIDEBAR_FOOTER)
                .flex_none()
                .px(sidebar_top::FOOTER_PAD)
                .child(settings),
        )
    }

    pub(super) fn sidebar_settings(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let prefs = &self.shell.preferences.value;
        let (grouping, sort, appearance, width) = (
            prefs.grouping,
            prefs.sort,
            prefs.appearance,
            prefs.sidebar_width,
        );
        let menu = tool(
            "sidebar-settings",
            "List view and appearance",
            "icons/list-filter.svg",
            cx,
        )
        .dropdown_menu(move |menu, _, _| {
            menu.label("Group threads")
                .item(setting(
                    "By working folder",
                    grouping == Grouping::Folder,
                    Change::Grouping(Grouping::Folder),
                    &view,
                ))
                .item(setting(
                    "One list",
                    grouping == Grouping::Flat,
                    Change::Grouping(Grouping::Flat),
                    &view,
                ))
                .separator()
                .label("Sort threads")
                .item(setting(
                    "Recent activity",
                    sort == Sort::Activity,
                    Change::Sort(Sort::Activity),
                    &view,
                ))
                .item(setting(
                    "Creation time",
                    sort == Sort::Created,
                    Change::Sort(Sort::Created),
                    &view,
                ))
                .separator()
                .label("Appearance")
                .item(setting(
                    "System",
                    appearance == Appearance::System,
                    Change::Appearance(Appearance::System),
                    &view,
                ))
                .item(setting(
                    "Light",
                    appearance == Appearance::Light,
                    Change::Appearance(Appearance::Light),
                    &view,
                ))
                .item(setting(
                    "Dark",
                    appearance == Appearance::Dark,
                    Change::Appearance(Appearance::Dark),
                    &view,
                ))
                .separator()
                .label("Sidebar width")
                .item(setting(
                    "Compact",
                    width == Some(theme::SIDEBAR_COMPACT),
                    Change::SidebarWidth(theme::SIDEBAR_COMPACT),
                    &view,
                ))
                .item(setting(
                    "Wide",
                    width == Some(theme::SIDEBAR_WIDE),
                    Change::SidebarWidth(theme::SIDEBAR_WIDE),
                    &view,
                ))
        })
        .on_open_change(cx.listener(|this, open, _, _| {
            this.menu_changed(crate::view::thread_setup::Menu::Sidebar, *open);
        }));
        tool_face("sidebar-settings", menu, false, cx)
    }
}

fn setting(
    label: &'static str,
    checked: bool,
    change: Change,
    view: &WeakEntity<WorkspaceView>,
) -> PopupMenuItem {
    let view = view.clone();
    PopupMenuItem::new(label)
        .checked(checked)
        .on_click(move |_, window, cx| {
            let _ = view.update(cx, |this, cx| {
                this.change_preference(change.clone(), window, cx);
            });
        })
}
