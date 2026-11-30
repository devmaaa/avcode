//! The sidebar's always-visible actions and local preferences menu.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Selectable as _, Sizable as _, h_flex};
use gpui_kit::*;

use super::{Page, WorkspaceView, tool};
use crate::preferences::{Appearance, Change, Grouping, Sort};
use crate::surface::StatusPill;
use crate::theme;
use crate::theme::scale::{border, control, space};
use crate::theme::tokens::{Palette, StateKind};

impl WorkspaceView {
    pub(super) fn sidebar_footer(&self, window: &Window, cx: &Context<Self>) -> Div {
        let palette = Palette::of(cx);
        let attention = self.shell.attention_count;
        let on_attention = self.shell.page == Page::Attention;
        let needs_you = Button::new("needs-you")
            .ghost()
            .small()
            .selected(on_attention)
            .tooltip("Requests from every thread · ⌘⇧J opens the next")
            .accessibility_label(if attention > 0 {
                format!("Needs you, {attention} waiting")
            } else {
                "Needs you, nothing waiting".into()
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_page(Page::Attention, window, cx);
            }));
        // The pill carries the mark, the word and the count together, and
        // only while something waits; otherwise the page link stays quiet.
        let needs_you = if attention > 0 {
            needs_you.p_0().child(
                StatusPill::new(StateKind::Attention, format!("Needs you {attention}"))
                    .icon("icons/circle-alert.svg"),
            )
        } else {
            needs_you.label("Needs you")
        };
        h_flex()
            .h(control::SIDEBAR_FOOTER)
            .flex_none()
            .px(space::SM)
            .gap(space::XS)
            .border_t(border::hairline(window.scale_factor()))
            .border_color(palette.surface.divider)
            .child(needs_you)
            .child(
                Button::new("archived-threads")
                    .ghost()
                    .small()
                    .label(if self.shell.page == Page::Archived {
                        "All threads"
                    } else {
                        "Archive"
                    })
                    .tooltip(if self.shell.page == Page::Archived {
                        "Back to all threads"
                    } else {
                        "Archived threads · ⌘⇧E archives the open thread"
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        let page = if this.shell.page == Page::Archived {
                            Page::Threads
                        } else {
                            Page::Archived
                        };
                        this.open_page(page, window, cx);
                    })),
            )
            .child(div().flex_1())
            .child(self.sidebar_settings(cx))
    }

    fn sidebar_settings(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let prefs = &self.shell.preferences.value;
        let (grouping, sort, appearance, width) = (
            prefs.grouping,
            prefs.sort,
            prefs.appearance,
            prefs.sidebar_width,
        );
        tool(
            "sidebar-settings",
            "Sidebar settings",
            "icons/settings-2.svg",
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
        }))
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
