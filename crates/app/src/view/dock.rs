//! The dock's state and actions: which shelf is open, the row the keyboard
//! is on, the harness tab, where focus returns, and what the Decision Deck
//! measured of itself when it was last drawn. The decisions themselves live
//! in `composer::dock` and `composer::deck`.

use std::collections::HashMap;

use avcode_events::ThreadId;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::WorkspaceView;
use crate::composer::dock::harness_tab::ShelfTab;
use crate::composer::dock::shelf::{self, Pick, Place, Shelf};
use crate::new_thread::Edit;

mod agents;
mod assemble;
mod controls;
mod deck;
mod front;
pub(super) mod harness;
mod harness_pick;
mod keys;
pub(super) mod rows;

pub(super) use deck::{Measured, Surface};

#[derive(Clone, PartialEq, Eq)]
enum Owner {
    Draft,
    Thread(ThreadId),
}

/// The harness shelf's filter field, while the shelf is open.
pub(super) struct Filter {
    pub(super) input: Entity<InputState>,
    _events: Subscription,
}

/// One owner for the dock's shelf: the window, since one dock shows at a time.
pub(super) struct Dock {
    owner: Option<Owner>,
    pub(super) open: Option<Shelf>,
    pub(super) model_picks: HashMap<ThreadId, harness_pick::PendingPick>,
    pub(super) row: Option<usize>,
    agent_row: Option<ThreadId>,
    agent_scroll: UniformListScrollHandle,
    #[cfg(feature = "snapshots")]
    agent_family_lookups: std::cell::Cell<usize>,
    #[cfg(feature = "snapshots")]
    agent_rows_built: std::cell::Cell<usize>,
    pub(super) tab: Option<ShelfTab>,
    pub(super) filter: Option<Filter>,
    /// What the filter holds, kept here so the rows need no window.
    pub(super) filter_text: String,
    /// The open shelf's list, which scrolls inside the shelf's body.
    pub(super) scroll: ScrollHandle,
    reasoning_scroll: ScrollHandle,
    pub(super) focus: FocusHandle,
    pub(super) mode_trigger: FocusHandle,
    pub(super) harness_trigger: FocusHandle,
    pub(super) folder_trigger: FocusHandle,
    pub(super) agents_trigger: FocusHandle,
    /// The thread the dock was last drawn for, so a switch is told apart
    /// from a request arriving while the person types.
    pub(super) thread: Option<ThreadId>,
    /// The card behind the front one that the pointer is on: it rises.
    pub(super) hovered: Option<crate::composer::deck::Card>,
    /// What the last frame measured of the deck and the dock.
    pub(super) measured: Measured,
    editor_rows: Option<(EntityId, usize)>,
    pub(super) reveal: Option<super::layout::reveal::Request>,
}

impl Dock {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            owner: None,
            open: None,
            model_picks: HashMap::new(),
            row: None,
            agent_row: None,
            agent_scroll: UniformListScrollHandle::new(),
            #[cfg(feature = "snapshots")]
            agent_family_lookups: Default::default(),
            #[cfg(feature = "snapshots")]
            agent_rows_built: Default::default(),
            tab: None,
            filter: None,
            filter_text: String::new(),
            scroll: ScrollHandle::new(),
            reasoning_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            mode_trigger: cx.focus_handle(),
            harness_trigger: cx.focus_handle(),
            folder_trigger: cx.focus_handle(),
            agents_trigger: cx.focus_handle(),
            thread: None,
            hovered: None,
            measured: Measured::default(),
            editor_rows: None,
            reveal: None,
        }
    }

    pub(super) fn trigger(&self, shelf: Shelf) -> &FocusHandle {
        match shelf {
            Shelf::Mode => &self.mode_trigger,
            Shelf::Harness => &self.harness_trigger,
            Shelf::Folder => &self.folder_trigger,
            Shelf::Agents => &self.agents_trigger,
        }
    }
}

impl WorkspaceView {
    /// Where the dock is drawn now.
    pub(super) fn dock_place(&self) -> Place {
        if self.new_thread.draft.is_some() {
            Place::NewThread
        } else {
            Place::Thread
        }
    }

    /// The shelf drawn now, if any: the deck's front card.
    pub(super) fn shown_shelf(&self) -> Option<Shelf> {
        if self.dock.owner != self.dock_owner() {
            return None;
        }
        shelf::shown(self.dock.open, self.dock_place())
    }

    fn dock_owner(&self) -> Option<Owner> {
        if self.new_thread.draft.is_some() {
            return Some(Owner::Draft);
        }
        let tab = &self.tabs[self.visible_thread_index()?];
        tab.native
            .is_none()
            .then(|| Owner::Thread(tab.info.id.clone()))
    }

    pub(super) fn sync_dock_owner(&mut self) {
        let owner = self.dock_owner();
        if self.dock.owner != owner {
            self.dock.owner = owner;
            self.clear_shelf();
            self.dock.hovered = None;
        }
    }

    pub(super) fn clear_shelf(&mut self) {
        self.dock.open = None;
        self.dock.row = None;
        self.dock.agent_row = None;
        self.dock.agent_scroll = UniformListScrollHandle::new();
        self.dock.tab = None;
        self.dock.filter = None;
        self.dock.filter_text.clear();
        self.dock.scroll = ScrollHandle::new();
        self.dock.reasoning_scroll = ScrollHandle::new();
    }

    /// A trigger opens its shelf in front of the deck, or closes it when it
    /// is open. The tucked preference belongs to the thread.
    pub(crate) fn toggle_shelf(
        &mut self,
        pick: Shelf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_dock_owner();
        self.dock.open = shelf::toggle(self.shown_shelf(), pick);
        self.dock.hovered = None;
        self.dock.row = None;
        self.dock.agent_row = None;
        self.dock.agent_scroll = UniformListScrollHandle::new();
        self.dock.tab = None;
        self.dock.scroll = ScrollHandle::new();
        self.dock.reasoning_scroll = ScrollHandle::new();
        self.dock.filter_text.clear();
        self.dock.filter =
            (self.dock.open == Some(Shelf::Harness)).then(|| self.new_filter(window, cx));
        if self.dock.open.is_some() {
            self.dock.focus.focus(window, cx);
        } else {
            self.dock.trigger(pick).focus(window, cx);
        }
        cx.notify();
    }

    /// Close the open shelf and give focus back to its trigger.
    pub(crate) fn close_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.shown_shelf() {
            self.clear_shelf();
            self.dock.trigger(open).focus(window, cx);
            cx.notify();
        }
    }

    /// Show another tab of the harness shelf; its filter starts empty.
    pub(crate) fn show_shelf_tab(
        &mut self,
        tab: ShelfTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dock.tab = Some(tab);
        self.dock.row = None;
        self.dock.scroll = ScrollHandle::new();
        self.set_filter("", window, cx);
        cx.notify();
    }

    fn new_filter(&self, window: &mut Window, cx: &mut Context<Self>) -> Filter {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter…"));
        let events = cx.subscribe_in(&input, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                this.filter_changed(text, cx);
            }
        });
        Filter {
            input,
            _events: events,
        }
    }

    /// The list narrows as the person types: the best match is highlighted
    /// so Return takes it, and the list starts at its top.
    fn filter_changed(&mut self, text: String, cx: &mut Context<Self>) {
        if text == self.dock.filter_text {
            return;
        }
        self.dock.filter_text = text;
        self.dock.scroll = ScrollHandle::new();
        let count = self.harness_rows().len();
        self.dock.row = (!self.dock.filter_text.trim().is_empty() && count > 0).then_some(0);
        cx.notify();
    }

    /// Replace what the filter holds, as Esc and a tab switch do.
    pub(super) fn set_filter(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(filter) = &self.dock.filter {
            filter
                .input
                .update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        }
        self.filter_changed(text.to_owned(), cx);
    }

    /// Choose a shelf row by its place in the list.
    pub(crate) fn pick_shelf_row(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shelf) = self.shown_shelf() else {
            return;
        };
        if shelf == Shelf::Agents {
            if let Some(id) = self.agent_at(index).cloned() {
                self.pick_agent(&id, window, cx);
            }
            return;
        }
        let Some(row) = self.shelf_rows(shelf).into_iter().nth(index) else {
            return;
        };
        if !row.enabled {
            return;
        }
        self.dock.row = Some(index);
        match row.pick {
            Pick::Mode(mode, thread) => {
                self.select_mode(mode, thread.as_ref(), cx);
                self.close_shelf(window, cx);
            }
            Pick::Folder(folder) => {
                self.change_first_folder(Some(folder.into()), window, cx);
                self.close_shelf(window, cx);
            }
            Pick::AddFolder => {
                self.close_shelf(window, cx);
                self.open_dir_picker(window, cx);
            }
            Pick::Thread(thread) => {
                self.close_shelf(window, cx);
                self.select_thread(&thread, window, cx);
            }
            Pick::Driver(driver) => self.change_draft(Edit::Driver(driver), cx),
            Pick::Model(tab, id) => self.pick_model(tab, &id, cx),
            Pick::Nothing => {}
        }
        cx.notify();
    }
}
