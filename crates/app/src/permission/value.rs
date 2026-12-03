//! Every value a card shows that comes from the harness or names what an
//! answer grants, outside the row review: a tool's identity, a launch's
//! model and folder, a grant's subject and folder, a title, a question's
//! option label, an answer. Such a value reaches a card only inside a
//! `ValueLine`: avcode's own words are static text or numbers, anything else
//! is a value, kept here and drawn only through `composer::reviewed_value`,
//! which gives it the marks, escapes and no-glyph treatment of the review
//! and its exact spelling on request. The original bytes stay what is
//! answered, granted and copied.

use std::{borrow::Cow, ops::Range};

use super::rows;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    /// avcode's own words: static text, or a number it counted.
    Words(Cow<'static, str>),
    /// An exact value: marked, escaped, and part of the exact spelling.
    Value(String),
    /// A character a note names beside its code point: given the no-glyph
    /// treatment, never marked, and not part of any exact spelling.
    Named(char),
}

/// A line of avcode's own words with exact values in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ValueLine {
    parts: Vec<Part>,
    /// What the line's group spells out at every occurrence: look-alikes of
    /// one thing among the choices, glyphs the font lacks.
    spell: rows::Spell,
    /// A resolved answer has no note: every marked code point is spelled.
    every_marked: bool,
    text: String,
    marks: Vec<Range<usize>>,
    markers: Vec<Range<usize>>,
    marked: Marked,
}

impl ValueLine {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// A line that is one exact value.
    pub(crate) fn of(value: &str) -> Self {
        Self::new().value(value)
    }

    /// avcode's own words, drawn as they are. Only static text: a value
    /// from anywhere else goes through `value`.
    pub(crate) fn words(self, words: &'static str) -> Self {
        self.push(Part::Words(Cow::Borrowed(words)))
    }

    /// A count avcode made, with digit grouping.
    pub(crate) fn number(self, number: usize) -> Self {
        self.push(Part::Words(Cow::Owned(crate::thread_index::count(number))))
    }

    /// An exact value, marked and escaped. Look-alikes of the same thing
    /// within it are spelled out at every occurrence.
    pub(crate) fn value(self, value: &str) -> Self {
        self.push(Part::Value(value.to_owned()))
    }

    /// The subagent that asks, by its harness title.
    pub(crate) fn requested_by(title: &str) -> Self {
        Self::new().words("Requested by ").value(title)
    }

    /// `line`'s words and values after this line's.
    pub(crate) fn then(mut self, line: &Self) -> Self {
        self.parts.extend(line.parts.iter().cloned());
        self.build()
    }

    fn named(self, character: char) -> Self {
        self.push(Part::Named(character))
    }

    fn push(mut self, part: Part) -> Self {
        self.parts.push(part);
        self.build()
    }

    /// The choices of one question, shown together: look-alikes of the
    /// same thing anywhere among them are spelled out at every occurrence.
    pub(crate) fn choices<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<Self> {
        Self::group(values, false)
    }

    /// The values of a resolved answer. Its row has no note of its own, so
    /// every marked code point is spelled out where it stands.
    pub(crate) fn answers<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<Self> {
        Self::group(values, true)
    }

    fn group<'a>(values: impl IntoIterator<Item = &'a str>, every_marked: bool) -> Vec<Self> {
        let values: Vec<_> = values.into_iter().collect();
        let notes: Vec<_> = values.iter().map(|value| rows::Notes::new(value)).collect();
        let spell = if every_marked {
            rows::every_marked(&notes)
        } else {
            rows::ambiguous(&notes)
        };
        values
            .iter()
            .map(|value| {
                Self {
                    parts: vec![Part::Value((*value).to_owned())],
                    spell: spell.clone(),
                    every_marked,
                    ..Self::default()
                }
                .build()
            })
            .collect()
    }

    /// The line as it reaches the screen: every value's cluster that
    /// `drawable` says has no glyph is spelled as code points.
    pub(crate) fn on_screen(&self, drawable: impl Fn(&str) -> bool) -> Cow<'_, Self> {
        use unicode_segmentation::UnicodeSegmentation as _;
        let mut missing = rows::Spell::new();
        let mut buffer = [0; 4];
        for part in &self.parts {
            let text = match part {
                Part::Words(_) => continue,
                Part::Value(value) => value.as_str(),
                Part::Named(character) => character.encode_utf8(&mut buffer),
            };
            for cluster in text.graphemes(true) {
                if !cluster.is_ascii() && !drawable(cluster) {
                    missing.extend(cluster.chars().filter(|character| !character.is_ascii()));
                }
            }
        }
        if missing == rows::Spell::new() {
            return Cow::Borrowed(self);
        }
        let mut line = self.clone();
        line.spell = line.spell.union(&missing);
        Cow::Owned(line.build())
    }

    fn build(mut self) -> Self {
        self.text.clear();
        self.marks.clear();
        self.markers.clear();
        self.marked = Marked::default();
        for part in &self.parts {
            let base = self.text.len();
            match part {
                Part::Words(words) => self.text.push_str(words),
                Part::Value(value) => {
                    let notes = rows::Notes::new(value);
                    let own = if self.every_marked {
                        rows::every_marked([&notes])
                    } else {
                        rows::ambiguous([&notes])
                    };
                    let spelled = rows::spelled(value, &notes, &self.spell.clone().union(&own));
                    self.text.push_str(&spelled.text);
                    let shift = |range: Range<usize>| range.start + base..range.end + base;
                    self.marks.extend(spelled.marks.into_iter().map(shift));
                    self.markers.extend(spelled.markers.into_iter().map(shift));
                    self.marked.add_notes(&notes, spelled.uncomposed_spelled);
                }
                Part::Named(character) => {
                    if self.spell.contains(character) {
                        self.text.push_str(&marker(*character));
                        self.markers.push(base..self.text.len());
                    } else {
                        self.text.push(*character);
                    }
                }
            }
        }
        self
    }

    /// What is drawn, before the no-glyph treatment: for accessible names
    /// and checks. Draw the line with `composer::reviewed_value`.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Byte ranges of `text` to underline.
    pub(crate) fn marks(&self) -> &[Range<usize>] {
        &self.marks
    }

    /// Byte ranges of `text` that are markers, drawn in their own style.
    pub(crate) fn markers(&self) -> &[Range<usize>] {
        &self.markers
    }

    /// What the notes under the line count.
    pub(crate) fn marked(&self) -> &Marked {
        &self.marked
    }

    /// The exact spelling (`permission::exact`) of the line, when a value in
    /// it can hide something its drawn form does not show: anything outside
    /// printable ASCII, a space at either end, or nothing at all. avcode's
    /// words stay as they are; each value is spelled exactly.
    pub(crate) fn exact(&self) -> Option<String> {
        let mut differs = false;
        let mut exact = String::new();
        for part in &self.parts {
            match part {
                Part::Words(words) => exact.push_str(words),
                Part::Value(value) => {
                    let spelling = super::exact::spelling(value);
                    differs |= spelling != *value;
                    exact.push_str(&spelling);
                }
                Part::Named(character) => exact.push_str(&marker(*character)),
            }
        }
        differs.then_some(exact)
    }

    /// The exact spelling as a drawn line: avcode's words as they are, and
    /// each value's markers in their own style.
    pub(crate) fn exact_line(&self) -> Option<Self> {
        self.exact()?;
        let mut line = Self::default();
        for part in &self.parts {
            let base = line.text.len();
            match part {
                Part::Words(words) => line.text.push_str(words),
                Part::Value(value) => {
                    let spelling = super::exact::spelling(value);
                    let mut at = 0;
                    while let Some(start) = spelling[at..].find('⟨') {
                        let start = at + start;
                        let end = spelling[start..]
                            .find('⟩')
                            .map_or(spelling.len(), |end| start + end + '⟩'.len_utf8());
                        line.markers.push(base + start..base + end);
                        at = end;
                    }
                    line.text.push_str(&spelling);
                }
                Part::Named(character) => {
                    line.text.push_str(&marker(*character));
                    line.markers.push(base..line.text.len());
                }
            }
        }
        Some(line)
    }
}

fn marker(character: char) -> String {
    format!("⟨U+{:04X}⟩", u32::from(character))
}

/// What the notes under drawn values count, in three kinds kept apart:
/// characters that resemble another, letters marked only for their script,
/// and clusters not stored in composed form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Marked {
    /// Marked characters that resemble another one.
    pub(crate) resembling: usize,
    /// Each of them with what it looks like, in order of first appearance.
    pub(crate) looks: Vec<(char, String)>,
    /// Letters marked only for their script: they resemble no ASCII.
    pub(crate) script: usize,
    pub(crate) scripts: Vec<&'static str>,
    /// Clusters not in Unicode NFC: a decomposed letter, or a single code
    /// point that composition replaces (U+212B for Å).
    pub(crate) uncomposed: usize,
    /// Of those, the ones spelled out as code points rather than drawn.
    pub(crate) uncomposed_spelled: usize,
}

impl Marked {
    /// The marks of one section of review text, as its plan draws them.
    pub(crate) fn of(notes: &rows::Notes, plan: &rows::Text) -> Self {
        let spelled = notes
            .uncomposed_at()
            .iter()
            .filter(|cluster| plan.spells_within((*cluster).clone()))
            .count();
        let mut marked = Self::default();
        marked.add_notes(notes, spelled);
        marked
    }

    fn add_notes(&mut self, notes: &rows::Notes, uncomposed_spelled: usize) {
        self.resembling += notes.marked_count - notes.script_marks;
        self.script += notes.script_marks;
        self.uncomposed += notes.uncomposed;
        self.uncomposed_spelled += uncomposed_spelled;
        for (character, target) in notes.look_alikes() {
            if self.looks.iter().all(|(seen, _)| *seen != character) {
                self.looks.push((character, target.to_owned()));
            }
        }
        for script in notes.script_kinds() {
            if !self.scripts.contains(&script) {
                self.scripts.push(script);
            }
        }
    }

    pub(crate) fn add(&mut self, other: &Self) {
        self.resembling += other.resembling;
        self.script += other.script;
        self.uncomposed += other.uncomposed;
        self.uncomposed_spelled += other.uncomposed_spelled;
        for look in &other.looks {
            if !self.looks.contains(look) {
                self.looks.push(look.clone());
            }
        }
        for script in &other.scripts {
            if !self.scripts.contains(script) {
                self.scripts.push(script);
            }
        }
    }

    /// The note lines, each with the suffix of its element id
    /// (`confusables`, `scripts`, `uncomposed`) and only for what is there.
    pub(crate) fn notes(&self) -> Vec<(&'static str, ValueLine)> {
        let mut notes = Vec::new();
        if self.resembling > 0 {
            notes.push(("confusables", self.resemblance_note()));
        }
        if self.script > 0 {
            notes.push(("scripts", self.script_note()));
        }
        if self.uncomposed > 0 {
            notes.push(("uncomposed", self.uncomposed_note()));
        }
        notes
    }

    fn resemblance_note(&self) -> ValueLine {
        let words = if self.resembling == 1 {
            " character resembles another: "
        } else {
            " characters resemble others: "
        };
        let mut line = ValueLine::new().number(self.resembling).words(words);
        for (index, (character, target)) in self.looks.iter().enumerate() {
            if index > 0 {
                line = line.words(", ");
            }
            line = line
                .words("“")
                .named(*character)
                .words("” (")
                .push(Part::Words(Cow::Owned(format!(
                    "U+{:04X}",
                    u32::from(*character)
                ))))
                .words(") looks like “");
            for character in target.chars() {
                line = line.named(character);
            }
            line = line.words("”");
        }
        line.words(if self.resembling == 1 {
            ". It is underlined."
        } else {
            ". They are underlined."
        })
    }

    fn script_note(&self) -> ValueLine {
        let (noun, beside) = if self.script == 1 {
            (
                " letter is underlined for its script (",
                "), which differs from the letters beside it.",
            )
        } else {
            (
                " letters are underlined for their script (",
                "), which differs from the letters beside them.",
            )
        };
        let mut line = ValueLine::new().number(self.script).words(noun);
        for (index, script) in self.scripts.iter().enumerate() {
            if index > 0 {
                line = line.words(", ");
            }
            line = line.words(script);
        }
        line.words(beside)
    }

    fn uncomposed_note(&self) -> ValueLine {
        let line = ValueLine::new()
            .number(self.uncomposed)
            .words(if self.uncomposed == 1 {
                " letter is not stored in composed form (Unicode NFC); it is underlined"
            } else {
                " letters are not stored in composed form (Unicode NFC); they are underlined"
            });
        if self.uncomposed_spelled == 0 {
            line.words(".")
        } else if self.uncomposed_spelled == self.uncomposed {
            line.words(" and shown as code points.")
        } else {
            line.words(", and ")
                .number(self.uncomposed_spelled)
                .words(" of them shown as code points.")
        }
    }
}

impl super::ReviewDetails {
    /// The exact values the card draws outside the row review that are
    /// not part of the copied input: a launch's model and folder, the tool
    /// identity, a grant's folder and its words.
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

    /// Every line the card draws outside the row review.
    pub(crate) fn lines(&self) -> impl Iterator<Item = &ValueLine> {
        self.requester
            .iter()
            .chain(self.title.as_ref())
            .chain(
                self.launch
                    .iter()
                    .flat_map(|launch| launch.narrowing.as_ref()),
            )
            .chain(self.value_lines())
    }
}

#[cfg(test)]
mod tests {
    use super::ValueLine;

    #[test]
    fn a_value_is_marked_and_escaped_and_words_are_not() {
        let line = ValueLine::new()
            .words("Folder: ")
            .value("/tmp/\u{430}\u{200b}x")
            .words(" · ");
        assert_eq!(line.text(), "Folder: /tmp/\u{430}⟨U+200B⟩x · ");
        let marked: Vec<_> = line
            .marks()
            .iter()
            .map(|r| &line.text()[r.clone()])
            .collect();
        assert_eq!(marked, ["\u{430}"]);
        assert_eq!(line.marked().resembling, 1);
        assert_eq!(line.marked().looks, [('\u{430}', "a".to_owned())]);
        // A look-alike digit or symbol is marked wherever it stands.
        let model = ValueLine::of("gpt\u{2212}5");
        let marked: Vec<_> = model
            .marks()
            .iter()
            .map(|r| &model.text()[r.clone()])
            .collect();
        assert_eq!(marked, ["\u{2212}"]);
        assert!(ValueLine::of("plain").marks().is_empty());
        // The exact spelling keeps avcode's words and spells each value.
        assert_eq!(
            line.exact().as_deref(),
            Some("Folder: /tmp/⟨U+0430⟩⟨U+200B⟩x · ")
        );
        assert_eq!(ValueLine::of("plain").exact(), None);
    }

    #[test]
    fn look_alikes_of_one_thing_are_spelled_where_they_stand() {
        // One hyphen look-alike: its glyph, underline and note.
        let one = ValueLine::of("Pre\u{2010}flight");
        assert_eq!(one.text(), "Pre\u{2010}flight");
        // Two different ones in one value: each occurrence its code point.
        let two = ValueLine::of("a\u{2010}b\u{2011}c\u{2010}");
        assert_eq!(two.text(), "a⟨U+2010⟩b⟨U+2011⟩c⟨U+2010⟩");
        // Among the choices of one question: each occurrence in every row.
        let choices = ValueLine::choices(["Pre\u{2010}flight", "Pre\u{2011}flight", "plain"]);
        let texts: Vec<_> = choices.iter().map(ValueLine::text).collect();
        assert_eq!(texts, ["Pre⟨U+2010⟩flight", "Pre⟨U+2011⟩flight", "plain"]);
        // A resolved answer row has no note: every marked code point inline.
        let answer = ValueLine::answers(["Pre\u{2010}flight"]);
        assert_eq!(answer[0].text(), "Pre⟨U+2010⟩flight");
        assert_eq!(answer[0].marks().len(), 1);
    }

    #[test]
    fn a_character_without_a_glyph_is_spelled_on_screen() {
        let line = ValueLine::new()
            .words("Allow in folder “")
            .value("/prepared/sign-\u{13460}")
            .words("”");
        let drawable = |cluster: &str| cluster != "\u{13460}";
        assert_eq!(
            line.on_screen(drawable).text(),
            "Allow in folder “/prepared/sign-⟨U+13460⟩”"
        );
        // avcode's own words are never asked about.
        assert!(matches!(
            ValueLine::new().words("“plain”").on_screen(|_| false),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    /// The checker's three cases (S1): each note says what was done to the
    /// row it stands under.
    #[test]
    fn each_note_is_true_for_its_row() {
        let text = |line: &ValueLine| line.text().to_owned();
        // A decomposed letter beside its composed form is spelled out.
        let choices = ValueLine::choices(["Caf\u{e9}", "Cafe\u{301}"]);
        assert_eq!(choices[1].text(), "Caf⟨U+0065⟩⟨U+0301⟩");
        let notes = choices[1].marked().notes();
        assert_eq!(notes.len(), 1);
        assert_eq!(
            text(&notes[0].1),
            "1 letter is not stored in composed form (Unicode NFC); it is underlined and shown as code points."
        );
        // A decomposed letter alone is drawn, underlined.
        let alone = ValueLine::of("Cafe\u{301}");
        assert_eq!(
            text(&alone.marked().notes()[0].1),
            "1 letter is not stored in composed form (Unicode NFC); it is underlined."
        );
        // A single code point that composition replaces is not called
        // decomposed.
        let angstrom = ValueLine::choices(["\u{c5}lesund", "\u{212b}lesund"]);
        let note = text(&angstrom[1].marked().notes()[0].1);
        assert!(note.starts_with("1 letter is not stored in composed form (Unicode NFC)"));
        assert!(!note.contains("decomposed"));
        // A letter marked only for its script makes no resemblance claim.
        let han = ValueLine::of("x\u{65b0}");
        let notes = han.marked().notes();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].0, "scripts");
        assert_eq!(
            text(&notes[0].1),
            "1 letter is underlined for its script (Han), which differs from the letters beside it."
        );
        // A look-alike makes a resemblance claim and names its code point.
        let cyrillic = ValueLine::of("p\u{430}th");
        let notes = cyrillic.marked().notes();
        assert_eq!(notes.len(), 1);
        assert_eq!(
            text(&notes[0].1),
            "1 character resembles another: “\u{430}” (U+0430) looks like “a”. It is underlined."
        );
    }
}
