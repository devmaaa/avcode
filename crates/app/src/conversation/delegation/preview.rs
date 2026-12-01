use avcode_events::Harness;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, v_flex};
use gpui_kit::*;

use crate::theme::scale::{space, typography};
use crate::theme::tokens::Palette;

pub(crate) fn harness_label(harness: Harness) -> &'static str {
    match harness {
        Harness::ClaudeCode => "Claude Code",
        Harness::Codex => "Codex",
        Harness::Antigravity => "Antigravity",
        Harness::Unknown => "Unknown harness",
    }
}

pub(crate) fn folded_text(
    text: &str,
    label: &'static str,
    expanded: bool,
    disclosure: Button,
    cx: &App,
) -> Div {
    let preview = text.lines().take(2).collect::<Vec<_>>().join("\n");
    let end = preview.floor_char_boundary(120);
    let fold = preview.len() < text.len() || end < preview.len();
    let visible = if expanded || !fold {
        text.to_owned()
    } else {
        format!("{}…", preview[..end].trim_end())
    };
    v_flex()
        .min_w_0()
        .items_start()
        .gap(space::XXS)
        .child(
            div()
                .text_size(typography::SMALL.size)
                .line_height(typography::SMALL.line_height)
                .text_color(Palette::of(cx).text.secondary)
                .whitespace_normal()
                .child(visible),
        )
        .children(fold.then(|| {
            disclosure
                .ghost()
                .small()
                .ml(-space::SM)
                .text_color(Palette::of(cx).text.link)
                .aria_expanded(expanded)
                .label(if expanded {
                    format!("Show less {label}")
                } else {
                    format!("Show more {label}")
                })
        }))
}
