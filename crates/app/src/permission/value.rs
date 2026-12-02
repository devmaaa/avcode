//! An exact value the person approves or answers with, drawn outside the
//! row review: a launch folder or model, a grant's subject and folder, a
//! question's option label. It is marked and escaped exactly as the review
//! is; the original bytes stay what is answered, granted and copied.

use std::ops::Range;

use super::rows;

/// A line of avcode's own words with exact values in it, as drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ValueLine {
    /// What is drawn: the words, and each value in its review spelling.
    pub(crate) text: String,
    /// Byte ranges of `text` to underline.
    pub(crate) marks: Vec<Range<usize>>,
    /// Byte ranges of `text` that are markers, drawn in their own style.
    pub(crate) markers: Vec<Range<usize>>,
    /// Marked source characters, as the review's note counts them.
    pub(crate) marked_count: usize,
    /// What the note names for the marks: scripts and resemblances.
    pub(crate) kinds: Vec<String>,
}

impl ValueLine {
    pub(crate) fn of(value: &str) -> Self {
        Self::default().value(value)
    }

    /// avcode's own words, drawn as they are.
    pub(crate) fn words(mut self, words: &str) -> Self {
        self.text.push_str(words);
        self
    }

    /// An exact value, marked and escaped. Look-alikes of the same thing
    /// within it are spelled out at every occurrence.
    pub(crate) fn value(self, value: &str) -> Self {
        let notes = rows::Notes::new(value);
        let spell = rows::ambiguous([&notes]);
        self.spelled(value, &notes, &spell)
    }

    /// The choices of one question, shown together: look-alikes of the
    /// same thing anywhere among them are spelled out at every occurrence,
    /// so no two choices draw alike.
    pub(crate) fn choices<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<Self> {
        let values: Vec<_> = values
            .into_iter()
            .map(|value| (value, rows::Notes::new(value)))
            .collect();
        let spell = rows::ambiguous(values.iter().map(|(_, notes)| notes));
        values
            .iter()
            .map(|(value, notes)| Self::default().spelled(value, notes, &spell))
            .collect()
    }

    /// The values of a resolved answer. Its row has no note of its own, so
    /// every marked code point is spelled out where it stands.
    pub(crate) fn answers<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<Self> {
        let values: Vec<_> = values
            .into_iter()
            .map(|value| (value, rows::Notes::new(value)))
            .collect();
        let spell = rows::every_marked(values.iter().map(|(_, notes)| notes));
        values
            .iter()
            .map(|(value, notes)| Self::default().spelled(value, notes, &spell))
            .collect()
    }

    fn spelled(mut self, value: &str, notes: &rows::Notes, spell: &rows::Spell) -> Self {
        let spelled = rows::spelled(value, notes, spell);
        let base = self.text.len();
        self.text.push_str(&spelled.text);
        let shift = |range: Range<usize>| range.start + base..range.end + base;
        self.marks.extend(spelled.marks.into_iter().map(shift));
        self.markers.extend(spelled.markers.into_iter().map(shift));
        self.marked_count += notes.marked_count;
        for kind in notes.kinds() {
            if !self.kinds.contains(&kind) {
                self.kinds.push(kind);
            }
        }
        self
    }
}

/// The note under marked text: how many characters, what they are, and
/// what the underline means. `kinds` comes from `Notes::kinds`.
pub(crate) fn note(marked: usize, kinds: &[String]) -> String {
    let noun = if marked == 1 {
        "character"
    } else {
        "characters"
    };
    let kinds = match kinds.split_last() {
        Some((last, [])) => format!(" ({last})"),
        Some((last, rest)) => format!(" ({} and {last})", rest.join(", ")),
        None => String::new(),
    };
    format!(
        "{} marked {noun}{kinds}. Underlined characters differ from the ASCII characters they resemble.",
        crate::thread_index::count(marked)
    )
}

impl super::ReviewDetails {
    /// Every exact value the card draws outside the row review.
    pub(crate) fn value_lines(&self) -> impl Iterator<Item = &ValueLine> {
        let launch = self
            .launch
            .iter()
            .flat_map(|launch| std::iter::once(&launch.summary).chain(launch.folder.as_ref()));
        launch
            .chain(self.identity.as_ref())
            .chain(self.folder.as_ref())
            .chain(self.scope.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::ValueLine;

    #[test]
    fn a_value_is_marked_and_escaped_and_words_are_not() {
        let line = ValueLine::default()
            .words("Folder: ")
            .value("/tmp/\u{430}\u{200b}x")
            .words(" · ");
        assert_eq!(line.text, "Folder: /tmp/\u{430}⟨U+200B⟩x · ");
        let marked: Vec<_> = line.marks.iter().map(|r| &line.text[r.clone()]).collect();
        assert_eq!(marked, ["\u{430}"]);
        assert_eq!(line.marked_count, 1);
        assert_eq!(
            line.kinds,
            ["Cyrillic", "“\u{430}” (U+0430) looks like “a”"]
        );
        // A look-alike digit or symbol is marked wherever it stands.
        let model = ValueLine::of("gpt\u{2212}5");
        let marked: Vec<_> = model.marks.iter().map(|r| &model.text[r.clone()]).collect();
        assert_eq!(marked, ["\u{2212}"]);
        assert_eq!(model.kinds, ["“\u{2212}” (U+2212) looks like “-”"]);
        assert!(ValueLine::of("plain").marks.is_empty());
    }

    #[test]
    fn look_alikes_of_one_thing_are_spelled_where_they_stand() {
        // One hyphen look-alike: its glyph, underline and note.
        let one = ValueLine::of("Pre\u{2010}flight");
        assert_eq!(one.text, "Pre\u{2010}flight");
        // Two different ones in one value: each occurrence its code point.
        let two = ValueLine::of("a\u{2010}b\u{2011}c\u{2010}");
        assert_eq!(two.text, "a⟨U+2010⟩b⟨U+2011⟩c⟨U+2010⟩");
        // Among the choices of one question: each occurrence in every row.
        let choices = ValueLine::choices(["Pre\u{2010}flight", "Pre\u{2011}flight", "plain"]);
        let texts: Vec<_> = choices.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["Pre⟨U+2010⟩flight", "Pre⟨U+2011⟩flight", "plain"]);
        // A resolved answer row has no note: every marked code point inline.
        let answer = ValueLine::answers(["Pre\u{2010}flight"]);
        assert_eq!(answer[0].text, "Pre⟨U+2010⟩flight");
        assert_eq!(answer[0].marks.len(), 1);
    }
}
