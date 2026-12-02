use avcode_events::Harness;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, v_flex};
use gpui_kit::*;

use crate::surface::texture_button;
use crate::theme::scale::{radius, space, typography};
use crate::theme::tokens::Palette;

pub(crate) fn harness_label(harness: Harness) -> &'static str {
    match harness {
        Harness::ClaudeCode => "Claude Code",
        Harness::Codex => "Codex",
        Harness::Antigravity => "Antigravity",
        Harness::Unknown => "Unknown harness",
    }
}

const PREVIEW_BYTES: usize = 120;

/// Whether `folded_text` folds part of the text away until it is opened.
pub(crate) fn folds(text: &str) -> bool {
    let preview = text.lines().take(2).collect::<Vec<_>>().join("\n");
    preview.len() < text.len() || preview.floor_char_boundary(PREVIEW_BYTES) < preview.len()
}

pub(crate) fn folded_text(
    text: &str,
    label: &'static str,
    expanded: bool,
    disclosure: (ElementId, Button),
    cx: &App,
) -> Div {
    let (id, disclosure) = disclosure;
    let preview = text.lines().take(2).collect::<Vec<_>>().join("\n");
    let end = preview.floor_char_boundary(PREVIEW_BYTES);
    let fold = folds(text);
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
            let button = disclosure
                .small()
                .ml(-space::SM)
                .aria_expanded(expanded)
                .label(if expanded {
                    format!("Show less {label}")
                } else {
                    format!("Show more {label}")
                });
            texture_button::link(id, button, radius::SM, cx)
        }))
}
