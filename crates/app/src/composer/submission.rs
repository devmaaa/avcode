//! The composer keeps the entire draft, including text above the send limit.

use avcode_events::{RejectionKind, RequestId};

pub(crate) const MAX_BYTES: usize = avcode_events::MAX_PROMPT_BYTES;

pub(crate) fn too_long(bytes: usize) -> bool {
    bytes > MAX_BYTES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_counts_utf8_bytes_without_rewriting_the_draft() {
        let mut draft = "語".repeat(1_000_000);
        assert!(too_long(draft.len()));
        draft.replace_range(..3, "文");
        draft.replace_range(draft.len() - 3.., "字");
        assert!(draft.starts_with('文') && draft.ends_with('字'));
        assert!(!too_long(MAX_BYTES));
        assert!(too_long(MAX_BYTES + 1));
        assert!(!too_long(draft[..6].len()));
    }
}

/// A person’s message awaits a tagged receipt. Only scripted history seeding is untagged.
#[derive(Default)]
pub(crate) enum Submission {
    #[default]
    Idle,
    Sending {
        text: String,
        request: RequestId,
        keep: bool,
    },
    Seed,
}

impl Submission {
    pub(crate) fn start(&mut self, text: String, request: Option<RequestId>) -> bool {
        if self.pending() {
            return false;
        }
        *self = match request {
            Some(request) => Self::Sending {
                text,
                request,
                keep: false,
            },
            None => Self::Seed,
        };
        true
    }

    pub(crate) fn pending(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub(crate) fn keep_draft(&mut self) {
        if let Self::Sending { keep, .. } = self {
            *keep = true;
        }
    }

    pub(crate) fn accept(&mut self, request: RequestId) -> Option<(String, bool)> {
        self.finish(request)
    }

    pub(crate) fn reject(&mut self, request: RequestId) -> Option<String> {
        self.finish(request).map(|(text, _)| text)
    }

    fn finish(&mut self, response: RequestId) -> Option<(String, bool)> {
        if !matches!(self, Self::Sending { request, .. } if *request == response) {
            return None;
        }
        match std::mem::take(self) {
            Self::Sending { text, keep, .. } => Some((text, keep)),
            _ => None,
        }
    }

    pub(crate) fn finish_seed(&mut self) -> bool {
        if !matches!(self, Self::Seed) {
            return false;
        }
        *self = Self::Idle;
        true
    }
}

#[derive(Default)]
pub(crate) enum Stop {
    #[default]
    Idle,
    Requested(RequestId),
    AwaitingEnd,
}

impl Stop {
    pub(crate) fn begin(&mut self, request: RequestId) -> bool {
        if self.active() {
            return false;
        }
        *self = Self::Requested(request);
        true
    }

    pub(crate) fn active(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub(crate) fn accept(&mut self, request: RequestId) -> bool {
        self.reply(request, Self::AwaitingEnd)
    }

    pub(crate) fn reject(&mut self, request: RequestId, kind: RejectionKind) -> bool {
        let next = if kind == RejectionKind::TurnFinishing {
            Self::AwaitingEnd
        } else {
            Self::Idle
        };
        self.reply(request, next)
    }

    fn reply(&mut self, request: RequestId, next: Self) -> bool {
        if !matches!(self, Self::Requested(pending) if *pending == request) {
            return false;
        }
        *self = next;
        true
    }

    pub(crate) fn end(&mut self) {
        *self = Self::Idle;
    }
}

pub(crate) fn stop_notice(kind: RejectionKind) -> Option<&'static str> {
    (!matches!(
        kind,
        RejectionKind::TurnFinishing | RejectionKind::NoTurnRunning
    ))
    .then(|| crate::rejection::notice(kind, crate::rejection::Scope::Thread))
    .flatten()
}

#[cfg(test)]
mod transitions {
    use super::*;

    #[test]
    fn each_submission_settles_once_in_either_reply_order() {
        for (accept_first, keep) in [(true, false), (true, true), (false, false), (false, true)] {
            check_submission(accept_first, keep);
        }
    }

    fn check_submission(accept_first: bool, keep: bool) {
        let id = RequestId(1);
        let other = RequestId(2);
        let mut submission = Submission::default();
        assert!(submission.start("First".into(), Some(id)));
        if keep {
            submission.keep_draft();
        }
        assert!(!submission.start("Second".into(), Some(other)));
        assert!(submission.accept(other).is_none());
        assert!(submission.reject(other).is_none());
        if accept_first {
            assert_eq!(submission.accept(id), Some(("First".into(), keep)));
            assert!(submission.reject(id).is_none());
        } else {
            assert_eq!(submission.reject(id).as_deref(), Some("First"));
            assert!(submission.accept(id).is_none());
        }
        assert!(submission.start("Second".into(), Some(other)));
        assert!(submission.accept(id).is_none());
        assert!(submission.reject(id).is_none());
        assert_eq!(submission.accept(other), Some(("Second".into(), false)));
    }

    #[test]
    fn stop_receipts_and_turn_ends_settle_in_any_order() {
        let id = RequestId(1);
        let other = RequestId(2);
        for (rejection, waits) in [
            (None, true),
            (Some(RejectionKind::TurnFinishing), true),
            (Some(RejectionKind::NoTurnRunning), false),
            (Some(RejectionKind::Storage), false),
        ] {
            for end_first in [false, true] {
                check_stop(id, other, rejection, waits, end_first);
            }
        }
        assert!(stop_notice(RejectionKind::TurnFinishing).is_none());
        assert!(stop_notice(RejectionKind::NoTurnRunning).is_none());
    }

    fn check_stop(
        id: RequestId,
        other: RequestId,
        rejection: Option<RejectionKind>,
        waits: bool,
        end_first: bool,
    ) {
        let mut stop = Stop::default();
        assert!(stop.begin(id));
        assert!(!stop.begin(other));
        assert!(!stop.accept(other));
        assert!(!stop.reject(other, RejectionKind::Storage));
        if end_first {
            stop.end();
            assert!(stop.begin(other));
        }
        let matched = match rejection {
            None => stop.accept(id),
            Some(kind) => stop.reject(id, kind),
        };
        assert_eq!(matched, !end_first);
        assert_eq!(stop.active(), waits || end_first);
        assert!(!stop.accept(id));
        assert!(!stop.reject(id, RejectionKind::Storage));
        stop.end();
        assert!(!stop.active());
    }
}
