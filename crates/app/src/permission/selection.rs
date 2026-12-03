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
    #[cfg(test)]
    fn new(text: SharedString, start: usize) -> Self {
        let notes = rows::Notes::new(&text);
        let spell = rows::ambiguous([&notes]);
        Self::spelled(text, start, notes, &spell)
    }

    /// The exact spelling of `text` (`permission::exact`). Nothing in it
    /// is marked: every character outside printable ASCII is its code point.
    fn exact(text: SharedString, start: usize) -> Self {
        let notes = Rc::new(rows::Notes::default());
        let plan = Rc::new(rows::Text::exact(&text));
        let label = super::exact::spelling(&text).into();
        Self {
            text,
            label,
            start,
            plan,
            notes,
        }
    }

    /// `spell` holds the look-alikes spelled out across the whole review.
    fn spelled(text: SharedString, start: usize, notes: rows::Notes, spell: &rows::Spell) -> Self {
        let plan = Rc::new(rows::Text::spelling(&text, spell));
        let notes = Rc::new(notes);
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
        // Look-alikes of the same thing anywhere in the review are spelled
        // out at every occurrence, in the target and the input alike.
        let target: SharedString = details.target.clone().into();
        let input: Option<SharedString> =
            (!details.input.is_empty()).then(|| details.input.join("\n").into());
        let target_notes = rows::Notes::new(&target);
        let input_notes = input.as_deref().map(rows::Notes::new);
        let spell = rows::ambiguous(std::iter::once(&target_notes).chain(input_notes.as_ref()));
        let start = target.len() + 1;
        let target = Section::spelled(target, 0, target_notes, &spell);
        let input = input
            .zip(input_notes)
            .map(|(text, notes)| Section::spelled(text, start, notes, &spell));
        Self { target, input }
    }

    /// The review in its exact spelling: the same bytes, every code point
    /// outside printable ASCII as its marker.
    pub(crate) fn exact(details: &ReviewDetails) -> Self {
        let target = Section::exact(details.target.clone().into(), 0);
        let start = target.text.len() + 1;
        let input = (!details.input.is_empty())
            .then(|| Section::exact(details.input.join("\n").into(), start));
        Self { target, input }
    }

    /// Whether the drawn review can hide something the exact spelling shows.
    pub(crate) fn needs_exact(&self) -> bool {
        std::iter::once(&self.target)
            .chain(self.input.as_ref())
            .any(|section| super::exact::spelling(&section.text) != section.text.as_ref())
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

    pub(crate) fn sections(&self) -> impl Iterator<Item = &Section> {
        std::iter::once(&self.target).chain(self.input.as_ref())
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
            target: Section::new("abc\t\u{202e}\r\nbc".into(), 0),
            input: Some(Section::new("\nend".into(), 12)),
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
            target: Section::new("a".repeat(MAX_COPY_BYTES + 1).into(), 0),
            input: None,
        };
        assert!(source.slice(0..source.len()).is_none());
        assert_eq!(
            source.slice(source.len() - 3..source.len()).as_deref(),
            Some("aaa")
        );
    }
}
