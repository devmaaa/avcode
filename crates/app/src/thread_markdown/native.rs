//! Native subagents in the copied text, where the conversation shows their
//! cards: the title and the state the card states, then the timeline that
//! was read, or a plain line that it is not included. A timeline still
//! running is marked as such, so what arrived so far is not taken for all
//! of it.

use std::fmt::Write as _;

use super::{Scope, items};
use crate::thread::Thread;

/// Said instead of a subagent's timeline when none of it was read.
pub(crate) const NOT_INCLUDED: &str =
    "This subagent's timeline is not included: none of it was in the history read.";
/// Said before a timeline that is still running.
pub(crate) const STILL_RUNNING: &str =
    "This subagent is still running; its timeline below is what arrived so far.";

pub(super) fn cards(markdown: &mut String, thread: &Thread, index: usize) {
    for (id, _) in thread.native.at(index) {
        let Some(agent) = thread.native.get(id) else {
            continue;
        };
        let state = agent.state();
        let _ = writeln!(
            markdown,
            "## Native subagent\n\n{} · {}\n",
            agent.title,
            state.label()
        );
        if let Some(gap) = agent.gap_description() {
            let _ = writeln!(markdown, "{gap}\n");
        }
        if agent.timeline.items().is_empty() {
            let _ = writeln!(markdown, "{NOT_INCLUDED}\n");
            continue;
        }
        if state.ongoing() {
            let _ = writeln!(markdown, "{STILL_RUNNING}\n");
        }
        items(
            markdown,
            &agent.timeline,
            Scope {
                heading: "###",
                running: state.ongoing(),
                native: true,
            },
        );
    }
}
