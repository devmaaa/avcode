//! Pure tokenizer for expressions inside Liquid tags, outputs and `{% liquid %}` blocks.

use std::ops::Range;

use super::liquid::{Token, TokenKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    Normal,
    AfterDot,
    AfterPipe,
}

/// Tokenizes the body of a `{{ ... }}` output expression.
pub(super) fn tokenize_output(source: &str, range: Range<usize>, out: &mut Vec<Token>) {
    tokenize_expr(source, range, out);
}

/// Tokenizes the body of a `{% tag ... %}` statement (the leading tag name is a keyword).
pub(super) fn tokenize_tag(source: &str, range: Range<usize>, out: &mut Vec<Token>) {
    let bytes = source.as_bytes();
    let start = skip_spaces(bytes, range.start, range.end);
    if start >= range.end {
        return;
    }
    if bytes[start] == b'#' {
        out.push(Token::new(start..range.end, TokenKind::Comment));
        return;
    }
    if is_ident_start(bytes[start]) {
        let name_end = scan_ident(bytes, start, range.end);
        out.push(Token::new(start..name_end, TokenKind::Keyword));
        tokenize_expr(source, name_end..range.end, out);
    } else {
        tokenize_expr(source, start..range.end, out);
    }
}

/// Tokenizes the body of a `{% liquid ... %}` multi-line tag block.
pub(super) fn tokenize_liquid_block(source: &str, range: Range<usize>, out: &mut Vec<Token>) {
    let bytes = source.as_bytes();
    let mut pos = skip_ws(bytes, range.start, range.end);
    if pos >= range.end {
        return;
    }
    if is_ident_start(bytes[pos]) {
        let name_end = scan_ident(bytes, pos, range.end);
        out.push(Token::new(pos..name_end, TokenKind::Keyword));
        pos = name_end;
    }
    let mut in_comment = false;
    while pos < range.end {
        let line_end = find_newline(bytes, pos, range.end);
        in_comment = tokenize_liquid_line(source, pos..line_end, in_comment, out);
        pos = if line_end < range.end {
            line_end + 1
        } else {
            range.end
        };
    }
}

fn tokenize_liquid_line(
    source: &str,
    range: Range<usize>,
    in_comment: bool,
    out: &mut Vec<Token>,
) -> bool {
    let bytes = source.as_bytes();
    let start = skip_spaces(bytes, range.start, range.end);
    if start >= range.end {
        return in_comment;
    }
    if in_comment {
        let end_trim = trim_end_spaces(bytes, start, range.end);
        let word = &source[start..scan_ident(bytes, start, end_trim)];
        if word == "endcomment" {
            out.push(Token::new(start..start + word.len(), TokenKind::Keyword));
            return false;
        }
        out.push(Token::new(start..end_trim, TokenKind::Comment));
        return true;
    }
    if bytes[start] == b'#' {
        let end_trim = trim_end_spaces(bytes, start, range.end);
        out.push(Token::new(start..end_trim, TokenKind::Comment));
        return false;
    }
    if is_ident_start(bytes[start]) {
        let name_end = scan_ident(bytes, start, range.end);
        let word = &source[start..name_end];
        out.push(Token::new(start..name_end, TokenKind::Keyword));
        if word == "comment" {
            return true;
        }
        tokenize_expr(source, name_end..range.end, out);
        return false;
    }
    tokenize_expr(source, start..range.end, out);
    false
}

fn tokenize_expr(source: &str, range: Range<usize>, out: &mut Vec<Token>) {
    let bytes = source.as_bytes();
    let mut pos = range.start;
    let mut context = Context::Normal;
    while pos < range.end {
        let byte = bytes[pos];
        if byte.is_ascii_whitespace() {
            pos += 1;
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            let end = scan_string(bytes, pos, range.end, byte);
            out.push(Token::new(pos..end, TokenKind::String));
            pos = end;
            context = Context::Normal;
            continue;
        }
        if let Some(end) = scan_number(bytes, pos, range.end) {
            out.push(Token::new(pos..end, TokenKind::Number));
            pos = end;
            context = Context::Normal;
            continue;
        }
        if is_ident_start(byte) {
            let end = scan_ident(bytes, pos, range.end);
            let kind = classify_ident(source, pos..end, range.end, context);
            out.push(Token::new(pos..end, kind));
            pos = end;
            context = Context::Normal;
            continue;
        }
        let (end, next_context) = scan_symbol(source, pos, range.end, out);
        pos = end;
        context = next_context;
    }
}

fn scan_symbol(source: &str, pos: usize, limit: usize, out: &mut Vec<Token>) -> (usize, Context) {
    let bytes = source.as_bytes();
    let byte = bytes[pos];
    let next = bytes.get(pos + 1).filter(|_| pos + 1 < limit).copied();
    if let Some((len, kind)) = match_two_char_op(byte, next) {
        out.push(Token::new(pos..pos + len, kind));
        return (pos + len, Context::Normal);
    }
    match byte {
        b'|' => {
            out.push(Token::new(pos..pos + 1, TokenKind::Operator));
            (pos + 1, Context::AfterPipe)
        }
        b'.' => {
            out.push(Token::new(pos..pos + 1, TokenKind::Punctuation));
            (pos + 1, Context::AfterDot)
        }
        b'=' | b'<' | b'>' | b'!' => {
            out.push(Token::new(pos..pos + 1, TokenKind::Operator));
            (pos + 1, Context::Normal)
        }
        b':' | b',' | b'(' | b')' | b'[' | b']' => {
            out.push(Token::new(pos..pos + 1, TokenKind::Punctuation));
            (pos + 1, Context::Normal)
        }
        _ => (pos + char_len_at(source, pos, limit), Context::Normal),
    }
}

fn match_two_char_op(byte: u8, next: Option<u8>) -> Option<(usize, TokenKind)> {
    let second = next?;
    match (byte, second) {
        (b'=', b'=') | (b'!', b'=') | (b'<', b'=') | (b'>', b'=') | (b'<', b'>') | (b'.', b'.') => {
            Some((2, TokenKind::Operator))
        }
        _ => None,
    }
}

fn classify_ident(source: &str, ident: Range<usize>, limit: usize, context: Context) -> TokenKind {
    match context {
        Context::AfterPipe => return TokenKind::Filter,
        Context::AfterDot => return TokenKind::Property,
        Context::Normal => {}
    }
    let word = &source[ident.clone()];
    let bytes = source.as_bytes();
    let after = skip_spaces(bytes, ident.end, limit);
    if after < limit && bytes[after] == b':' {
        return TokenKind::Attribute;
    }
    match word {
        "true" | "false" => TokenKind::Boolean,
        "nil" | "null" | "empty" | "blank" => TokenKind::Constant,
        "and" | "or" | "not" | "contains" | "in" | "by" | "as" | "with" | "for" | "from"
        | "reversed" => TokenKind::Keyword,
        _ => TokenKind::Variable,
    }
}

fn scan_string(bytes: &[u8], start: usize, limit: usize, quote: u8) -> usize {
    let mut pos = start + 1;
    while pos < limit {
        if bytes[pos] == quote {
            return pos + 1;
        }
        pos += 1;
    }
    limit
}

fn scan_number(bytes: &[u8], start: usize, limit: usize) -> Option<usize> {
    let mut pos = start;
    if bytes[pos] == b'-' {
        if pos + 1 >= limit || !bytes[pos + 1].is_ascii_digit() {
            return None;
        }
        pos += 1;
    } else if !bytes[pos].is_ascii_digit() {
        return None;
    }
    while pos < limit && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    // Avoid swallowing the range operator `..` in `(1..5)`.
    if pos + 1 < limit && bytes[pos] == b'.' && bytes[pos + 1].is_ascii_digit() {
        pos += 1;
        while pos < limit && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
    }
    Some(pos)
}

pub(super) fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

pub(super) fn scan_ident(bytes: &[u8], start: usize, limit: usize) -> usize {
    let mut pos = start;
    while pos < limit && is_ident_continue(bytes[pos]) {
        pos += 1;
    }
    pos
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-' || byte == b'?'
}

pub(super) fn skip_spaces(bytes: &[u8], mut pos: usize, limit: usize) -> usize {
    while pos < limit && matches!(bytes[pos], b' ' | b'\t' | b'\r') {
        pos += 1;
    }
    pos
}

pub(super) fn skip_ws(bytes: &[u8], mut pos: usize, limit: usize) -> usize {
    while pos < limit && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

fn trim_end_spaces(bytes: &[u8], start: usize, mut end: usize) -> usize {
    while end > start && matches!(bytes[end - 1], b' ' | b'\t' | b'\r') {
        end -= 1;
    }
    end
}

fn find_newline(bytes: &[u8], start: usize, limit: usize) -> usize {
    let mut pos = start;
    while pos < limit && bytes[pos] != b'\n' {
        pos += 1;
    }
    pos
}

fn char_len_at(source: &str, pos: usize, limit: usize) -> usize {
    source
        .get(pos..limit)
        .and_then(|rest| rest.chars().next())
        .map_or(1, char::len_utf8)
}
