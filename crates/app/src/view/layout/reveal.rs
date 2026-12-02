//! Align a revealed item, including one nested in a turn activity row, above the dock.

use avcode_events::ThreadId;
use gpui_kit::*;

use crate::composer::deck::{self, Reserve};
use crate::thread_tab::ThreadTab;
use crate::view::WorkspaceView;
use crate::view::dock::Measured;

/// Use the part of the list above the dock when the text view is revealing
/// a Find result. Ordinary scrolling keeps its trailing clearance.
pub(super) fn find_viewport(
    tab: &ThreadTab,
    measured: &Measured,
    padding: Pixels,
) -> (Pixels, Pixels) {
    let covered = tab
        .conversation
        .search
        .current_item()
        .and_then(|_| measured.covered());
    match covered {
        Some(covered) => (
            deck::bottom_padding(Reserve::Composer, px(0.), px(0.)),
            covered,
        ),
        None => (padding, px(0.)),
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Request {
    thread: ThreadId,
    item: usize,
    row: usize,
}

impl Request {
    pub(in crate::view) fn new(thread: ThreadId, item: usize, row: usize) -> Self {
        Self { thread, item, row }
    }
}

pub(crate) fn anchor(
    view: &WeakEntity<WorkspaceView>,
    thread: &ThreadId,
    item: usize,
    element: AnyElement,
) -> AnyElement {
    let view = view.clone();
    let thread = thread.clone();
    div()
        .w_full()
        .on_children_prepainted(move |children, window, cx| {
            let Some(target) = children.first().copied() else {
                return;
            };
            let Some(request) = view.upgrade().and_then(|view| {
                view.read(cx)
                    .dock
                    .reveal
                    .as_ref()
                    .filter(|request| request.thread == thread && request.item == item)
                    .cloned()
            }) else {
                return;
            };
            let view = view.clone();
            // The virtual list is still laying out this item. Move its anchor
            // once the layout borrow has ended.
            window.on_next_frame(move |_, cx| {
                let _ = view.update(cx, |view, cx| adjust(view, &request, target, cx));
            });
        })
        .child(element)
        .into_any_element()
}

fn adjust(
    view: &mut WorkspaceView,
    request: &Request,
    target: Bounds<Pixels>,
    cx: &mut Context<WorkspaceView>,
) {
    if view.dock.reveal.as_ref() != Some(request) {
        return;
    }
    view.dock.reveal = None;
    if view.active.as_ref() != Some(&request.thread) {
        return;
    }
    let Some(area) = view.dock.measured.area() else {
        return;
    };
    let room = view.dock.measured.uncovered().unwrap_or(area.size.height);
    let Some(index) = view.tab_index(&request.thread) else {
        return;
    };
    let tab = &mut view.tabs[index];
    let Some(row) = tab.list.bounds_for_item(request.row) else {
        return;
    };
    let preview = target.size.height.min(px(72.));
    if room < preview {
        tab.conversation.deck_tucked = true;
    }
    if room < preview || target.top() < area.top() || target.top() + preview > area.top() + room {
        tab.list.scroll_to(ListOffset {
            item_ix: request.row,
            offset_in_item: (target.top() - row.top() - px(4.)).max(px(0.)),
        });
        cx.notify();
    }
}
