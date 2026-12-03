//! The sidebar's top: the raised New thread button and the recessed search
//! well, then the list's own line with what it shows and its page controls
//! (Needs you, Archive, Add working folder, the list's view menu).

use gpui_kit::component::button::Button;
use gpui_kit::component::{Selectable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Page, WorkspaceView, tool, tool_button};
use crate::preferences::Grouping;
use crate::surface::KeyCap;
use crate::surface::press::{self, Face, Look, Press, looks};
use crate::surface::texture_button::{
    self, Dress, Scale, Tone, glyph, label, small_glyph, texture,
};
use crate::theme::motion;
use crate::theme::scale::{control, icon, sidebar_top, space, typography};
use crate::theme::tokens::{Palette, shadow};

/// What the list's line calls its content: working folders read as
/// projects, a flat list as threads.
fn list_title(archived: bool, grouping: Grouping) -> &'static str {
    match (archived, grouping) {
        (true, _) => "Archived threads",
        (false, Grouping::Folder) => "Projects",
        (false, Grouping::Flat) => "Threads",
    }
}

impl WorkspaceView {
    /// New thread and the search well, above the list's seam.
    pub(super) fn sidebar_top(&self, cx: &Context<Self>) -> Div {
        let palette = Palette::of(cx);
        let new_thread = texture(Button::new("new-thread"), Tone::Raised, Scale::Wide, cx)
            .w_full()
            .track_focus(&self.new_thread_focus)
            .accessibility_label("New thread")
            .tooltip("New thread · ⌘N")
            .selected(self.new_thread.draft.is_some())
            .child(
                h_flex()
                    .w_full()
                    .gap(sidebar_top::CONTENT_GAP)
                    .child(small_glyph("icons/plus.svg", palette.text.primary))
                    .child(label("New thread").flex_1())
                    .child(KeyCap::new("⌘N")),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_new_thread(None, window, cx);
            }));
        let new_thread = texture_button::press(
            "new-thread",
            new_thread,
            Dress::new(Tone::Raised, Scale::Wide),
            cx,
        );
        let search = Button::new("sidebar-search")
            .w_full()
            .h(sidebar_top::SEARCH)
            .pl(sidebar_top::SEARCH_PAD_LEFT)
            .pr(sidebar_top::SEARCH_PAD_RIGHT)
            .accessibility_label("Search threads")
            .tooltip("Search threads · ⌘K")
            .child(
                h_flex()
                    .w_full()
                    .gap(sidebar_top::SEARCH_GAP)
                    .text_size(typography::CONTROL.size)
                    .font_weight(FontWeight::NORMAL)
                    .child(small_glyph("icons/search.svg", palette.text.muted))
                    .child(label("Search threads…").flex_1()),
            )
            .on_click(cx.listener(|this, _, window, cx| this.open_switcher(window, cx)));
        // The milled well keeps its face under the pointer, as the
        // prototype's search well does, and sinks a little when pressed.
        let well = looks::held(
            palette.surface.sunken.background,
            shadow::sunken(palette.dark),
            palette.text.muted,
        );
        let search = texture_button::adopt_look(
            "sidebar-search",
            search,
            well,
            motion::ROW,
            sidebar_top::SEARCH_RADIUS,
            cx,
        );
        v_flex()
            .flex_none()
            .pt(sidebar_top::PAD_TOP)
            .pb(sidebar_top::PAD_BOTTOM)
            .px(sidebar_top::PAD_X)
            .gap(sidebar_top::GAP)
            .child(new_thread)
            .child(search)
    }

    /// The list's own line: its name and Add working folder at rest, as
    /// the design draws it. Needs you joins while a request waits (its mark
    /// and count, never colour alone). Archive and the view menu hold their
    /// place and show while the pointer is over the line, keyboard focus is
    /// inside it, or the archive is open, so nothing shifts when they do;
    /// they stay in the tab order the whole time.
    pub(super) fn list_header(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let archived = self.shell.page == Page::Archived;
        let title = list_title(archived, self.shell.preferences.value.grouping);
        let revealed = archived || self.shell.header_focus.contains_focused(window, cx);
        let waiting = self.shell.attention_count > 0 || self.shell.page == Page::Attention;
        // The tools fade in with the line's hover and stay reachable by
        // keyboard while transparent.
        let hidden = |tool: Div| press::follow(tool, |tool, lit| tool.opacity(lit.progress.shown));
        let line = h_flex()
            .id("list-header")
            .track_focus(&self.shell.header_focus)
            .h(control::LIST_ROW)
            .flex_none()
            .pl(sidebar_top::HEADER_PAD_LEFT)
            .pr(sidebar_top::HEADER_PAD_RIGHT)
            .pt(sidebar_top::HEADER_PAD_TOP)
            .pb(sidebar_top::HEADER_PAD_BOTTOM)
            .gap(space::XXS)
            .text_size(typography::MICRO.size)
            .line_height(typography::MICRO.line_height)
            .text_color(palette.text.muted)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .child(title),
            )
            .child(div().flex_1())
            .when(waiting, |row| row.child(self.needs_you_button(cx)))
            .child(hidden(
                div().flex_none().child(tool_button(
                    "archived-threads",
                    tool(
                        "archived-threads",
                        if archived {
                            "Back to all threads"
                        } else {
                            "Archive · ⌘⇧E archives the open thread"
                        },
                        "icons/archive.svg",
                        cx,
                    )
                    .accessibility_label(if archived { "All threads" } else { "Archive" })
                    .selected(archived)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let page = if this.shell.page == Page::Archived {
                            Page::Threads
                        } else {
                            Page::Archived
                        };
                        this.open_page(page, window, cx);
                    })),
                    archived,
                    cx,
                )),
            ))
            .child(hidden(div().flex_none().child(self.sidebar_settings(cx))))
            .when(!archived, |row| {
                row.child(tool_button(
                    "add-working-folder",
                    tool(
                        "add-working-folder",
                        "Add working folder · ⌘O",
                        "icons/folder-plus.svg",
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_dir_picker(window, cx);
                    })),
                    false,
                    cx,
                ))
            });
        // The line paints nothing; it only tells its tools the pointer is
        // over it.
        Press::new(
            "list-header-hover",
            line,
            Look::held(Face::clear(), 1.),
            motion::ROW,
        )
        .held(revealed)
    }

    /// Needs you while something waits: the attention mark and the count.
    fn needs_you_button(&self, cx: &Context<Self>) -> Press<Button> {
        let attention = self.shell.attention_count;
        let palette = Palette::of(cx);
        let color = if attention > 0 {
            palette.state.attention.foreground
        } else {
            palette.text.muted
        };
        let button = texture_button::clear(Button::new("needs-you"), cx)
            .flex_none()
            .h(control::MIN_HIT_AREA)
            .min_w(control::MIN_HIT_AREA)
            .px(space::XS)
            .rounded(crate::theme::scale::radius::SM)
            .selected(self.shell.page == Page::Attention)
            .tooltip("Needs you · requests from every thread · ⌘⇧J opens the next")
            .accessibility_label(if attention > 0 {
                format!("Needs you, {attention} waiting")
            } else {
                "Needs you, nothing waiting".into()
            })
            .text_color(color)
            .child(if attention > 0 {
                h_flex()
                    .gap(space::XS)
                    .text_size(typography::CONTROL.size)
                    .child(glyph("icons/circle-alert.svg", color).size(icon::SM))
                    .child(label(crate::thread_index::count(attention)))
            } else {
                // Open while nothing waits: the quiet inbox, the way back.
                h_flex().child(glyph("icons/inbox.svg", color).size(icon::SM))
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_page(Page::Attention, window, cx);
            }));
        // Its words keep the attention colour; only the face fades.
        texture_button::keyboard_ring(texture_button::quiet(
            "needs-you",
            button,
            crate::theme::scale::radius::SM,
            self.shell.page == Page::Attention,
            cx,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Grouping, list_title};

    #[test]
    fn the_list_is_named_after_what_it_groups_by() {
        let cases = [
            (false, Grouping::Folder, "Projects"),
            (false, Grouping::Flat, "Threads"),
            (true, Grouping::Folder, "Archived threads"),
            (true, Grouping::Flat, "Archived threads"),
        ];
        for (archived, grouping, title) in cases {
            assert_eq!(list_title(archived, grouping), title);
        }
    }
}
