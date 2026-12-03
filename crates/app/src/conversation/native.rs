//! Native timeline navigation and presentation.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

use avcode_events::{PermissionId, ThreadLogEntry};
use gpui_kit::component::button::Button;
use gpui_kit::component::v_flex;
use gpui_kit::*;

use crate::surface::{IconButton, StatusPill};
use crate::theme::{self, scale};
use crate::thread::{Item, Thread, native::State};
use crate::thread_tab::ThreadTab;
use crate::view::WorkspaceView;

use super::{child_card, child_header};

mod cards;
pub(super) use cards::cards;

pub(crate) struct Open {
    pub(crate) id: String,
    pub(crate) list: ListState,
    pub(crate) expanded: Rc<RefCell<HashSet<usize>>>,
    pub(crate) activity: Rc<RefCell<HashSet<usize>>>,
    pub(crate) focused: Rc<Cell<Option<usize>>>,
    pub(crate) back: FocusHandle,
    pub(crate) return_focus: Option<FocusHandle>,
    pub(crate) parent_scroll: ListOffset,
    pub(crate) followed_parent: bool,
    request: Option<Jump>,
    dirty: BTreeSet<usize>,
}

struct Jump {
    id: PermissionId,
    revealed: Option<usize>,
}

impl Open {
    pub(crate) fn new(id: String, back: FocusHandle, tab: &ThreadTab, follow: bool) -> Self {
        let list = ListState::new(0, ListAlignment::Top, theme::OVERDRAW);
        if follow {
            list.set_follow_mode(FollowMode::Tail);
        }
        Self {
            id,
            list,
            expanded: Rc::default(),
            activity: Rc::default(),
            focused: Rc::default(),
            back,
            return_focus: None,
            parent_scroll: tab.list.logical_scroll_top(),
            followed_parent: tab.list.is_following_tail(),
            request: None,
            dirty: BTreeSet::new(),
        }
    }

    pub(crate) fn note(&mut self, thread: &Thread, entry: &ThreadLogEntry) {
        let Some(agent) = thread.native.get(&self.id) else {
            return;
        };
        if thread.native_owner(&entry.event) == Some(self.id.as_str()) {
            self.dirty.extend(agent.changed);
            if matches!(entry.event, avcode_events::ThreadEvent::Subagent { .. })
                && agent.settled_now
            {
                self.dirty.extend(agent.timeline.timeline.group_items());
            }
        }
    }

    /// Rows of this timeline whose text a batch settled.
    pub(crate) fn note_text(&mut self, changed: &[(String, Vec<usize>)]) {
        if let Some((_, rows)) = changed.iter().find(|(id, _)| *id == self.id) {
            self.dirty.extend(rows.iter().copied());
        }
    }

    pub(crate) fn note_turn_end(&mut self, thread: &Thread) {
        if let Some(agent) = thread.native.get(&self.id) {
            self.dirty.extend(agent.timeline.pending());
        }
    }

    pub(crate) fn sync(&mut self, root: &Thread) {
        let Some(agent) = root.native.get(&self.id) else {
            return;
        };
        let thread = &agent.timeline;
        let known = self.list.item_count();
        let count = thread.timeline.rows().len();
        if count > known {
            self.list.splice(known..known, count - known);
        }
        for item in std::mem::take(&mut self.dirty) {
            self.remeasure_related(thread, item);
        }
        self.reveal_request(thread);
    }

    pub(crate) fn jump_to(&mut self, id: PermissionId) {
        self.request = Some(Jump { id, revealed: None });
    }

    fn reveal_request(&mut self, thread: &Thread) {
        let Some(jump) = &mut self.request else {
            return;
        };
        let Some((index, tool)) = thread.permission_position(&jump.id) else {
            return;
        };
        let item = tool.unwrap_or(index);
        if jump.revealed == Some(item) {
            return;
        }
        if let Some(row) = thread.timeline.row(item) {
            self.expanded.borrow_mut().insert(item);
            self.focused.set(Some(item));
            let group = thread.timeline.rows()[row];
            self.activity.borrow_mut().remove(&group);
            self.list.remeasure_items(row..row + 1);
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
            jump.revealed = Some(item);
        }
        if tool.is_some() {
            self.request = None;
        }
    }

    pub(crate) fn remeasure(&self, thread: &Thread, item: usize) {
        if let Some(row) = thread.timeline.row(item) {
            self.list.remeasure_items(row..row + 1);
        }
    }

    fn remeasure_related(&self, thread: &Thread, item: usize) {
        self.remeasure(thread, item);
        if let Some(Item::Permission {
            tool_call: Some(call),
            ..
        }) = thread.items().get(item)
        {
            self.remeasure(thread, *call);
        }
        for &permission in thread.permissions_changed_by(item) {
            self.remeasure(thread, permission);
        }
    }
}

pub(crate) fn render(
    tab: &ThreadTab,
    open: &Open,
    title: &str,
    folder: Option<&str>,
    permission: Option<AnyElement>,
    cx: &Context<WorkspaceView>,
) -> AnyElement {
    let shown = tab.conversation_copy();
    let root = shown.borrow();
    let Some(agent) = root.native.get(&open.id) else {
        return div().into_any_element();
    };
    let owner = agent
        .parent
        .as_deref()
        .and_then(|id| root.native.get(id))
        .map_or(title, |parent| parent.title.as_str());
    let state = agent.state();
    let mut notes = Vec::new();
    if let Some(gap) = agent.gap_description() {
        notes.push(gap.to_owned());
    }
    if !state.ongoing() {
        notes.push(agent.description());
    }
    if agent.partial() {
        notes.push("Some activity is missing from this timeline.".to_owned());
    }
    v_flex()
        .id("native-timeline")
        .test_support()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(header(
            open,
            Heading {
                title: &agent.title,
                state,
                owner,
                multiple: root.native.order().len() > 1,
                notes,
            },
            cx,
        ))
        .child(super::render_list(
            tab,
            folder,
            None,
            cx.weak_entity(),
            Some(open),
        ))
        .children(permission.map(|card| {
            div()
                .w_full()
                .max_w(scale::column::WIDTH)
                .mx_auto()
                .px(scale::column::GUTTER)
                .py(scale::space::SM)
                .child(card)
        }))
        .into_any_element()
}

struct Heading<'a> {
    title: &'a str,
    state: State,
    owner: &'a str,
    multiple: bool,
    notes: Vec<String>,
}

fn header(open: &Open, heading: Heading<'_>, cx: &Context<WorkspaceView>) -> child_header::Strip {
    let first = child_header::line()
        .child(child_header::back(
            "native-back",
            Button::new("native-back")
                .track_focus(&open.back)
                .label("Back")
                .accessibility_label("Back to the owning thread")
                .tooltip("Back to the owning thread · Esc")
                .on_click(cx.listener(|view, _, window, cx| view.close_native(window, cx))),
            false,
            cx,
        ))
        .child(child_header::title(
            child_card::NATIVE_MARK,
            heading.title.to_owned(),
            cx,
        ))
        .child(StatusPill::new(
            cards::kind(heading.state),
            heading.state.label(),
        ))
        .child(step(
            "native-previous",
            "icons/chevron-left.svg",
            "Previous subagent · ⌥←",
            true,
            heading.multiple,
            cx,
        ))
        .child(step(
            "native-next",
            "icons/chevron-right.svg",
            "Next subagent · ⌥→",
            false,
            heading.multiple,
            cx,
        ));
    let origin = child_header::origin("Native subagent of", heading.owner.to_owned(), cx);
    let notes = heading
        .notes
        .into_iter()
        .map(|text| child_header::note(text, cx).into_any_element());
    child_header::Strip::new(
        [first.into_any_element(), origin.into_any_element()]
            .into_iter()
            .chain(notes),
    )
}

fn step(
    id: &'static str,
    icon: &'static str,
    description: &'static str,
    back: bool,
    multiple: bool,
    cx: &Context<WorkspaceView>,
) -> IconButton {
    IconButton::new(id, icon, description)
        .disabled(!multiple)
        .on_click(cx.listener(move |view, _, window, cx| view.step_native(back, window, cx)))
}
