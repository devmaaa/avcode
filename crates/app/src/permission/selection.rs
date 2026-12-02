//! Copy and selection use byte offsets in the versioned source rather than
//! byte offsets in the visible spelling of a control or Unicode scalar.

use std::{ops::Range, rc::Rc};

use gpui_kit::{App, ClipboardItem, SharedString};

use super::{ReviewDetails, rows};

/// A conservative byte cap within the 32 MiB clipboard peak budget. The
/// platform can represent each byte as up to two bytes of UTF-16 while
/// holding both the Rust output and its native conversion.
pub(crate) const MAX_COPY_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const COPY_LIMIT: &str =
    "The selection exceeds the clipboard limit. Copy a smaller selection.";

#[derive(Clone)]
pub(crate) struct Section {
    pub(crate) text: SharedString,
    pub(crate) label: SharedString,
    pub(crate) start: usize,
    pub(crate) plan: Rc<rows::Text>,
    pub(crate) notes: Rc<rows::Notes>,
}

impl Section {
    /// `prose` comes from `ReviewDetails`; all other text is executed.
    fn new(text: SharedString, start: usize, prose: &[Range<usize>]) -> Self {
        let plan = Rc::new(rows::Text::new(&text));
        let notes = Rc::new(rows::Notes::with_prose(&text, prose));
        let label = match plan.display(&text) {
            std::borrow::Cow::Borrowed(_) => text.clone(),
            std::borrow::Cow::Owned(label) => label.into(),
        };
        Self {
            text,
            label,
            start,
            plan,
            notes,
        }
    }
}

pub(crate) struct Source {
    pub(crate) target: Section,
    pub(crate) input: Option<Section>,
}

impl Source {
    pub(crate) fn new(details: &ReviewDetails) -> Self {
        let target = Section::new(details.target.clone().into(), 0, &details.target_prose);
        let input = (!details.input.is_empty()).then(|| {
            let mut prose = Vec::new();
            let mut offset = 0;
            for (index, part) in details.input.iter().enumerate() {
                if let Some(ranges) = details.input_prose.get(index) {
                    prose.extend(ranges.iter().map(|r| r.start + offset..r.end + offset));
                }
                offset += part.len() + 1;
            }
            Section::new(
                details.input.join("\n").into(),
                target.text.len() + 1,
                &prose,
            )
        });
        Self { target, input }
    }

    pub(crate) fn len(&self) -> usize {
        self.input.as_ref().map_or(self.target.text.len(), |input| {
            input.start + input.text.len()
        })
    }

    pub(crate) fn escaped(&self) -> bool {
        let escaped = |section: &Section| section.label.len() != section.text.len();
        escaped(&self.target) || self.input.as_ref().is_some_and(escaped)
    }

    pub(crate) fn note_sections(&self) -> impl Iterator<Item = &rows::Notes> {
        std::iter::once(self.target.notes.as_ref())
            .chain(self.input.iter().map(|section| section.notes.as_ref()))
    }

    pub(crate) fn copy(&self, selected: Range<usize>, cx: &mut App) -> bool {
        let Some(text) = self.slice(selected) else {
            return false;
        };
        crate::clipboard::write(cx, ClipboardItem::new_string(text));
        true
    }

    fn slice(&self, selected: Range<usize>) -> Option<String> {
        if selected.len() > MAX_COPY_BYTES || selected.end > self.len() {
            return None;
        }
        let mut copy = String::with_capacity(selected.len());
        let parts = [
            self.target.text.as_str(),
            if self.input.is_some() { "\n" } else { "" },
            self.input
                .as_ref()
                .map_or("", |section| section.text.as_str()),
        ];
        let mut from = 0;
        for part in parts {
            let start = selected.start.saturating_sub(from).min(part.len());
            let end = selected.end.saturating_sub(from).min(part.len());
            copy.push_str(part.get(start..end)?);
            from += part.len();
        }
        Some(copy)
    }
}

#[derive(Default)]
pub(crate) struct Selection {
    pub(crate) anchor: usize,
    pub(crate) head: usize,
    pub(crate) pointer: Option<gpui_kit::Point<gpui_kit::Pixels>>,
    pub(crate) copy_limited: bool,
}

impl Selection {
    pub(crate) fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

/// The rows touched by the viewport this frame, with source coordinates.
pub(crate) struct HitRows {
    pub(crate) section: Section,
    pub(crate) rows: Rc<Vec<rows::Row>>,
    pub(crate) plan: Rc<rows::Text>,
    pub(crate) visible: Range<usize>,
    pub(crate) bounds: gpui_kit::Bounds<gpui_kit::Pixels>,
    pub(crate) clip: gpui_kit::Bounds<gpui_kit::Pixels>,
    pub(crate) line: gpui_kit::Pixels,
    pub(crate) cell: gpui_kit::Pixels,
    pub(crate) left: gpui_kit::Pixels,
}

impl HitRows {
    pub(crate) fn end_visible(&self) -> bool {
        !self.visible.is_empty()
            && self.visible.end == self.rows.len()
            && self.bounds.bottom() - self.line >= self.clip.top() - gpui_kit::px(0.5)
            && self.bounds.bottom() <= self.clip.bottom() + gpui_kit::px(0.5)
    }

    pub(crate) fn offset(&self, point: gpui_kit::Point<gpui_kit::Pixels>) -> Option<usize> {
        if self.visible.is_empty() {
            return None;
        }
        let index = ((point.y - self.bounds.top()) / self.line).floor() as usize;
        let row = self
            .rows
            .get(index.clamp(self.visible.start, self.visible.end - 1))?;
        let source = self.section.text.get(row.source.clone())?;
        let x = (point.x - self.left) / self.cell;
        if source.is_ascii() && source.len() == row.cells {
            let index = ((x + 0.5).floor() as usize).min(source.len());
            return Some(self.section.start + row.source.start + index);
        }
        let mut column = 0.;
        for piece in self.plan.pieces(&self.section.text, row) {
            let width = piece.cells as f32;
            if x < column + width / 2. {
                return Some(self.section.start + piece.start);
            }
            column += width;
        }
        Some(self.section.start + row.source.end)
    }

    pub(crate) fn distance(&self, point: gpui_kit::Point<gpui_kit::Pixels>) -> gpui_kit::Pixels {
        (self.clip.top() - point.y)
            .max(point.y - self.clip.bottom())
            .max(gpui_kit::Pixels::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clipboard_uses_source_offsets_and_keeps_all_newlines() {
        let source = Source {
            target: Section::new("abc\t\u{202e}\r\nbc".into(), 0, &[]),
            input: Some(Section::new("\nend".into(), 12, &[])),
        };
        assert_eq!(
            source.slice(3..source.len()).unwrap(),
            "\t\u{202e}\r\nbc\n\nend"
        );
        assert!(source.slice(5..8).is_none());
    }

    #[test]
    fn an_over_budget_copy_is_rejected_before_preparing_output() {
        let source = Source {
            target: Section::new("a".repeat(MAX_COPY_BYTES + 1).into(), 0, &[]),
            input: None,
        };
        assert!(source.slice(0..source.len()).is_none());
        assert_eq!(
            source.slice(source.len() - 3..source.len()).as_deref(),
            Some("aaa")
        );
    }
}
