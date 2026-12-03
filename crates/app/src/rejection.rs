//! Person-facing notices for rejected engine commands.

use avcode_events::RejectionKind;

pub(crate) const ENGINE_STOPPED: &str =
    "The engine stopped. Restart avcode to send messages. Your draft is still here.";
pub(crate) const REPLAY_GAP: &str = "Thread history is incomplete. Retry opening this thread.";

#[derive(Clone, Copy)]
pub(crate) enum Scope {
    Thread,
    Start,
    StartChild,
}

pub(crate) fn notice(kind: RejectionKind, scope: Scope) -> Option<&'static str> {
    use RejectionKind::*;

    Some(match (kind, scope) {
        (PermissionNotWaiting | PermissionReviewChanged | QuestionNotWaiting, _) => return None,
        (InvalidQuestionAnswer, _) => "Choose an offered option or enter a valid answer.",
        (ThreadNotFound, Scope::StartChild) => {
            "The parent thread is unavailable. Go back and choose another thread."
        }
        (ThreadNotFound, _) => "This thread is unavailable. Choose another thread.",
        (ThreadArchived, _) => "Restore the thread from Archive before continuing.",
        (SubtreeTurnRunning, _) => {
            "Wait for this thread and its child threads to finish or stop them, then try again."
        }
        (TurnRunning, _) => "A turn is already running. Wait for it to finish or stop it.",
        (PromptStopped, _) => "Stopped before sending. Your message is still here.",
        (NoTurnRunning, _) => "The turn has already ended.",
        (TurnFinishing, _) => "The turn is finishing.",
        (WorkingFolderRequired, Scope::Start | Scope::StartChild) => {
            "Choose a working folder before starting the thread."
        }
        (WorkingFolderUnusable, Scope::Start | Scope::StartChild) => {
            "The working folder is unavailable. Choose a folder and try again."
        }
        (WorkingFolderRequired, _) => "Start a new thread and choose a working folder.",
        (WorkingFolderUnusable, _) => {
            "Check that the working folder still exists, or start a thread in a different folder."
        }
        (HarnessNotReady, _) => {
            "This harness isn’t ready. Check that it’s installed and signed in, then refresh the harness list."
        }
        (HarnessUpdateNeeded, _) => {
            "Update needed. Update this harness, then refresh the harness list."
        }
        (PermissionModeUnsupported, _) => {
            "This permission mode is unavailable. Choose a narrower mode and try again."
        }
        (Storage, Scope::Start | Scope::StartChild) => {
            "Couldn’t save the thread. Check that avcode can write to its data folder and try again."
        }
        (Storage, Scope::Thread) => {
            "Couldn’t read or save the thread. Check avcode’s data folder and try again."
        }
        (Busy, _) => "avcode is busy. Try the read again.",
        (ModelChoiceInvalid, _) => {
            "This model or reasoning level can’t be passed to the harness. Choose another one."
        }
        (TitleTooLong, _) => "This title is too long. Shorten it and try again.",
        (ReplayGap, _) => REPLAY_GAP,
        (Other, _) => "Something went wrong, so try again.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! notice_tests {
        ($($name:ident: $kind:ident, $scope:ident, $notice:expr;)*) => {
            $(
                #[test]
                fn $name() {
                    assert_eq!(notice(RejectionKind::$kind, Scope::$scope), $notice);
                }
            )*
        };
    }

    notice_tests! {
        missing_parent: ThreadNotFound, StartChild, Some("The parent thread is unavailable. Go back and choose another thread.");
        missing_thread: ThreadNotFound, Thread, Some("This thread is unavailable. Choose another thread.");
        running_turn: TurnRunning, Thread, Some("A turn is already running. Wait for it to finish or stop it.");
        ended_turn: NoTurnRunning, Thread, Some("The turn has already ended.");
        answered_permission: PermissionNotWaiting, Thread, None;
        missing_folder: WorkingFolderRequired, Start, Some("Choose a working folder before starting the thread.");
        unusable_folder: WorkingFolderUnusable, Start, Some("The working folder is unavailable. Choose a folder and try again.");
        unavailable_harness: HarnessNotReady, Start, Some("This harness isn’t ready. Check that it’s installed and signed in, then refresh the harness list.");
        unsupported_mode: PermissionModeUnsupported, Thread, Some("This permission mode is unavailable. Choose a narrower mode and try again.");
        storage_when_starting: Storage, Start, Some("Couldn’t save the thread. Check that avcode can write to its data folder and try again.");
        other: Other, Thread, Some("Something went wrong, so try again.");
    }
}
