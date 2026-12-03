use gpui_kit::base::text::{CodeBlock, Link, SelectionFormat, TextView, TextViewStyle};
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use self::stream::Kind;
use self::streamed::{Presentation, Streamed};
use crate::conversation::file_target;
use crate::surface::texture_button::{Tone, adopt};
use crate::theme::scale::{column, radius, space, typography};
pub(crate) mod drawn;
pub(crate) mod literal;
mod long;
mod mend;
pub(crate) mod parser_panics;
mod parts;
mod reference_links;
pub(crate) mod search_mark;
pub(crate) mod shown;
#[cfg(feature = "snapshots")]
pub(crate) mod snapshot_stream;
mod source;
mod spacing;
mod stream;
mod streamed;
mod syntax;
pub(crate) mod terminal;
#[cfg(feature = "snapshots")]
pub(crate) use search_mark::inspect as snapshot_states;
#[cfg(feature = "snapshots")]
pub(crate) use stream::replies as stream_replies;

/// How many parts a message is read in.
#[cfg(feature = "snapshots")]
pub(crate) fn snapshot_part_count(text: &str) -> usize {
    let mut parts = parts::Parts::default();
    parts.extend(text);
    parts.count()
}

pub(crate) fn view(id: impl Into<ElementId>, text: &str, root: Option<&str>, cx: &App) -> TextView {
    let look = Look {
        streaming: false,
        copy_code: true,
        prose: false,
        kind: Kind::Plain,
    };
    decorate(
        TextView::markdown(id, literal::source(text).into_owned()),
        look,
        None,
        root,
        cx,
    )
}

/// A tool's text: drawn whole when short, and one bounded part at a time
/// when long (as a long message is), so opening a large saved result never
/// lays all of it out at once.
pub(crate) fn tool_text(
    id: impl Into<ElementId>,
    text: &str,
    root: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = id.into();
    if !source::needs_parts(text) {
        return view(id, text, root, cx).into_any_element();
    }
    window.with_element_namespace(id, |window| {
        let Some(shown) = long::shown(text, "", None, (0, false), window, cx) else {
            return view("tool-text", text, root, cx).into_any_element();
        };
        let look = Look {
            streaming: false,
            copy_code: false,
            prose: false,
            kind: Kind::Plain,
        };
        v_flex()
            .min_w_0()
            .child(decorate(
                TextView::markdown("tool-text-part", literal::source(&shown.text).into_owned()),
                look,
                None,
                root,
                cx,
            ))
            .child(shown.footer)
            .into_any_element()
    })
}

/// How a Markdown text is drawn: still streaming, with code actions, and
/// whether it is a harness's prose (secondary ink) or the person's words.
#[derive(Clone, Copy)]
struct Look {
    streaming: bool,
    copy_code: bool,
    prose: bool,
    kind: Kind,
}

/// The current Find result in a message: the part it is drawn in and its
/// place among the occurrences of the folded `query` that part draws.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit<'a> {
    pub(crate) part: usize,
    pub(crate) ordinal: usize,
    pub(crate) query: &'a str,
}

#[derive(Clone, Copy)]
pub(crate) struct Message<'a> {
    pub(crate) text: &'a str,
    pub(crate) opening: &'a str,
    pub(crate) user: bool,
    pub(crate) streaming: bool,
    pub(crate) hit: Option<Hit<'a>>,
    pub(crate) root: Option<&'a str>,
    /// Changes when the text is replaced rather than extended.
    pub(crate) revision: usize,
}

pub(crate) fn message(message: Message<'_>, window: &mut Window, cx: &mut App) -> Div {
    let long = long::shown(
        message.text,
        message.opening,
        message.hit,
        (message.revision, message.streaming),
        window,
        cx,
    );
    let whole_hit = message
        .hit
        .filter(|hit| hit.part == 0)
        .map(|hit| (hit.ordinal, hit.query));
    let (source, hit, footer, part, last) = match long {
        Some(shown) => (
            shown.text,
            shown.hit.zip(message.hit.map(|hit| hit.query)),
            Some(shown.footer),
            shown.index,
            shown.last,
        ),
        None if message.opening.is_empty() => (
            std::borrow::Cow::Borrowed(message.text),
            whole_hit,
            None,
            0,
            true,
        ),
        None => (
            std::borrow::Cow::Owned(format!("{}{}", message.opening, message.text)),
            whole_hit,
            None,
            0,
            true,
        ),
    };
    let text = if message.user {
        source::user(&source)
    } else {
        std::borrow::Cow::Borrowed(source.as_ref())
    };
    let shortened = footer.is_some();
    let look = Look {
        streaming: message.streaming && last,
        copy_code: !shortened && message.opening.is_empty(),
        prose: !message.user,
        kind: Kind::Plain,
    };
    let wrap = window.use_keyed_state("wrap-answer", cx, |_, _| true);
    let presentation = Presentation {
        look,
        wrap: wrap.clone(),
        root: message.root.map(str::to_owned),
    };
    let streamed = window.with_element_namespace(("message-part-view", part), |window| {
        window.use_keyed_state("streamed-message", cx, |_, _| Streamed::new())
    });
    streamed.update(cx, |streamed, cx| {
        streamed.revision(message.revision, cx);
        streamed.update(&text, &presentation, cx);
    });
    let whole = hit.and_then(|_| streamed.read(cx).for_find(cx).map(str::to_owned));
    let body = match (hit, whole) {
        (Some(hit), Some(whole)) => {
            let document = source::needs_document(&whole);
            let view = search_mark::view(&whole, Some(hit), document, window, cx);
            decorate(view, look, Some(wrap), message.root, cx).into_any_element()
        }
        _ => streamed.read(cx).draw(&presentation, window, cx),
    };
    v_flex().min_w_0().child(body).children(footer)
}

fn decorate(
    view: TextView,
    look: Look,
    wrap: Option<Entity<bool>>,
    root: Option<&str>,
    cx: &App,
) -> TextView {
    let Look {
        streaming,
        copy_code,
        prose,
        kind,
    } = look;
    let colors = cx.theme();
    let palette = crate::theme::tokens::Palette::of(cx);
    let foreground: Hsla = if prose {
        palette.text.secondary.into()
    } else {
        colors.foreground
    };
    let wrapped = wrap.as_ref().is_none_or(|state| *state.read(cx));
    let mut code = StyleRefinement::default()
        .pt(if copy_code {
            column::CODE_HEADER
        } else {
            space::XS
        })
        .rounded(radius::MD);
    let continuation = matches!(kind, Kind::FenceMiddle | Kind::FenceEnd);
    let continues = matches!(kind, Kind::FenceStart | Kind::FenceMiddle);
    if continuation {
        code = code.pt(px(0.)).border_t_0().rounded_t(px(0.));
    }
    if continues {
        code = code.pb(px(0.)).border_b_0().rounded_b(px(0.));
    }
    if !wrapped {
        code = code.whitespace_nowrap();
        code.overflow.x = Some(Overflow::Scroll);
    }
    if !streaming {
        code = code.max_h(column::OUTPUT_MAX);
        code.overflow.y = Some(Overflow::Scroll);
    }
    let mut style = TextViewStyle::default()
        .with_dark(colors.mode.is_dark())
        .with_foreground(foreground)
        .with_muted_foreground(colors.muted_foreground)
        .with_link(colors.link)
        .with_selection(colors.selection)
        .with_code_background(colors.muted)
        .with_border(colors.border)
        .with_inline_code(HighlightStyle {
            color: Some(colors.foreground),
            background_color: Some(palette.surface.sidebar.background.into()),
            ..HighlightStyle::default()
        })
        .with_inline_code_style(
            StyleRefinement::default()
                .bg(palette.surface.sidebar.background)
                .border_1()
                .border_color(palette.surface.edge_soft)
                .rounded(radius::INLINE_CODE)
                .px(space::INLINE_CODE),
        )
        .with_code_block(code);
    if kind == Kind::TableRows {
        style = style.with_table_head(StyleRefinement::default().hidden());
    }
    let root = root.map(str::to_owned);
    let link_root = root.clone();
    let view = view
        .w_full()
        .style(style)
        .selectable(true)
        .selection_format(SelectionFormat::Plain)
        .markdown_extensions(crate::chart::extensions(streaming).raw_html(false))
        .image_source(|_| ImageSource::from("blocked-markdown-image"))
        .link(move |link, _cx| {
            let destination = destination_link(link, link_root.as_deref());
            #[cfg(feature = "snapshots")]
            if let Some(destination) = &destination {
                snapshot_stream::note_link(_cx, &destination.url);
            }
            destination
        })
        .on_link_click(move |url, _, _, cx| file_target::activate(url, root.as_deref(), cx));
    let view = if continuation {
        view.code_block_actions(|_, _, _| div())
    } else if copy_code && !continues {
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
            let button = Button::new("wrap-code")
                .small()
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
                });
            adopt("wrap-code", button, Tone::Ghost, radius::SM, cx)
        }))
        .child(adopt(
            "copy-code",
            Button::new("copy-code")
                .label(if did_copy { "Copied" } else { "Copy" })
                .accessibility_label("Copy code")
                .small()
                .on_click(move |_, window, cx| {
                    crate::clipboard::write(cx, ClipboardItem::new_string(code.to_string()));
                    copied.update(cx, |copied, cx| {
                        *copied = true;
                        cx.notify();
                    });
                    window.refresh();
                }),
            Tone::Ghost,
            radius::SM,
            cx,
        ))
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
