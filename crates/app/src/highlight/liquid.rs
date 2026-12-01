//! Pure scanner for Shopify Liquid templates.
//!
//! Splits a template into Liquid tokens, embedded-language blocks (`schema`,
//! `style`, `stylesheet`, `javascript`) and masked byte ranges so the
//! surrounding HTML can be highlighted without offset remapping.

use std::ops::Range;

use super::liquid_expr::{
    is_ident_start, scan_ident, skip_ws, tokenize_liquid_block, tokenize_output, tokenize_tag,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TokenKind {
    Delimiter,
    Keyword,
    Filter,
    String,
    Number,
    Boolean,
    Constant,
    Variable,
    Property,
    Attribute,
    Operator,
    Punctuation,
    Comment,
    DocComment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Token {
    pub(super) range: Range<usize>,
    pub(super) kind: TokenKind,
}

impl Token {
    pub(super) fn new(range: Range<usize>, kind: TokenKind) -> Self {
        Self { range, kind }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EmbeddedLang {
    Json,
    Css,
    CssWithLiquid,
    JavaScript,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EmbeddedBlock {
    pub(super) range: Range<usize>,
    pub(super) lang: EmbeddedLang,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct LiquidScan {
    pub(super) tokens: Vec<Token>,
    pub(super) embedded: Vec<EmbeddedBlock>,
    pub(super) masked: Vec<Range<usize>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Comment,
    Doc,
    Raw,
    Schema,
    Style,
    Stylesheet,
    JavaScript,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TagMatch {
    open_delim: Range<usize>,
    body: Range<usize>,
    close_delim: Option<Range<usize>>,
    end: usize,
}

/// Scans a full Liquid template, including embedded `schema`, `style`,
/// `stylesheet`, and `javascript` blocks.
pub(super) fn scan(source: &str) -> LiquidScan {
    scan_with_mode(source, true)
}

/// Scans Liquid constructs embedded inside a `{% style %}` CSS block.
pub(super) fn scan_inline(source: &str) -> LiquidScan {
    scan_with_mode(source, false)
}

/// Builds a byte-length-preserving shadow buffer where every masked byte
/// (except `\n`) is replaced with an ASCII space.
pub(super) fn blank_masked(source: &str, masked: &[Range<usize>]) -> String {
    let mut bytes = source.as_bytes().to_vec();
    for range in masked {
        let end = range.end.min(bytes.len());
        let start = range.start.min(end);
        for byte in &mut bytes[start..end] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    }
    // Every masked range starts and ends on char boundaries of `source`, and
    // only ASCII spaces/newlines are written inside masked ranges, so `bytes`
    // is always valid UTF-8.
    String::from_utf8(bytes).unwrap_or_default()
}

fn scan_with_mode(source: &str, allow_embedded_blocks: bool) -> LiquidScan {
    let bytes = source.as_bytes();
    let mut result = LiquidScan::default();
    let mut pos = 0;
    while let Some(open) = find_next_open(bytes, pos) {
        let next = if bytes[open + 1] == b'{' {
            scan_output(source, open, &mut result)
        } else {
            scan_tag_or_block(source, open, allow_embedded_blocks, &mut result)
        };
        pos = next.max(open + 2);
    }
    result
}

fn scan_output(source: &str, open: usize, out: &mut LiquidScan) -> usize {
    let bytes = source.as_bytes();
    let delim_end = open_delim_end(bytes, open);
    out.tokens
        .push(Token::new(open..delim_end, TokenKind::Delimiter));
    let (body_end, close_end) = match find_close(bytes, delim_end, b'}') {
        Some((close_start, end)) => (close_start, Some((close_start, end))),
        None => (source.len(), None),
    };
    tokenize_output(source, delim_end..body_end, &mut out.tokens);
    let end = if let Some((close_start, close_end)) = close_end {
        out.tokens
            .push(Token::new(close_start..close_end, TokenKind::Delimiter));
        close_end
    } else {
        source.len()
    };
    out.masked.push(open..end);
    end
}

fn scan_tag_or_block(
    source: &str,
    open: usize,
    allow_embedded_blocks: bool,
    out: &mut LiquidScan,
) -> usize {
    let bytes = source.as_bytes();
    let delim_end = open_delim_end(bytes, open);
    let content_start = skip_ws(bytes, delim_end, source.len());

    if content_start < source.len() && bytes[content_start] == b'#' {
        return scan_inline_comment(source, open, delim_end, content_start, out);
    }

    let leading = leading_word(source, content_start);
    if leading == Some("liquid") {
        return scan_liquid_tag(source, open, delim_end, out);
    }

    let tag = match_normal_tag(source, open, delim_end);
    emit_tag_tokens(source, &tag, &mut out.tokens);

    if tag.close_delim.is_some()
        && let Some(kind) = leading.and_then(|word| block_kind(word, allow_embedded_blocks))
    {
        return scan_block_body(source, open, tag.end, kind, out);
    }

    out.masked.push(open..tag.end);
    tag.end
}

fn scan_inline_comment(
    source: &str,
    open: usize,
    delim_end: usize,
    hash_pos: usize,
    out: &mut LiquidScan,
) -> usize {
    let bytes = source.as_bytes();
    out.tokens
        .push(Token::new(open..delim_end, TokenKind::Delimiter));
    let end = match find_raw_tag_close(bytes, delim_end) {
        Some((close_start, close_end)) => {
            if hash_pos < close_start {
                out.tokens
                    .push(Token::new(hash_pos..close_start, TokenKind::Comment));
            }
            out.tokens
                .push(Token::new(close_start..close_end, TokenKind::Delimiter));
            close_end
        }
        None => {
            if hash_pos < source.len() {
                out.tokens
                    .push(Token::new(hash_pos..source.len(), TokenKind::Comment));
            }
            source.len()
        }
    };
    out.masked.push(open..end);
    end
}

fn scan_liquid_tag(source: &str, open: usize, delim_end: usize, out: &mut LiquidScan) -> usize {
    let bytes = source.as_bytes();
    out.tokens
        .push(Token::new(open..delim_end, TokenKind::Delimiter));
    let (body_end, close_delim) = match find_liquid_block_close(bytes, delim_end) {
        Some((close_start, close_end)) => (close_start, Some(close_start..close_end)),
        None => (source.len(), None),
    };
    tokenize_liquid_block(source, delim_end..body_end, &mut out.tokens);
    let end = if let Some(close) = close_delim {
        let close_end = close.end;
        out.tokens.push(Token::new(close, TokenKind::Delimiter));
        close_end
    } else {
        source.len()
    };
    out.masked.push(open..end);
    end
}

fn scan_block_body(
    source: &str,
    block_open: usize,
    body_start: usize,
    kind: BlockKind,
    out: &mut LiquidScan,
) -> usize {
    let (end_name, nested_open) = block_delimiters(kind);
    let found = find_end_tag(source, body_start, end_name, nested_open);
    let body_end = found
        .as_ref()
        .map_or(source.len(), |tag| tag.open_delim.start);

    if body_start < body_end {
        match kind {
            BlockKind::Comment => {
                out.tokens
                    .push(Token::new(body_start..body_end, TokenKind::Comment));
            }
            BlockKind::Doc => {
                out.tokens
                    .push(Token::new(body_start..body_end, TokenKind::DocComment));
            }
            BlockKind::Raw => {}
            BlockKind::Schema => out.embedded.push(EmbeddedBlock {
                range: body_start..body_end,
                lang: EmbeddedLang::Json,
            }),
            BlockKind::Style => out.embedded.push(EmbeddedBlock {
                range: body_start..body_end,
                lang: EmbeddedLang::CssWithLiquid,
            }),
            BlockKind::Stylesheet => out.embedded.push(EmbeddedBlock {
                range: body_start..body_end,
                lang: EmbeddedLang::Css,
            }),
            BlockKind::JavaScript => out.embedded.push(EmbeddedBlock {
                range: body_start..body_end,
                lang: EmbeddedLang::JavaScript,
            }),
        }
    }

    let block_end = if let Some(end_tag) = found {
        emit_tag_tokens(source, &end_tag, &mut out.tokens);
        end_tag.end
    } else {
        source.len()
    };
    out.masked.push(block_open..block_end);
    block_end
}

fn match_normal_tag(source: &str, open: usize, delim_end: usize) -> TagMatch {
    let bytes = source.as_bytes();
    match find_close(bytes, delim_end, b'%') {
        Some((close_start, close_end)) => TagMatch {
            open_delim: open..delim_end,
            body: delim_end..close_start,
            close_delim: Some(close_start..close_end),
            end: close_end,
        },
        None => TagMatch {
            open_delim: open..delim_end,
            body: delim_end..source.len(),
            close_delim: None,
            end: source.len(),
        },
    }
}

fn emit_tag_tokens(source: &str, tag: &TagMatch, out: &mut Vec<Token>) {
    out.push(Token::new(tag.open_delim.clone(), TokenKind::Delimiter));
    tokenize_tag(source, tag.body.clone(), out);
    if let Some(close) = &tag.close_delim {
        out.push(Token::new(close.clone(), TokenKind::Delimiter));
    }
}

fn find_end_tag(
    source: &str,
    mut pos: usize,
    end_name: &str,
    nested_open: Option<&str>,
) -> Option<TagMatch> {
    let bytes = source.as_bytes();
    let mut depth = 0usize;
    while let Some(open) = find_next_tag_open(bytes, pos) {
        let delim_end = open_delim_end(bytes, open);
        let word_start = skip_ws(bytes, delim_end, source.len());
        let word = leading_word(source, word_start);
        if nested_open.is_some() && word == nested_open {
            depth += 1;
            pos = word_start + word.map_or(0, str::len);
            continue;
        }
        if word == Some(end_name) {
            if depth == 0 {
                return Some(match_normal_tag(source, open, delim_end));
            }
            depth -= 1;
            pos = word_start + end_name.len();
            continue;
        }
        pos = delim_end;
    }
    None
}

fn block_kind(word: &str, allow_embedded_blocks: bool) -> Option<BlockKind> {
    match word {
        "comment" => Some(BlockKind::Comment),
        "doc" => Some(BlockKind::Doc),
        "raw" => Some(BlockKind::Raw),
        "schema" if allow_embedded_blocks => Some(BlockKind::Schema),
        "style" if allow_embedded_blocks => Some(BlockKind::Style),
        "stylesheet" if allow_embedded_blocks => Some(BlockKind::Stylesheet),
        "javascript" if allow_embedded_blocks => Some(BlockKind::JavaScript),
        _ => None,
    }
}

fn block_delimiters(kind: BlockKind) -> (&'static str, Option<&'static str>) {
    match kind {
        BlockKind::Comment => ("endcomment", Some("comment")),
        BlockKind::Doc => ("enddoc", None),
        BlockKind::Raw => ("endraw", None),
        BlockKind::Schema => ("endschema", None),
        BlockKind::Style => ("endstyle", None),
        BlockKind::Stylesheet => ("endstylesheet", None),
        BlockKind::JavaScript => ("endjavascript", None),
    }
}

fn leading_word(source: &str, start: usize) -> Option<&str> {
    let bytes = source.as_bytes();
    if start >= bytes.len() || !is_ident_start(bytes[start]) {
        return None;
    }
    let mut end = scan_ident(bytes, start, bytes.len());
    // Do not swallow the closing whitespace-trim dash of `-%}` into the tag name.
    if end > start && bytes[end - 1] == b'-' && bytes.get(end..end + 2) == Some(b"%}") {
        end -= 1;
    }
    Some(&source[start..end])
}

fn open_delim_end(bytes: &[u8], open: usize) -> usize {
    if bytes.get(open + 2) == Some(&b'-') {
        open + 3
    } else {
        open + 2
    }
}

fn find_next_open(bytes: &[u8], mut pos: usize) -> Option<usize> {
    while pos + 1 < bytes.len() {
        if bytes[pos] == b'{' && matches!(bytes[pos + 1], b'{' | b'%') {
            return Some(pos);
        }
        pos += 1;
    }
    None
}

fn find_next_tag_open(bytes: &[u8], mut pos: usize) -> Option<usize> {
    while pos + 1 < bytes.len() {
        if bytes[pos] == b'{' && bytes[pos + 1] == b'%' {
            return Some(pos);
        }
        pos += 1;
    }
    None
}

fn find_close(bytes: &[u8], mut pos: usize, marker: u8) -> Option<(usize, usize)> {
    let mut quote: Option<u8> = None;
    while pos < bytes.len() {
        let byte = bytes[pos];
        if let Some(q) = quote {
            if byte == q {
                quote = None;
            }
            pos += 1;
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
            pos += 1;
            continue;
        }
        if let Some(found) = match_close(bytes, pos, marker) {
            return Some(found);
        }
        pos += 1;
    }
    None
}

fn find_raw_tag_close(bytes: &[u8], mut pos: usize) -> Option<(usize, usize)> {
    while pos < bytes.len() {
        if let Some(found) = match_close(bytes, pos, b'%') {
            return Some(found);
        }
        pos += 1;
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LiquidLineState {
    LineStart,
    Code,
    Comment,
    Quote(u8),
}

fn find_liquid_block_close(bytes: &[u8], mut pos: usize) -> Option<(usize, usize)> {
    let mut state = LiquidLineState::LineStart;
    while pos < bytes.len() {
        let byte = bytes[pos];
        if !matches!(state, LiquidLineState::Quote(_))
            && let Some(found) = match_close(bytes, pos, b'%')
        {
            return Some(found);
        }
        state = step_liquid_line_state(state, byte);
        pos += 1;
    }
    None
}

fn step_liquid_line_state(state: LiquidLineState, byte: u8) -> LiquidLineState {
    if byte == b'\n' {
        return LiquidLineState::LineStart;
    }
    match state {
        LiquidLineState::Comment => LiquidLineState::Comment,
        LiquidLineState::Quote(quote) if byte == quote => LiquidLineState::Code,
        LiquidLineState::Quote(quote) => LiquidLineState::Quote(quote),
        LiquidLineState::LineStart if byte == b'#' => LiquidLineState::Comment,
        LiquidLineState::LineStart if matches!(byte, b' ' | b'\t' | b'\r') => {
            LiquidLineState::LineStart
        }
        LiquidLineState::LineStart | LiquidLineState::Code if matches!(byte, b'\'' | b'"') => {
            LiquidLineState::Quote(byte)
        }
        LiquidLineState::LineStart | LiquidLineState::Code => LiquidLineState::Code,
    }
}

fn match_close(bytes: &[u8], pos: usize, marker: u8) -> Option<(usize, usize)> {
    if bytes[pos] == b'-'
        && bytes.get(pos + 1) == Some(&marker)
        && bytes.get(pos + 2) == Some(&b'}')
    {
        return Some((pos, pos + 3));
    }
    if bytes[pos] == marker && bytes.get(pos + 1) == Some(&b'}') {
        return Some((pos, pos + 2));
    }
    None
}
