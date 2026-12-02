//! The line above an agent's reply (`.asst-meta`): who answered, in ink,
//! then the working folder, in the quiet colour. Hovered, it tells how long
//! the turn took, since a turn that ended well leaves no state line.

use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::super::{Reply, turn};
use crate::theme::scale::typography;
use crate::theme::tokens::Palette;
use crate::thread::turn_metadata::ReplyMetadata;

/// Space between the line and the reply (5px), and inside the line (7px).
pub(super) const GAP: Pixels = px(5.);
const INNER_GAP: Pixels = px(7.);

pub(super) fn meta(reply: &Reply, metadata: &ReplyMetadata, cx: &App) -> AnyElement {
    let palette = Palette::of(cx);
    let tooltip = metadata
        .duration_ms
        .map(|ms| SharedString::from(format!("Turn took {}", turn::elapsed_label(ms))));
    let who = metadata
        .model
        .as_deref()
        .map_or_else(|| reply.harness.clone(), |model| model.to_owned().into());
    let folder = metadata.working_directory.as_deref().map(|name| {
        let path = std::path::Path::new(name);
        SharedString::from(
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
        )
    });
    h_flex()
        .id("reply-meta")
        .test_support()
        .gap(INNER_GAP)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(palette.text.muted)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text.primary)
                .child(who),
        )
        .children(folder.map(|folder| h_flex().gap(INNER_GAP).child("·").child(folder)))
        .when_some(tooltip, |line, text| {
            line.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
        })
        .into_any_element()
}
