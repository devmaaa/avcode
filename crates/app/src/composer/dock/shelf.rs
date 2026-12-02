//! The Constructor Dock's one shelf: at most one open, toggled by its
//! trigger, closed by any other. An open shelf is the Decision Deck's front
//! card; waiting requests stay behind it.

use avcode_events::{DriverSpec, PermissionMode, ThreadId};
use gpui_kit::SharedString;

use super::harness_tab::HarnessTab;

/// What choosing a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Mode(PermissionMode, Option<ThreadId>),
    Folder(String),
    AddFolder,
    Driver(DriverSpec),
    /// A model of a harness's catalogue, by its id.
    Model(HarnessTab, String),
    /// A thread of the Agents shelf, opened by choosing it.
    Thread(ThreadId),
    /// A row that only informs, such as an open thread's model.
    Nothing,
}

/// What an Agents shelf row shows before its title: the thread's state
/// mark and its harness mark. The words travel in the row's label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AgentMark {
    /// The parent's own status, on the parent's row.
    pub(crate) status: crate::sidebar_status::Status,
    /// A delegated thread's state, as the sidebar and the well show it.
    pub(crate) state: Option<crate::thread::delegation::CardState>,
    pub(crate) harness: avcode_events::Harness,
    /// The title was blank and reads "Untitled agent".
    pub(crate) untitled: bool,
}

impl AgentMark {
    /// The state's word, for the row's name.
    pub(crate) fn word(self) -> &'static str {
        self.state
            .map_or_else(|| self.status.label(), |state| state.label())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub(crate) id: SharedString,
    pub(crate) label: SharedString,
    pub(crate) detail: SharedString,
    pub(crate) selected: bool,
    pub(crate) enabled: bool,
    /// The row widens access or needs attention, said in words too.
    pub(crate) caution: bool,
    pub(crate) pick: Pick,
    /// A model row's pin: whether it is pinned. `None` for rows that
    /// cannot be pinned.
    pub(crate) pin: Option<bool>,
    /// A quiet heading drawn above the row, opening a group.
    pub(crate) section: Option<&'static str>,
    /// An Agents shelf row's marks.
    pub(crate) agent: Option<AgentMark>,
}

impl Row {
    /// A row that is neither pinnable nor the start of a group.
    pub(crate) fn plain(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        pick: Pick,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            detail: detail.into(),
            selected: false,
            enabled: true,
            caution: false,
            pick,
            pin: None,
            section: None,
            agent: None,
        }
    }
}

/// The modules a shelf can hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shelf {
    /// Harness and model, with the Pip Meter for reasoning.
    Harness,
    /// The permission mode.
    Mode,
    /// The working folder, on the New Thread screen only.
    Folder,
    /// The thread and its delegated threads, each opened by its row.
    Agents,
}

/// Where the dock is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// An open thread's composer.
    Thread,
    /// The New Thread screen.
    NewThread,
}

/// A trigger opens its shelf, or closes it when it is the one open.
pub(crate) fn toggle(open: Option<Shelf>, pick: Shelf) -> Option<Shelf> {
    (open != Some(pick)).then_some(pick)
}

/// The shelf actually drawn: the working folder only where a folder can
/// still be chosen, the agents only in an open thread. A waiting request
/// never hides a shelf: the shelf stands in front of it in the deck.
pub(crate) fn shown(open: Option<Shelf>, place: Place) -> Option<Shelf> {
    match (open?, place) {
        (Shelf::Folder, Place::Thread) | (Shelf::Agents, Place::NewThread) => None,
        (shelf, _) => Some(shelf),
    }
}

/// The row a key moves to in a shelf of `count` rows. Nothing is
/// highlighted when the shelf opens; Down starts at the top and Up at the
/// bottom, the way a menu does.
pub(crate) fn step(current: Option<usize>, count: usize, down: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (current, down) {
        (None, true) => 0,
        (None, false) => last,
        (Some(row), true) if row >= last => 0,
        (Some(row), true) => row + 1,
        (Some(0), false) => last,
        (Some(row), false) => row.min(last + 1) - 1,
    })
}

#[cfg(test)]
mod tests {
    use super::{Place, Shelf, shown, step, toggle};

    #[test]
    fn one_shelf_at_a_time() {
        let cases = [
            (None, Shelf::Mode, Some(Shelf::Mode)),
            (Some(Shelf::Mode), Shelf::Mode, None),
            (Some(Shelf::Mode), Shelf::Harness, Some(Shelf::Harness)),
            (Some(Shelf::Harness), Shelf::Folder, Some(Shelf::Folder)),
            (Some(Shelf::Folder), Shelf::Folder, None),
            (Some(Shelf::Harness), Shelf::Agents, Some(Shelf::Agents)),
        ];
        for (open, pick, expected) in cases {
            assert_eq!(toggle(open, pick), expected, "{open:?} {pick:?}");
        }
    }

    #[test]
    fn the_place_decides_which_shelves_show() {
        let cases = [
            (Some(Shelf::Mode), Place::Thread, Some(Shelf::Mode)),
            (Some(Shelf::Folder), Place::Thread, None),
            (Some(Shelf::Folder), Place::NewThread, Some(Shelf::Folder)),
            (Some(Shelf::Harness), Place::NewThread, Some(Shelf::Harness)),
            (Some(Shelf::Agents), Place::Thread, Some(Shelf::Agents)),
            (Some(Shelf::Agents), Place::NewThread, None),
            (None, Place::NewThread, None),
        ];
        for (open, place, expected) in cases {
            assert_eq!(shown(open, place), expected);
        }
    }

    #[test]
    fn keys_move_like_a_menu() {
        let cases = [
            (None, 5, true, Some(0)),
            (None, 5, false, Some(4)),
            (Some(0), 5, true, Some(1)),
            (Some(4), 5, true, Some(0)),
            (Some(0), 5, false, Some(4)),
            (Some(3), 5, false, Some(2)),
            (Some(9), 5, false, Some(4)),
            (None, 0, true, None),
        ];
        for (current, count, down, expected) in cases {
            assert_eq!(
                step(current, count, down),
                expected,
                "{current:?} {count} {down}"
            );
        }
    }
}
