//! What Copy thread says under the composer, and when it stops being true.

use crate::clipboard::Stamp;

pub(crate) const COPYING: &str = "Copying the thread…";
pub(crate) const COPIED: &str = "Thread copied.";
pub(crate) const UNREAD: &str =
    "The thread was not copied: its history could not be read. Copy thread again.";
pub(crate) const SUPERSEDED: &str =
    "The thread was not copied: the clipboard changed while it was read. Copy thread again.";
const TOO_LARGE: &str = "This thread is too large to copy whole.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyNotice {
    Copying,
    /// The copy is on the clipboard, which was as `Stamp` says right after.
    Copied(Stamp),
    /// Something else was copied while the thread was read.
    Superseded,
    /// The thread's history could not be read.
    Unread,
    /// The finished Markdown would exceed the clipboard budget.
    TooLarge,
}

impl CopyNotice {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::Copying => COPYING,
            Self::Copied(_) => COPIED,
            Self::Superseded => SUPERSEDED,
            Self::Unread => UNREAD,
            Self::TooLarge => TOO_LARGE,
        }
    }

    /// The notice left once the person sends a prompt: the thread now holds
    /// more than any finished copy, so only a copy still running speaks.
    pub(crate) fn after_prompt(self) -> Option<Self> {
        (self == Self::Copying).then_some(self)
    }

    /// The notice left once the clipboard is as `now` says: a copy that is
    /// no longer on the clipboard is not announced as copied.
    pub(crate) fn after_clipboard(self, now: Stamp) -> Option<Self> {
        match self {
            Self::Copied(then) if then != now => None,
            notice => Some(notice),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_copy_notice_ends_with_the_next_prompt_or_copy() {
        let stamp = |writes| Stamp::for_tests(writes, Some(7));
        let copied = CopyNotice::Copied(stamp(1));
        for (notice, prompt) in [
            (CopyNotice::Copying, Some(CopyNotice::Copying)),
            (copied, None),
            (CopyNotice::Superseded, None),
            (CopyNotice::Unread, None),
            (CopyNotice::TooLarge, None),
        ] {
            assert_eq!(notice.after_prompt(), prompt, "{notice:?}");
        }
        assert_eq!(copied.after_clipboard(stamp(1)), Some(copied));
        assert_eq!(copied.after_clipboard(stamp(2)), None);
        assert_eq!(
            CopyNotice::Copied(Stamp::for_tests(1, Some(7)))
                .after_clipboard(Stamp::for_tests(1, Some(8))),
            None
        );
        assert_eq!(
            CopyNotice::Superseded.after_clipboard(stamp(2)),
            Some(CopyNotice::Superseded)
        );
    }

    /// The tab's reducer applies the rule: a prompt the thread records
    /// ends a finished copy's words and keeps a running copy's.
    #[test]
    fn the_next_prompt_clears_a_finished_copy_notice_on_the_tab() {
        use avcode_events::{DriverSpec, Seq, ThreadEvent, ThreadId, ThreadInfo, ThreadLogEntry};
        let mut tab = crate::thread_tab::ThreadTab::new(
            ThreadInfo {
                id: ThreadId::new("copied"),
                parent: None,
                driver: DriverSpec::Scripted {
                    script: "reply".into(),
                },
            },
            false,
        );
        for (seq, notice, left) in [
            (1, CopyNotice::Copied(Stamp::for_tests(1, None)), None),
            (2, CopyNotice::Superseded, None),
            (3, CopyNotice::Copying, Some(CopyNotice::Copying)),
        ] {
            tab.copy_status = Some(notice);
            let entry = ThreadLogEntry {
                seq: Seq(seq),
                time_ms: 0,
                event: ThreadEvent::UserMessage {
                    text: "Next".into(),
                },
            };
            tab.apply_live(&entry, |_| {});
            assert_eq!(tab.copy_status, left, "{notice:?}");
        }
    }
}
