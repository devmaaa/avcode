//! A tool call's terminal output: a sunken well nested in the tool card,
//! showing the useful end first.

use avcode_events::ToolCallContent;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::contained_scroll;
use crate::markdown;
use crate::surface::TextureCard;
use crate::theme::scale::{column, space, typography};
use crate::theme::tokens::Palette;

const PREVIEW_LINES: usize = 3;

pub(super) fn render(
    index: usize,
    output: &str,
    exit_code: Option<i64>,
    window: &mut Window,
    cx: &mut App,
) -> TextureCard {
    let full = window.use_keyed_state(("terminal-full", index), cx, |_, _| false);
    let show_all = *full.read(cx);
    let output = SharedString::from(markdown::terminal::visible(output));
    let (count, preview) = tail(&output, PREVIEW_LINES);
    let copy = output.clone();
    let palette = Palette::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let well = palette.surface.sunken.background;
    let text = markdown::literal(
        ("terminal-output", index),
        if show_all { &output } else { preview },
        well.into(),
        cx,
    );
    let area = div()
        .id(("terminal-scroll", index))
        .max_h(column::OUTPUT_MAX)
        .overflow_scroll()
        .px(space::SM)
        .pb(space::SM)
        .font_family(mono)
        .text_size(typography::CODE.size)
        .line_height(typography::CODE.line_height);
    let area = contained_scroll::contain(area, ("terminal-scroll-handle", index), text, window, cx);
    TextureCard::sunken()
        .rounded(column::WELL_RADIUS)
        .flat()
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .pl(space::SM)
                .pr(space::XXS)
                .py(space::XXS)
                .gap(space::XS)
                .child(
                    div()
                        .flex_1()
                        .text_size(typography::SMALL.size)
                        .line_height(typography::SMALL.line_height)
                        .text_color(palette.text.muted)
                        .child(if count > PREVIEW_LINES && !show_all {
                            format!("Last {PREVIEW_LINES} of {count} lines")
                        } else {
                            format!("Output · {count} lines")
                        }),
                )
                .children(exit_code.map(|code| {
                    div()
                        .text_size(typography::SMALL.size)
                        .text_color(palette.text.secondary)
                        .child(exit_label(code))
                }))
                .when(count > PREVIEW_LINES, |header| {
                    header.child(
                        Button::new(("full-output", index))
                            .ghost()
                            .small()
                            .aria_expanded(show_all)
                            .label(if show_all { "Show tail" } else { "Full output" })
                            .on_click(move |_, window, cx| {
                                full.update(cx, |full, _| *full = !*full);
                                window.refresh();
                            }),
                    )
                })
                .child(
                    Button::new(("copy-output", index))
                        .ghost()
                        .small()
                        .label("Copy output")
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                        }),
                ),
        )
        .child(area)
}

pub(crate) fn exit_label(code: i64) -> String {
    format!("Exit code {code}")
}

pub(crate) fn reported_exit(content: &[ToolCallContent]) -> Option<(usize, i64)> {
    content
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, item)| match item {
            ToolCallContent::Terminal {
                exit_code: Some(code),
                ..
            } => Some((index, *code)),
            _ => None,
        })
}

pub(crate) fn legacy_exit(text: &str, code: i64) -> bool {
    let text = text.trim();
    text == exit_label(code)
        || text == format!("Exit code: {code}")
        || text == format!("Exit status {code}")
}

fn tail(output: &str, limit: usize) -> (usize, &str) {
    let count = output.lines().count();
    let text = output.trim_end_matches('\n');
    let start = text
        .rmatch_indices('\n')
        .nth(limit.saturating_sub(1))
        .map_or(0, |(index, _)| index + 1);
    (count, &text[start..])
}

#[cfg(test)]
mod tests {
    use super::tail;

    #[test]
    fn terminal_output_starts_with_the_useful_end() {
        assert_eq!(tail("one\ntwo\n\nlast\n", 2), (4, "\nlast"));
        assert_eq!(tail("single", 6), (1, "single"));
        assert_eq!(tail("", 6), (0, ""));
    }
}
