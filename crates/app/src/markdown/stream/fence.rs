//! A fenced block has a fixed grammar once its opening line ends. Scan
//! the new bytes for its closing line and hand the view bounded strips
//! of code. The closing line itself never enters the preview.

use super::{Kind, Piece, Update};

/// A provisional code strip. Prefer a line break; a longer line wraps
/// between strips until the real block is ready.
pub(super) const STRIP_BYTES: usize = 256;
/// The placeholder estimates its size from early chart fields.
const CHART_PREVIEW_BYTES: usize = 1024;

#[derive(Clone, Copy, Debug)]
enum Line {
    Indent(u8),
    Run(usize),
    Space,
    Body,
}

impl Line {
    fn with(self, byte: u8, mark: u8, length: usize) -> Self {
        match self {
            Self::Indent(spaces) if byte == b' ' && spaces < 3 => Self::Indent(spaces + 1),
            Self::Indent(_) if byte == mark => Self::Run(1),
            Self::Run(count) if byte == mark => Self::Run(count + 1),
            Self::Run(count) if count >= length && matches!(byte, b' ' | b'\t' | b'\r') => {
                Self::Space
            }
            Self::Space if matches!(byte, b' ' | b'\t' | b'\r') => Self::Space,
            _ => Self::Body,
        }
    }

    fn closes(self, length: usize) -> bool {
        matches!(self, Self::Space) || matches!(self, Self::Run(count) if count >= length)
    }
}

#[derive(Debug)]
pub(super) struct Fence {
    start: usize,
    body: usize,
    remaining: usize,
    scanned: usize,
    visible: usize,
    line: Line,
    mark: u8,
    length: usize,
    language: String,
    chart: bool,
}

impl Fence {
    pub(super) fn opening(text: &str, start: usize) -> Option<Self> {
        let (line, _) = text[start..].split_once('\n')?;
        let marker = line.trim_start_matches([' ', '\r', '\n']);
        let mark = *marker.as_bytes().first()?;
        let length = marker.bytes().take_while(|&byte| byte == mark).count();
        if !matches!(mark, b'`' | b'~') || length < 3 || line.len() - marker.len() > 3 {
            return None;
        }
        let info = &marker[length..];
        let language = info.split_whitespace().next().unwrap_or_default();
        if mark == b'`' && info.contains('`') {
            return None;
        }
        let body = start + line.len() + 1;
        Some(Self {
            start,
            body,
            remaining: body,
            scanned: body,
            visible: body,
            line: Line::Indent(0),
            mark,
            length,
            language: language[..language.floor_char_boundary(language.len().min(48))].to_owned(),
            chart: language.eq_ignore_ascii_case("chart"),
        })
    }

    pub(super) fn advance(&mut self, text: &str, update: &mut Update) -> Option<usize> {
        let closed = self.scan(text);
        if self.chart {
            let preview = self.visible.min(self.body + CHART_PREVIEW_BYTES);
            let end = closed.unwrap_or_else(|| text.floor_char_boundary(preview));
            let piece = Piece {
                display: text[self.start..end].to_owned(),
                kind: Kind::Plain,
            };
            if closed.is_some() {
                update.settled.push(piece);
            } else {
                update.tail = Some(piece);
            }
            return closed;
        }
        while self.visible - self.remaining > STRIP_BYTES {
            let limit = text.floor_char_boundary(self.remaining + STRIP_BYTES);
            let end = text[self.remaining..limit]
                .rfind('\n')
                .map_or(limit, |at| self.remaining + at + 1);
            let kind = if self.remaining == self.body {
                Kind::FenceStart
            } else {
                Kind::FenceMiddle
            };
            update.settled.push(self.strip(text, end, kind));
            self.remaining = end;
        }
        let tail = self.tail(text, closed);
        if closed.is_some() {
            update.settled.push(tail);
        } else {
            update.tail = Some(tail);
        }
        closed
    }

    fn scan(&mut self, text: &str) -> Option<usize> {
        for (index, &byte) in text.as_bytes()[self.scanned..].iter().enumerate() {
            let end = self.scanned + index + 1;
            if byte == b'\n' {
                if self.line.closes(self.length) {
                    return Some(end);
                }
                self.line = Line::Indent(0);
                self.visible = end;
            } else {
                self.line = self.line.with(byte, self.mark, self.length);
                if matches!(self.line, Line::Body) {
                    self.visible = end;
                }
            }
        }
        self.scanned = text.len();
        None
    }

    fn tail(&self, text: &str, closed: Option<usize>) -> Piece {
        if self.remaining == self.body {
            Piece {
                display: text[self.start..closed.unwrap_or(self.visible)].to_owned(),
                kind: Kind::Plain,
            }
        } else {
            self.strip(text, self.visible, Kind::FenceEnd)
        }
    }

    fn strip(&self, text: &str, end: usize, kind: Kind) -> Piece {
        let strip = &text[self.remaining..end];
        // A strip can start in the middle of a line. Use a delimiter
        // longer than any run it contains so that cannot close it.
        let mark = char::from(self.mark);
        let longest = strip
            .bytes()
            .fold((0, 0), |(run, longest), item| {
                let run = if item == self.mark { run + 1 } else { 0 };
                (run, longest.max(run))
            })
            .1;
        let fence = mark.to_string().repeat(3.max(longest + 1));
        Piece {
            display: format!("{fence}{}\n{strip}", self.language),
            kind,
        }
    }
}
