use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::*;

use crate::conversation::search::Search;
use crate::surface::texture_button::{Tone, adopt};
use crate::theme::scale::{column, radius, space, typography};
use crate::view::WorkspaceView;

pub(crate) fn render(
    search: &Search,
    input: &Entity<InputState>,
    partial: bool,
    cx: &Context<WorkspaceView>,
) -> Option<impl IntoElement> {
    if !search.open {
        return None;
    }
    let colors = cx.theme();
    Some(
        h_flex()
            .id("thread-search")
            .test_support()
            .w_full()
            .max_w(column::WIDTH)
            .mx_auto()
            .px(column::GUTTER)
            .py(space::XS)
            .gap(space::XS)
            .child(
                Input::new(input)
                    .aria_label("Find in thread")
                    .small()
                    .min_w_0()
                    .flex_1(),
            )
            .child(
                div()
                    .text_size(typography::SMALL.size)
                    .text_color(colors.muted_foreground)
                    .child(if partial {
                        let count = search.count();
                        if count.is_empty() {
                            "Loaded history only".to_owned()
                        } else {
                            format!("{count} · Loaded history only")
                        }
                    } else {
                        search.count()
                    }),
            )
            .child(adopt(
                "search-prev",
                Button::new("search-prev")
                    .small()
                    .label("↑")
                    .accessibility_label("Previous match")
                    .on_click(cx.listener(|view, _, _, cx| view.step_search(true, cx))),
                Tone::Ghost,
                radius::SM,
                cx,
            ))
            .child(adopt(
                "search-next",
                Button::new("search-next")
                    .small()
                    .label("↓")
                    .accessibility_label("Next match")
                    .on_click(cx.listener(|view, _, _, cx| view.step_search(false, cx))),
                Tone::Ghost,
                radius::SM,
                cx,
            ))
            .child(adopt(
                "search-close",
                Button::new("search-close")
                    .small()
                    .label("×")
                    .accessibility_label("Close thread search")
                    .on_click(cx.listener(|view, _, window, cx| view.close_search(window, cx))),
                Tone::Ghost,
                radius::SM,
                cx,
            )),
    )
}
