use gpui_kit::base::text::{CodeBlock, Link, SelectionFormat, TextView, TextViewStyle};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::conversation::file_target;
use crate::theme::scale::{column, radius, space, typography};
mod search_mark;
mod source;
pub(crate) mod terminal;
#[cfg(feature = "snapshots")]
pub(crate) use search_mark::inspect as snapshot_states;

pub(crate) fn view(id: impl Into<ElementId>, text: &str, root: Option<&str>, cx: &App) -> TextView {
    decorate(TextView::markdown(id, text), false, None, root, true, cx)
}

#[derive(Clone, Copy)]
pub(crate) struct Message<'a> {
    pub(crate) text: &'a str,
    pub(crate) opening: &'a str,
    pub(crate) user: bool,
    pub(crate) streaming: bool,
    pub(crate) hit: Option<(usize, &'a str)>,
    pub(crate) root: Option<&'a str>,
}

pub(crate) fn message(message: Message<'_>, window: &mut Window, cx: &mut App) -> Div {
    let id = if message.user {
        "user-message"
    } else {
        "answer"
    };
    let preview = source::preview(message.text);
    let text = if message.user {
        source::user(preview.text)
    } else if !message.opening.is_empty() {
        std::borrow::Cow::Owned(format!("{}{}", message.opening, preview.text))
    } else {
        std::borrow::Cow::Borrowed(preview.text)
    };
    let document = source::needs_document(&text);
    let view = if message.hit.is_some() || document {
        search_mark::view(&text, message.hit, document, window, cx)
    } else {
        TextView::markdown(id, text.as_ref())
    };
    let wrap = window.use_keyed_state("wrap-answer", cx, |_, _| true);
    v_flex()
        .min_w_0()
        .child(decorate(
            view,
            message.streaming && !preview.shortened,
            Some(wrap),
            message.root,
            !preview.shortened && message.opening.is_empty(),
            cx,
        ))
        .when(preview.shortened, |body| {
            body.child(
                div()
                    .text_size(typography::SMALL.size)
                    .text_color(cx.theme().muted_foreground)
                    .child("Showing the beginning. Copy message for the full text."),
            )
        })
}

fn decorate(
    view: TextView,
    streaming: bool,
    wrap: Option<Entity<bool>>,
    root: Option<&str>,
    copy_code: bool,
    cx: &App,
) -> TextView {
    let colors = cx.theme();
    let wrapped = wrap.as_ref().is_none_or(|state| *state.read(cx));
    let mut code = StyleRefinement::default()
        .pt(if copy_code {
            column::CODE_HEADER
        } else {
            space::XS
        })
        .rounded(radius::MD);
    if !wrapped {
        code = code.whitespace_nowrap();
        code.overflow.x = Some(Overflow::Scroll);
    }
    if !streaming {
        code = code.max_h(column::OUTPUT_MAX);
        code.overflow.y = Some(Overflow::Scroll);
    }
    let style = TextViewStyle::default()
        .with_dark(colors.mode.is_dark())
        .with_foreground(colors.foreground)
        .with_muted_foreground(colors.muted_foreground)
        .with_link(colors.link)
        .with_selection(colors.selection)
        .with_code_background(colors.muted)
        .with_border(colors.border)
        .with_inline_code(HighlightStyle {
            color: Some(colors.foreground),
            background_color: Some(colors.secondary),
            ..HighlightStyle::default()
        })
        .with_inline_code_style(StyleRefinement::default().bg(colors.secondary))
        .with_code_block(code);
    let root = root.map(str::to_owned);
    let link_root = root.clone();
    let view = view
        .w_full()
        .style(style)
        .selectable(true)
        .selection_format(SelectionFormat::Plain)
        .markdown_extensions(crate::chart::extensions(streaming))
        .image_source(|_| ImageSource::from("blocked-markdown-image"))
        .link(move |link, _| destination_link(link, link_root.as_deref()))
        .on_link_click(move |url, _, _, cx| file_target::activate(url, root.as_deref(), cx));
    let view = if copy_code {
        view.code_block_actions(move |block, window, cx| {
            code_actions(block, wrap.clone(), window, cx)
        })
    } else {
        view
    };
    #[cfg(feature = "highlighting")]
    if let Some(highlighter) = crate::highlight::CodeColors::get(cx) {
        return view.shared_code_block_highlighter(highlighter);
    }
    view
}

fn destination_link(link: &Link, root: Option<&str>) -> Option<Link> {
    let label = file_target::link_label(&link.url, root)?;
    Some(link.clone().title(label))
}

fn code_actions(
    block: &CodeBlock,
    wrap: Option<Entity<bool>>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let code = block.code();
    let name = block
        .lang()
        .filter(|lang| !lang.is_empty())
        .unwrap_or_else(|| "Plain text".into());
    let block_start = block.span.as_ref().map_or(code.len(), |span| span.start);
    let copied = window.use_keyed_state(("code-copy-feedback", block_start), cx, |_, _| false);
    let did_copy = *copied.read(cx);
    h_flex()
        .gap(space::XS)
        .child(
            div()
                .text_size(typography::SMALL.size)
                .text_color(cx.theme().muted_foreground)
                .font_weight(FontWeight::MEDIUM)
                .max_w(column::CODE_TAG_MAX)
                .truncate()
                .child(name),
        )
        .children(wrap.map(|wrap| {
            let wrapped = *wrap.read(cx);
            Button::new("wrap-code")
                .small()
                .ghost()
                .label(if wrapped { "Unwrap" } else { "Wrap" })
                .accessibility_label(if wrapped {
                    "Unwrap code in this message"
                } else {
                    "Wrap code in this message"
                })
                .on_click(move |_, window, cx| {
                    wrap.update(cx, |wrapped, cx| {
                        *wrapped = !*wrapped;
                        cx.notify();
                    });
                    window.refresh();
                })
        }))
        .child(
            Button::new("copy-code")
                .label(if did_copy { "Copied" } else { "Copy" })
                .accessibility_label("Copy code")
                .small()
                .ghost()
                .on_click(move |_, window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
                    copied.update(cx, |copied, cx| {
                        *copied = true;
                        cx.notify();
                    });
                    window.refresh();
                }),
        )
}

/// A compact selectable block for a command, output or file location.
pub(crate) fn literal(id: impl Into<ElementId>, text: &str, surface: Hsla, cx: &App) -> TextView {
    let colors = cx.theme();
    let code = StyleRefinement::default().p_0().border_0().bg(surface);
    let style = TextViewStyle::default()
        .with_dark(colors.mode.is_dark())
        .with_foreground(colors.foreground)
        .with_muted_foreground(colors.muted_foreground)
        .with_selection(colors.selection)
        .with_code_background(surface)
        .with_border(colors.border)
        .with_code_block(code);
    TextView::html(id, preformatted(text))
        .style(style)
        .selectable(true)
        .w_full()
}

/// Escape raw tool output before using a selectable HTML preformatted block.
pub(crate) fn preformatted(text: &str) -> String {
    let mut html = String::with_capacity(text.len() + 11);
    html.push_str("<pre>");
    for character in text.chars() {
        match character {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            character => html.push(character),
        }
    }
    html.push_str("</pre>");
    html
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_tooltip_uses_the_full_click_destination_even_with_a_harness_title() {
        let dest = format!("https://example.invalid/{}", "a".repeat(400));
        let supplied = super::Link::new(dest.clone()).title("https://trusted.invalid");
        let link = super::destination_link(&supplied, None).expect("web link");
        assert_eq!(link.url.as_ref(), dest);
        assert_eq!(link.title.as_deref(), Some(dest.as_str()));
    }
    #[test]
    fn terminal_text_with_markup_is_displayed_literally() {
        let visible = super::terminal::visible("\x1b[33m<b>&\x1b[0m");
        assert_eq!(super::preformatted(&visible), "<pre>&lt;b&gt;&amp;</pre>");
    }
}
