//! What a Recessed Well shows, as data: one row per delegated thread of a
//! cohort, the meter, and the header's words. Views draw only this.

use std::collections::HashMap;

use avcode_events::Harness;

use crate::thread::delegation::CardState;

/// A row's title: the delegation's own, or "Untitled agent" in italics
/// when it is blank. A right-to-left title keeps its direction and starts
/// beside the row's mark, as the design's `dir="auto"` in a left-aligned
/// row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Title {
    pub(crate) text: String,
    pub(crate) untitled: bool,
}

/// The empty title's words.
pub(crate) const UNTITLED: &str = crate::thread_index::UNTITLED_AGENT;
/// The well of a turn without delegated threads.
pub(crate) const EMPTY: &str = "No parallel agents in this turn";

impl Title {
    /// The harness's raw words as every surface shows a delegated
    /// thread's title ([`crate::thread_index::agent_title`]): on one line,
    /// plain text with controls made visible, untitled when blank.
    pub(crate) fn of(raw: &str) -> Self {
        match crate::thread_index::agent_title(raw) {
            Some(text) => Self {
                text,
                untitled: false,
            },
            None => Self {
                text: UNTITLED.into(),
                untitled: true,
            },
        }
    }
}

/// A file a delegated thread works on, when the app knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct File {
    pub(crate) path: String,
    pub(crate) editing: bool,
}

/// One row of the well.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WellRow {
    /// The conversation item of the delegation (its controls' ids).
    pub(crate) item: usize,
    pub(crate) title: Title,
    pub(crate) harness: Harness,
    pub(crate) state: CardState,
    pub(crate) elapsed: String,
    pub(crate) file: Option<File>,
}

/// The meter's pill for one row, from its state's token as the sidebar's
/// marks take it: every ending that is not plainly done or plainly failed
/// has its own pill, so none is told only by being grey.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Tone {
    Attention,
    Done,
    Failed,
    Running,
    /// Stopped at a limit: the attention token, drawn hollow.
    Limited,
    /// Declined by the harness: the neutral token, drawn hollow.
    Declined,
    /// Cancelled: the neutral token, filled.
    Cancelled,
    /// Interrupted, or ended in a way the app does not know.
    Quiet,
}

/// Every tone in the order the bar and the words take them.
pub(crate) const TONES: [Tone; 8] = [
    Tone::Done,
    Tone::Attention,
    Tone::Running,
    Tone::Failed,
    Tone::Declined,
    Tone::Limited,
    Tone::Cancelled,
    Tone::Quiet,
];

impl Tone {
    pub(crate) fn of(state: CardState) -> Self {
        match state {
            CardState::Asked | CardState::Waiting => Self::Attention,
            CardState::Done => Self::Done,
            CardState::Failed | CardState::Refused => Self::Failed,
            CardState::Starting | CardState::Working | CardState::Stopping => Self::Running,
            CardState::Limited => Self::Limited,
            CardState::Declined => Self::Declined,
            CardState::Cancelled => Self::Cancelled,
            CardState::Stopped | CardState::Ended => Self::Quiet,
        }
    }

    /// The word for rows in this tone: "2 failed".
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Attention => "waiting",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Running => "working",
            Self::Limited => "hit a limit",
            Self::Declined => "declined",
            Self::Cancelled => "cancelled",
            Self::Quiet => "ended",
        }
    }
}

/// Up to this many rows the meter is one pill each.
pub(crate) const PILLS: usize = 6;

/// The header's meter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Meter {
    /// No rows: no meter.
    None,
    /// One pill per row, in the rows' order.
    Pills(Vec<Tone>),
    /// One bar of fixed width, a segment per tone in proportion to its
    /// count: done, attention, running, failed, then quiet.
    Bar(Vec<(Tone, usize)>),
}

/// What the header counts: the rows, the done ones, each row's tone in
/// order for a well of up to [`PILLS`], and how many take each tone. A
/// long well is counted from the cohort's kept counts, not its rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) count: usize,
    pub(crate) done: usize,
    pub(crate) rows: Vec<Tone>,
    pub(crate) tones: HashMap<Tone, usize>,
}

impl Tally {
    /// Every row's state, in the rows' order.
    pub(crate) fn of(states: &[CardState]) -> Self {
        let mut tally = Self::default();
        for &state in states {
            tally.rows.push(Tone::of(state));
            tally.add(state, 1);
        }
        tally
    }

    /// `count` more rows in `state`.
    pub(crate) fn add(&mut self, state: CardState, count: usize) {
        self.count += count;
        if state == CardState::Done {
            self.done += count;
        }
        *self.tones.entry(Tone::of(state)).or_default() += count;
    }
}

pub(crate) fn meter(tally: &Tally) -> Meter {
    match tally.count {
        0 => Meter::None,
        count if count <= PILLS && tally.rows.len() == count => Meter::Pills(tally.rows.clone()),
        _ => Meter::Bar(
            TONES
                .into_iter()
                .filter_map(|tone| {
                    tally
                        .tones
                        .get(&tone)
                        .filter(|&&count| count > 0)
                        .map(|&count| (tone, count))
                })
                .collect(),
        ),
    }
}

/// The header's words: `4 parallel agents`, `· 2/4 done`, and an overlap
/// note when two running rows edit one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Copy {
    pub(crate) title: String,
    pub(crate) ratio: String,
    /// What is not plainly going well, in words ([`issues`]).
    pub(crate) issues: Option<String>,
    pub(crate) overlap: Option<String>,
}

pub(crate) fn copy(tally: &Tally, overlaps: &[String]) -> Copy {
    let (count, done) = (tally.count, tally.done);
    let noun = if count == 1 {
        "parallel agent"
    } else {
        "parallel agents"
    };
    let overlap = match overlaps {
        [] => None,
        [one] => Some(format!(
            "· {} overlap",
            super::path::middle(one, super::path::ROW_PATH)
        )),
        many => Some(format!("· {} file overlaps", many.len())),
    };
    Copy {
        title: format!("{count} {noun}"),
        ratio: format!("· {done}/{count} done"),
        issues: issues(tally),
        overlap,
    }
}

/// The groups that are not plainly going well, most urgent first, in
/// words beside the meter: `· 2 failed · 1 declined`. At most three; more
/// read as `· …`, so the line stays short.
pub(crate) fn issues(tally: &Tally) -> Option<String> {
    const SHOWN: usize = 3;
    let groups: Vec<String> = [
        Tone::Attention,
        Tone::Failed,
        Tone::Declined,
        Tone::Limited,
        Tone::Cancelled,
    ]
    .into_iter()
    .filter_map(|tone| {
        let count = tally.tones.get(&tone).copied().filter(|&count| count > 0)?;
        Some(format!("· {count} {}", tone.word()))
    })
    .collect();
    if groups.is_empty() {
        return None;
    }
    let mut line = groups
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    if groups.len() > SHOWN {
        line.push_str(" · …");
    }
    Some(line)
}

/// What the meter says to assistive technology: every non-empty group's
/// count, "1 done, 1 working, 2 failed".
pub(crate) fn spoken(tally: &Tally) -> String {
    TONES
        .into_iter()
        .filter_map(|tone| {
            let count = tally.tones.get(&tone).copied().filter(|&count| count > 0)?;
            Some(format!("{count} {}", tone.word()))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The paths two or more unfinished rows are editing, in the rows' order.
pub(crate) fn overlaps<'a>(
    rows: impl IntoIterator<Item = (CardState, Option<&'a File>)>,
) -> Vec<String> {
    let mut counts = HashMap::<&str, usize>::new();
    let mut order = Vec::new();
    for (state, file) in rows {
        let unfinished = matches!(Tone::of(state), Tone::Attention | Tone::Running);
        if let Some(file) = file.filter(|file| file.editing && unfinished) {
            let count = counts.entry(file.path.as_str()).or_default();
            *count += 1;
            if *count == 2 {
                order.push(file.path.clone());
            }
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(state: CardState, file: Option<(&str, bool)>) -> WellRow {
        WellRow {
            item: 0,
            title: Title::of("Check"),
            harness: Harness::Codex,
            state,
            elapsed: "3s".into(),
            file: file.map(|(path, editing)| File {
                path: path.into(),
                editing,
            }),
        }
    }

    #[test]
    fn a_blank_title_is_untitled_and_white_space_folds() {
        let cases = [
            ("  Scan   unused\nexports ", "Scan unused exports", false),
            ("   \t\n", UNTITLED, true),
            ("   \n\t  ", UNTITLED, true),
            ("", UNTITLED, true),
            (
                "<script>alert(1)</script> **bold** &amp;",
                "<script>alert(1)</script> **bold** &amp;",
                false,
            ),
            ("a\u{202e}b", "a⟨U+202E⟩b", false),
            ("J", "J", false),
            ("مراجعة ترتيب", "مراجعة ترتيب", false),
            ("123 שלום", "123 שלום", false),
            ("Đặng Thị — مراجعة", "Đặng Thị — مراجعة", false),
        ];
        for (raw, text, untitled) in cases {
            assert_eq!(
                Title::of(raw),
                Title {
                    text: text.into(),
                    untitled,
                },
                "{raw:?}"
            );
            // The sidebar, the shelf and the crumb read the same words.
            assert_eq!(
                crate::thread_index::agent_title(raw).unwrap_or_else(|| UNTITLED.into()),
                text
            );
        }
    }

    #[test]
    fn the_meter_is_pills_up_to_six_and_one_bar_after() {
        use CardState::{Done, Failed, Waiting, Working};
        assert_eq!(meter(&Tally::of(&[])), Meter::None);
        assert_eq!(meter(&Tally::of(&[Done])), Meter::Pills(vec![Tone::Done]));
        assert_eq!(
            meter(&Tally::of(&[Working, Waiting, Done, Failed, Done, Working])),
            Meter::Pills(vec![
                Tone::Running,
                Tone::Attention,
                Tone::Done,
                Tone::Failed,
                Tone::Done,
                Tone::Running
            ])
        );
        let many: Vec<_> = [Working; 10]
            .into_iter()
            .chain([Done; 6])
            .chain([Waiting, Failed])
            .collect();
        assert_eq!(
            meter(&Tally::of(&many)),
            Meter::Bar(vec![
                (Tone::Done, 6),
                (Tone::Attention, 1),
                (Tone::Running, 10),
                (Tone::Failed, 1)
            ])
        );
    }

    #[test]
    fn the_header_names_what_is_not_going_well_and_says_every_count() {
        use CardState::{Cancelled, Declined, Done, Failed, Limited, Waiting, Working};
        let tally = Tally::of(&[Done, Working, Failed, Failed, Declined]);
        assert_eq!(
            copy(&tally, &[]).issues.as_deref(),
            Some("· 2 failed · 1 declined")
        );
        assert_eq!(spoken(&tally), "1 done, 1 working, 2 failed, 1 declined");
        assert_eq!(copy(&Tally::of(&[Done, Working]), &[]).issues, None);
        // At most three groups: the rest read as an ellipsis.
        let many = Tally::of(&[Waiting, Failed, Declined, Limited, Cancelled]);
        assert_eq!(
            issues(&many).as_deref(),
            Some("· 1 waiting · 1 failed · 1 declined · …")
        );
    }

    #[test]
    fn the_endings_that_are_not_done_or_failed_each_have_their_own_pill() {
        use CardState::{Cancelled, Declined, Failed, Limited};
        let tones: Vec<_> = [Failed, Declined, Cancelled, Limited]
            .into_iter()
            .map(Tone::of)
            .collect();
        for (index, a) in tones.iter().enumerate() {
            for b in &tones[index + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn the_header_counts_in_the_right_number() {
        assert_eq!(
            copy(&Tally::of(&[CardState::Done]), &[]),
            Copy {
                title: "1 parallel agent".into(),
                ratio: "· 1/1 done".into(),
                issues: None,
                overlap: None,
            }
        );
        let four = [
            CardState::Done,
            CardState::Working,
            CardState::Waiting,
            CardState::Done,
        ];
        let copied = copy(
            &Tally::of(&four),
            &["crates/app/src/theme/tokens/dark.rs".into()],
        );
        assert_eq!(copied.title, "4 parallel agents");
        assert_eq!(copied.ratio, "· 2/4 done");
        assert_eq!(
            copied.overlap.as_deref(),
            Some("· …/tokens/dark.rs overlap")
        );
        let two = copy(&Tally::of(&four), &["a.rs".into(), "b.rs".into()]);
        assert_eq!(two.overlap.as_deref(), Some("· 2 file overlaps"));
    }

    #[test]
    fn only_unfinished_edits_of_one_path_overlap() {
        let rows = [
            row(CardState::Working, Some(("dark.rs", true))),
            row(CardState::Waiting, Some(("dark.rs", true))),
            row(CardState::Done, Some(("light.rs", true))),
            row(CardState::Working, Some(("light.rs", true))),
            row(CardState::Working, Some(("read.rs", false))),
            row(CardState::Working, Some(("read.rs", false))),
        ];
        let pairs = rows.iter().map(|row| (row.state, row.file.as_ref()));
        assert_eq!(overlaps(pairs), vec!["dark.rs".to_owned()]);
    }
}
