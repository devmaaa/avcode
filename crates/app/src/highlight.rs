//! Keeps Tree-sitter query compilation out of the first frame showing a fence.

mod liquid;
mod liquid_expr;
#[cfg(test)]
mod liquid_tests;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::base::text::CodeBlock;
use gpui_kit::component::highlighter::{HighlightTheme, LanguageRegistry, SyntaxHighlighter};
use gpui_kit::component::{ActiveTheme as _, Rope, RopeExt as _};
use gpui_kit::{App, Global, HighlightStyle, SharedString};
use tree_sitter::{InputEdit, Point};

use self::liquid::{EmbeddedLang, TokenKind};

type Styles = Vec<(Range<usize>, HighlightStyle)>;
pub(crate) type Highlighter = Arc<dyn Fn(&CodeBlock) -> Styles + Send + Sync>;

thread_local! {
    static PARSERS: RefCell<HashMap<SharedString, SyntaxHighlighter>> = RefCell::default();
}

pub(crate) struct CodeColors(Highlighter);
impl Global for CodeColors {}

impl CodeColors {
    pub(crate) fn prepare() {
        PARSERS.with_borrow_mut(|parsers| {
            if !parsers.is_empty() {
                return;
            }
            for name in LanguageRegistry::singleton().languages() {
                if LanguageRegistry::singleton()
                    .language(&name)
                    .is_some_and(|config| config.has_grammar())
                {
                    let parser = SyntaxHighlighter::new(&name);
                    parsers.insert(name, parser);
                }
            }
        });
    }

    pub(crate) fn install(cx: &mut App) {
        let theme: Arc<HighlightTheme> = cx.theme().highlight_theme.clone();
        cx.set_global(Self(Arc::new(move |block| style_block(block, &theme))));
    }

    pub(crate) fn get(cx: &App) -> Option<Highlighter> {
        cx.try_global::<Self>().map(|colors| colors.0.clone())
    }
}

pub(crate) fn is_liquid(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("liquid")
}

pub(crate) fn diff_highlighter(
    theme: Arc<HighlightTheme>,
) -> impl Fn(&str, &str) -> Styles + Send + Sync + 'static {
    move |lang, code| style_language(lang, code, &theme)
}

fn style_block(block: &CodeBlock, theme: &HighlightTheme) -> Styles {
    let Some(name) = block.lang() else {
        return Vec::new();
    };
    style_language(&name, &block.code(), theme)
}

fn style_language(lang: &str, code: &str, theme: &HighlightTheme) -> Styles {
    // Bound synchronous work when a tool returns an exceptionally large block.
    let code = &code[..code.floor_char_boundary(64 * 1024)];
    if is_liquid(lang) {
        return style_liquid(code, theme);
    }
    let languages = LanguageRegistry::singleton();
    let Some(config) = languages
        .language(lang)
        .or_else(|| languages.language(&lang.to_ascii_lowercase()))
    else {
        return Vec::new();
    };
    style_with_parser(&config.name, code, theme)
}

fn style_with_parser(name: &str, code: &str, theme: &HighlightTheme) -> Styles {
    if code.is_empty() {
        return Vec::new();
    }
    PARSERS.with_borrow_mut(|parsers| {
        if !parsers.contains_key(name) {
            let has_grammar = LanguageRegistry::singleton()
                .language(name)
                .is_some_and(|config| config.has_grammar());
            if !has_grammar {
                return Vec::new();
            }
            parsers.insert(
                SharedString::from(name.to_owned()),
                SyntaxHighlighter::new(name),
            );
        }
        let Some(parser) = parsers.get_mut(name) else {
            return Vec::new();
        };
        // The Markdown grammar needs a line ending to recognize its last heading.
        let source = if name == "markdown" && !code.ends_with('\n') {
            Cow::Owned(format!("{code}\n"))
        } else {
            Cow::Borrowed(code)
        };
        let rope = Rope::from_str(&source);
        let edit = replacement(parser.text(), &rope, &source);
        parser.update(Some(edit), &rope, None);
        let mut styles = parser.styles(&(0..code.len()), theme);
        styles.retain(|(_, style)| *style != HighlightStyle::default());
        styles
    })
}

fn style_liquid(code: &str, theme: &HighlightTheme) -> Styles {
    let scan = liquid::scan(code);
    let mut styles = Vec::new();

    let html_shadow = liquid::blank_masked(code, &scan.masked);
    if has_non_whitespace(&html_shadow) {
        let html_styles = style_with_parser("html", &html_shadow, theme);
        styles.extend(subtract_masked(html_styles, &scan.masked));
    }

    for block in &scan.embedded {
        let body = &code[block.range.clone()];
        let offset = block.range.start;
        match block.lang {
            EmbeddedLang::Json => {
                push_shifted(&mut styles, style_with_parser("json", body, theme), offset);
            }
            EmbeddedLang::Css => {
                push_shifted(&mut styles, style_with_parser("css", body, theme), offset);
            }
            EmbeddedLang::JavaScript => {
                push_shifted(
                    &mut styles,
                    style_with_parser("javascript", body, theme),
                    offset,
                );
            }
            EmbeddedLang::CssWithLiquid => {
                style_css_with_liquid(body, offset, theme, &mut styles);
            }
        }
    }

    push_tokens(&scan.tokens, 0, theme, &mut styles);
    normalize_styles(styles, code.len())
}

fn style_css_with_liquid(body: &str, offset: usize, theme: &HighlightTheme, out: &mut Styles) {
    let inner = liquid::scan_inline(body);
    let css_shadow = liquid::blank_masked(body, &inner.masked);
    if has_non_whitespace(&css_shadow) {
        let css_styles = style_with_parser("css", &css_shadow, theme);
        push_shifted(out, subtract_masked(css_styles, &inner.masked), offset);
    }
    push_tokens(&inner.tokens, offset, theme, out);
}

fn push_tokens(tokens: &[liquid::Token], offset: usize, theme: &HighlightTheme, out: &mut Styles) {
    for token in tokens {
        if token.range.is_empty() {
            continue;
        }
        let Some(style) = token_style(token.kind, theme) else {
            continue;
        };
        if style != HighlightStyle::default() {
            out.push((token.range.start + offset..token.range.end + offset, style));
        }
    }
}

fn token_style(kind: TokenKind, theme: &HighlightTheme) -> Option<HighlightStyle> {
    match kind {
        TokenKind::Delimiter => theme
            .style("punctuation.special")
            .or_else(|| theme.style("type")),
        TokenKind::Keyword => theme.style("keyword"),
        TokenKind::Filter => theme.style("function"),
        TokenKind::String => theme.style("string"),
        TokenKind::Number => theme.style("number"),
        TokenKind::Boolean => theme.style("boolean"),
        TokenKind::Constant => theme.style("constant"),
        TokenKind::Variable => theme.style("variable"),
        TokenKind::Property => theme.style("property"),
        TokenKind::Attribute => theme.style("attribute"),
        TokenKind::Operator => theme.style("operator"),
        TokenKind::Punctuation => theme.style("punctuation.delimiter"),
        TokenKind::Comment => theme.style("comment"),
        TokenKind::DocComment => theme
            .style("comment.doc")
            .or_else(|| theme.style("comment")),
    }
}

fn push_shifted(out: &mut Styles, spans: Styles, offset: usize) {
    out.extend(
        spans
            .into_iter()
            .map(|(range, style)| (range.start + offset..range.end + offset, style)),
    );
}

fn subtract_masked(spans: Styles, masked: &[Range<usize>]) -> Styles {
    if masked.is_empty() {
        return spans;
    }
    let mut out = Vec::with_capacity(spans.len());
    let mut mask_idx = 0;
    for (span, style) in spans {
        while mask_idx < masked.len() && masked[mask_idx].end <= span.start {
            mask_idx += 1;
        }
        let mut cursor = span.start;
        let mut idx = mask_idx;
        while idx < masked.len() && masked[idx].start < span.end {
            let mask = &masked[idx];
            if cursor < mask.start {
                out.push((cursor..mask.start, style));
            }
            cursor = cursor.max(mask.end);
            if cursor >= span.end {
                break;
            }
            idx += 1;
        }
        if cursor < span.end {
            out.push((cursor..span.end, style));
        }
    }
    out
}

fn normalize_styles(mut styles: Styles, len: usize) -> Styles {
    styles.sort_by_key(|(range, _)| (range.start, range.end));
    let mut normalized = Vec::with_capacity(styles.len());
    let mut cursor = 0;
    for (range, style) in styles {
        let start = range.start.max(cursor).min(len);
        let end = range.end.min(len);
        if start < end {
            normalized.push((start..end, style));
            cursor = end;
        }
    }
    normalized
}

fn has_non_whitespace(text: &str) -> bool {
    text.bytes().any(|byte| !byte.is_ascii_whitespace())
}

fn replacement(before: &Rope, after: &Rope, code: &str) -> InputEdit {
    let shared = before
        .chunks()
        .flat_map(str::bytes)
        .zip(code.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let start = code.floor_char_boundary(shared);
    let point = |rope: &Rope, offset| {
        let position = rope.offset_to_point(offset);
        Point::new(position.row, position.column)
    };
    InputEdit {
        start_byte: start,
        old_end_byte: before.len(),
        new_end_byte: after.len(),
        start_position: point(before, start),
        old_end_position: point(before, before.len()),
        new_end_position: point(after, after.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_fences_get_token_colors_from_both_palettes() {
        CodeColors::prepare();
        for (lang, source) in [
            ("rs", "let count = 42;"),
            ("ts", "const name: string = 'thread';"),
            ("js", "const id = 42;"),
            ("py", "return 42"),
            ("go", "package main"),
            ("json", "{\"count\": 42}"),
            ("toml", "name = \"thread\""),
            ("yml", "count: 42"),
            ("sh", "printf 'thread'"),
            ("html", "<h1>Thread</h1>"),
            ("css", ".thread { color: black; }"),
            ("md", "# Thread"),
            (
                "liquid",
                "{% if thread.title != blank %}{{ thread.title | escape }}{% endif %}",
            ),
        ] {
            let block = CodeBlock::from_code(source, Some(lang));
            for theme in [
                HighlightTheme::default_light(),
                HighlightTheme::default_dark(),
            ] {
                let runs = style_block(&block, &theme);
                assert!(
                    runs.iter().any(|(_, style)| style.color.is_some()),
                    "{lang}: {runs:?}"
                );
            }
        }
    }
}
