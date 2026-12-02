//! The one rule every path that can allow a waiting permission request
//! asks: the deck card's buttons, its shortcuts, Needs you and
//! the send guard. A request can be allowed only when everything that will
//! run has been loaded and shown to the person in this session. Not knowing
//! whether it is complete counts as not complete. Refusing never asks this
//! rule: it always works.

use std::time::{Duration, Instant};

use avcode_events::PermissionIssue;

use super::version::Version;

/// Time to read a new or changed request before allowing it.
pub(crate) const SETTLING_TIME: Duration = Duration::from_millis(350);

/// What is known of the tool call the request names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Call {
    /// In the loaded copy, with every update the log holds for it.
    Loaded,
    /// The page that holds it is still being read.
    Loading,
    /// Not in what was read, or the log has a gap where part of it could be.
    #[default]
    Unknown,
    /// Loaded, but what it carries does not say what will run: a command
    /// approval with no command, or an action of a shape avcode cannot
    /// describe (`subject::call_fact`).
    Undescribed(PermissionIssue),
}

/// What the log entry kept of the call's input and proposed change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Input {
    /// All of it.
    Whole,
    /// Part was left out for size and has been read back in full, for the
    /// call's fields as they are now.
    ReadBack,
    /// Part was left out for size and is being read back.
    Loading,
    /// Part was left out for size and was never saved or could not be read.
    Unavailable,
    /// Part was left out for size, and this place does not read it back.
    Elsewhere,
}

/// What the person has seen of the review as it is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    /// Drawn without folding anything away, or opened in full.
    Whole,
    /// Drawn with its middle folded away.
    Shortened,
    Offscreen,
    Settling,
    /// Not drawn as it is now: never, or before it changed.
    No,
    Stale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Facts {
    pub(crate) call: Call,
    pub(crate) input: Input,
    pub(crate) shown: Shown,
}

/// Why a request cannot be allowed now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Blocked {
    CallLoading,
    CallUnknown,
    CallUndescribed(PermissionIssue),
    InputLoading,
    InputUnavailable,
    InputElsewhere,
    Shortened,
    Offscreen,
    Settling,
    NotShown,
    Changed,
}

/// The rule. `Ok` only when the call is loaded, its input is whole (or
/// was read back whole) and the person has seen all of it as it is now.
pub(crate) fn may_allow(facts: Facts) -> Result<(), Blocked> {
    match facts.call {
        Call::Loaded => {}
        Call::Loading => return Err(Blocked::CallLoading),
        Call::Unknown => return Err(Blocked::CallUnknown),
        Call::Undescribed(issue) => return Err(Blocked::CallUndescribed(issue)),
    }
    match facts.input {
        Input::Whole | Input::ReadBack => {}
        Input::Loading => return Err(Blocked::InputLoading),
        Input::Unavailable => return Err(Blocked::InputUnavailable),
        Input::Elsewhere => return Err(Blocked::InputElsewhere),
    }
    match facts.shown {
        Shown::Whole => Ok(()),
        Shown::Shortened => Err(Blocked::Shortened),
        Shown::Offscreen => Err(Blocked::Offscreen),
        Shown::Settling => Err(Blocked::Settling),
        Shown::No => Err(Blocked::NotShown),
        Shown::Stale => Err(Blocked::Changed),
    }
}

impl Blocked {
    pub(crate) fn display_inline(self) -> bool {
        !matches!(self, Self::Changed | Self::Settling)
    }

    /// Why Allow takes no input, in the words the card shows under the
    /// review.
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::CallLoading => {
                "Loading the permission details. Allow waits until all of it is shown; \
                 you can deny it now."
            }
            Self::CallUnknown => {
                "The whole tool call couldn’t be verified. You can deny this request."
            }
            Self::CallUndescribed(issue) => undescribed_words(issue),
            Self::InputLoading => super::review::WITHHELD_LOADING,
            Self::InputUnavailable => super::WITHHELD_UNAVAILABLE,
            Self::InputElsewhere => super::WITHHELD_OPEN_THREAD,
            Self::Shortened => {
                "Part of this request is folded away. Show the full input before allowing; \
                 you can deny it now."
            }
            Self::Offscreen => "Allow waits until the entire review is visible.",
            Self::Settling => "The allowing choices are settling.",
            Self::Changed => "This request changed. Review the current input before allowing.",
            Self::NotShown => "Allow waits until this request is shown; you can deny it now.",
        }
    }
}

fn undescribed_words(issue: PermissionIssue) -> &'static str {
    macro_rules! guidance {
        ($reason:literal) => {
            concat!(
                $reason,
                " You can safely refuse. The harness may ask again. Stop ends the turn."
            )
        };
    }
    match issue {
        PermissionIssue::MissingCommand => guidance!("The harness left out the command."),
        PermissionIssue::MissingFolder => guidance!("The harness left out the working folder."),
        PermissionIssue::MissingFile => guidance!("The harness left out the file."),
        PermissionIssue::MissingToolName => guidance!("The harness left out the tool’s name."),
        PermissionIssue::MissingToolCall => {
            guidance!("avcode couldn’t match this request to one running tool.")
        }
        PermissionIssue::MissingInput => {
            guidance!("The harness left out details of what will run.")
        }
        PermissionIssue::MissingUrl => guidance!("The harness left out the web address."),
        PermissionIssue::Invalid => {
            guidance!("avcode couldn’t verify the details from the harness.")
        }
        PermissionIssue::Unsupported => guidance!("avcode doesn’t know this kind of request yet."),
    }
}

/// What a surface drew and what was visible without scrolling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Presentation {
    pub(crate) whole: bool,
    pub(crate) all_visible: bool,
}

impl Presentation {
    pub(crate) const fn new(whole: bool, all_visible: bool) -> Self {
        Self { whole, all_visible }
    }
}

/// One version as drawn by its surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Presented {
    version: Version,
    presentation: Presentation,
    reviewable: bool,
    changed: bool,
    ready_at: Option<Instant>,
}

impl Presented {
    pub(super) fn new(
        version: Version,
        previous: Option<Self>,
        presentation: Presentation,
        reviewable: bool,
        now: Instant,
    ) -> Self {
        let same_version = previous.filter(|previous| previous.version == version);
        let mut shown = Self {
            version,
            presentation,
            reviewable,
            changed: previous
                .is_some_and(|previous| previous.changed || previous.version != version),
            ready_at: None,
        };
        if shown.live() {
            shown.ready_at = same_version
                .and_then(|previous| previous.ready_at)
                .or(Some(now + SETTLING_TIME));
        }
        shown
    }

    pub(crate) fn changed(self) -> bool {
        self.changed
    }

    pub(crate) fn ready_at(self) -> Option<Instant> {
        self.ready_at
    }

    pub(crate) fn with_review(self, whole: bool, all_visible: bool, now: Instant) -> Self {
        Self::new(
            self.version,
            Some(self),
            Presentation::new(whole, all_visible),
            self.reviewable,
            now,
        )
    }

    pub(crate) fn moved(mut self, now: Instant) -> Self {
        if self.live() {
            self.ready_at = Some(now + SETTLING_TIME);
        }
        self
    }

    fn live(self) -> bool {
        self.reviewable && self.presentation.whole && self.presentation.all_visible
    }

    pub(super) fn shown(drawn: Option<Self>, version: Option<Version>, now: Instant) -> Shown {
        match drawn {
            Some(drawn) if Some(drawn.version) != version => Shown::Stale,
            Some(drawn) if !drawn.presentation.whole => Shown::Shortened,
            Some(drawn) if !drawn.presentation.all_visible => Shown::Offscreen,
            Some(drawn) if !drawn.reviewable => Shown::No,
            Some(drawn) if drawn.ready_at.is_some_and(|at| now < at) => Shown::Settling,
            Some(_) => Shown::Whole,
            None => Shown::No,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_visibility_starts_a_new_interval_on_the_same_version() {
        let version = Version::of(&"command").unwrap();
        let now = Instant::now();
        let shown = Presented::new(version, None, Presentation::new(true, true), true, now);
        let hidden = shown.with_review(true, false, now + SETTLING_TIME);
        assert_eq!(hidden.ready_at(), None);
        let visible_again = now + SETTLING_TIME * 2;
        let shown_again = hidden.with_review(true, true, visible_again);
        assert_eq!(shown_again.ready_at(), Some(visible_again + SETTLING_TIME));
        assert_eq!(
            Presented::shown(Some(shown_again), Some(version), visible_again),
            Shown::Settling
        );
    }

    #[test]
    fn only_a_loaded_whole_and_wholly_shown_request_can_be_allowed() {
        let ok = Facts {
            call: Call::Loaded,
            input: Input::Whole,
            shown: Shown::Whole,
        };
        let call = |call| Facts { call, ..ok };
        let input = |input| Facts { input, ..ok };
        let shown = |shown| Facts { shown, ..ok };
        let cases = [
            (ok, Ok(())),
            (input(Input::ReadBack), Ok(())),
            (call(Call::Loading), Err(Blocked::CallLoading)),
            (call(Call::Unknown), Err(Blocked::CallUnknown)),
            (input(Input::Loading), Err(Blocked::InputLoading)),
            (input(Input::Unavailable), Err(Blocked::InputUnavailable)),
            (input(Input::Elsewhere), Err(Blocked::InputElsewhere)),
            (shown(Shown::Shortened), Err(Blocked::Shortened)),
            (shown(Shown::Offscreen), Err(Blocked::Offscreen)),
            (shown(Shown::Settling), Err(Blocked::Settling)),
            (shown(Shown::No), Err(Blocked::NotShown)),
            (shown(Shown::Stale), Err(Blocked::Changed)),
            // The first unknown fact decides, and none is excused by another.
            (
                Facts {
                    call: Call::Unknown,
                    input: Input::ReadBack,
                    shown: Shown::Whole,
                },
                Err(Blocked::CallUnknown),
            ),
            (
                Facts {
                    call: Call::Loaded,
                    input: Input::Loading,
                    shown: Shown::Shortened,
                },
                Err(Blocked::InputLoading),
            ),
        ];
        for (facts, expected) in cases {
            assert_eq!(may_allow(facts), expected, "{facts:?}");
        }
    }

    #[test]
    fn a_review_counts_as_shown_only_as_it_was_drawn() {
        let first = Version::of(&"printf old").unwrap();
        let second = Version::of(&"printf new").unwrap();
        let now = Instant::now();
        let drawn = Presented::new(first, None, Presentation::new(true, true), true, now);
        assert_eq!(
            Presented::shown(Some(drawn), Some(first), now + SETTLING_TIME),
            Shown::Whole
        );
        assert_eq!(
            Presented::shown(Some(drawn), Some(second), now),
            Shown::Stale
        );
        assert_eq!(Presented::shown(None, Some(first), now), Shown::No);
        let replacement = Presented::new(
            second,
            Some(drawn),
            Presentation::new(true, true),
            true,
            now,
        );
        assert_eq!(
            Presented::shown(Some(replacement), Some(second), now),
            Shown::Settling
        );
        assert_eq!(
            Presented::shown(Some(replacement), Some(second), now + SETTLING_TIME),
            Shown::Whole
        );
        let folded = Presented::new(
            second,
            Some(drawn),
            Presentation::new(false, true),
            true,
            now,
        );
        assert!(folded.changed());
        assert_eq!(
            Presented::shown(Some(folded), Some(second), now + SETTLING_TIME),
            Shown::Shortened
        );
    }
}

#[cfg(test)]
#[test]
fn completing_a_preview_restarts_settling_even_without_a_new_version() {
    let version = Version::of(&"same saved tool entry").unwrap();
    let first = Instant::now();
    let later = first + SETTLING_TIME;
    let preview = Presented::new(version, None, Presentation::new(true, true), false, first);
    let whole = Presented::new(
        version,
        Some(preview),
        Presentation::new(true, true),
        true,
        later,
    );
    assert_ne!(
        Presented::shown(Some(whole), Some(version), later),
        Shown::Whole
    );
    assert_eq!(
        Presented::shown(Some(whole), Some(version), later + SETTLING_TIME),
        Shown::Whole
    );
}

#[cfg(test)]
#[test]
fn visibility_and_moving_controls_restart_the_same_timer() {
    let version = Version::of(&"review").unwrap();
    let now = Instant::now();

    for (whole, visible, expected) in [
        (true, false, Shown::Offscreen),
        (false, true, Shown::Shortened),
        (false, false, Shown::Shortened),
        (true, true, Shown::Whole),
    ] {
        let drawn = Presented::new(version, None, Presentation::new(whole, visible), true, now);
        assert_eq!(
            Presented::shown(Some(drawn), Some(version), now + SETTLING_TIME),
            expected
        );
        let reloaded = Presented::new(
            version,
            Some(drawn),
            Presentation::new(true, true),
            true,
            now + SETTLING_TIME,
        );
        let later = now + SETTLING_TIME * 2;
        assert_eq!(
            Presented::shown(Some(reloaded), Some(version), later),
            Shown::Whole
        );
        let moved = reloaded.moved(later);
        assert_eq!(
            Presented::shown(Some(moved), Some(version), later),
            Shown::Settling
        );
        assert_eq!(
            Presented::shown(Some(moved), Some(version), later + SETTLING_TIME),
            Shown::Whole
        );
    }
}
