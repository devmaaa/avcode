//! What Return in a thread's composer does, decided from the thread's state.

/// Said under the composer when Return finds a turn still running. The draft
/// stays where it is; nothing is queued.
pub(crate) const TURN_RUNNING: &str = "Not sent: the harness is still working on this turn. \
     Your message stays here. Send it when the turn ends, or press Stop to end the turn first.";
/// The same, while a stop is already under way.
pub(crate) const TURN_STOPPING: &str =
    "Not sent: the turn is stopping. Your message stays here; send it when the turn has ended.";

/// The thread's state when the person presses Return.
#[derive(Clone, Copy, Default)]
pub(crate) struct State {
    pub(crate) has_text: bool,
    pub(crate) ready: bool,
    pub(crate) sending: bool,
    pub(crate) running: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Return {
    Send,
    /// Nothing to send, or a send is already on its way.
    Ignore,
    /// The draft stays and the composer says why it was not sent.
    TurnRunning,
}

pub(crate) fn decide(state: State) -> Return {
    if !state.has_text || state.sending {
        Return::Ignore
    } else if state.running {
        Return::TurnRunning
    } else if state.ready {
        Return::Send
    } else {
        Return::Ignore
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_while_a_turn_runs_explains_instead_of_doing_nothing() {
        let state = |has_text, ready, sending, running| State {
            has_text,
            ready,
            sending,
            running,
        };
        for (case, expected) in [
            (state(true, true, false, false), Return::Send),
            (state(false, true, false, false), Return::Ignore),
            (state(false, true, false, true), Return::Ignore),
            (state(true, true, true, false), Return::Ignore),
            (state(true, true, false, true), Return::TurnRunning),
            (state(true, false, false, true), Return::TurnRunning),
            (state(true, false, false, false), Return::Ignore),
        ] {
            assert_eq!(decide(case), expected);
        }
    }
}
