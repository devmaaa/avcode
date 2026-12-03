use avcode_events::DriverSpec;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::surface::EmptyState;
use crate::theme::scale::column;
use crate::thread_tab::ThreadTab;
use crate::view::WorkspaceView;

pub(crate) mod child_card;
pub(crate) mod child_header;
pub(crate) mod delegation;
pub(crate) mod disclosure;
pub(crate) mod file_target;
pub(crate) mod native;
pub(crate) mod note;
pub(crate) mod position;
mod row;
pub(crate) mod search;
pub(crate) mod turn;

/// The harness label used when the model for a reply is unknown.
#[derive(Clone)]
pub(crate) struct Reply {
    pub(crate) harness: SharedString,
}

/// The thread's conversation at full height. `bottom` keeps its last line
/// clear above the dock that floats over it.
pub(crate) fn render(
    tab: &ThreadTab,
    working_directory: Option<&str>,
    reply: Reply,
    view: WeakEntity<WorkspaceView>,
    bottom: Pixels,
) -> impl IntoElement {
    padded_list(tab, working_directory, Some(reply), view, (None, bottom))
}

fn render_list(
    tab: &ThreadTab,
    working_directory: Option<&str>,
    reply: Option<Reply>,
    view: WeakEntity<WorkspaceView>,
    native: Option<&native::Open>,
) -> impl IntoElement {
    padded_list(tab, working_directory, reply, view, (native, px(0.)))
}

fn padded_list(
    tab: &ThreadTab,
    working_directory: Option<&str>,
    reply: Option<Reply>,
    view: WeakEntity<WorkspaceView>,
    (native, bottom): (Option<&native::Open>, Pixels),
) -> impl IntoElement {
    let state = native.map_or_else(|| tab.list.clone(), |open| open.list.clone());
    watch_scroll(&state, tab, native.is_some(), &view);
    let copy = tab.conversation_copy();
    let tool_review = tab.tool_review.clone();
    let expanded = native.map_or_else(|| tab.expanded.clone(), |open| open.expanded.clone());
    let focused_item = native.map_or_else(
        || tab.conversation.focused_item.clone(),
        |open| open.focused.clone(),
    );
    let expanded_activity = native.map_or_else(
        || tab.conversation.expanded_activity.clone(),
        |open| open.activity.clone(),
    );
    let native_id = native.map(|open| open.id.clone());
    let empty = if let Some(open) = native {
        copy.borrow()
            .native
            .get(&open.id)
            .is_none_or(|agent| agent.timeline.items().is_empty())
    } else {
        copy.borrow().items().is_empty()
    };
    let running = tab.running();
    let root = working_directory.map(str::to_owned);
    let id = tab.info.id.clone();
    let scope = SharedString::from(format!(
        "thread-content-{id}-{}",
        native_id.as_deref().unwrap_or("parent")
    ));
    let hit = native
        .is_none()
        .then(|| tab.conversation.search.current_occurrence())
        .flatten();
    div()
        .id("conversation")
        .test_support()
        .relative()
        .flex_1()
        .min_h_0()
        .when(empty, |area| {
            area.child(empty_message(tab, native.is_some()).pb(bottom))
        })
        .when(!empty, |area| {
            area.child(
                div().id(scope).size_full().child(
                    list(state.clone(), move |row, window, cx| {
                        let owner = copy.borrow();
                        let (thread, running) = if let Some(id) = &native_id {
                            let Some(agent) = owner.native.get(id) else {
                                return div().into_any_element();
                            };
                            (&agent.timeline, agent.state().ongoing())
                        } else {
                            (&*owner, running)
                        };
                        let Some(&index) = thread.timeline.rows().get(row) else {
                            return div().into_any_element();
                        };
                        let element = row::Row {
                            index,
                            view: &view,
                            tab: &id,
                            thread,
                            native: native_id.as_deref(),
                            running: running && thread.in_running_turn(index),
                            focused_item: focused_item.get(),
                            working_directory: root.as_deref(),
                            hit: hit.as_ref(),
                            reply: reply.as_ref(),
                            tool_review: &tool_review.borrow(),
                        }
                        .element(
                            &expanded.borrow(),
                            expanded_activity.borrow().contains(&index),
                            window,
                            cx,
                        );
                        #[cfg(feature = "snapshots")]
                        let element = crate::snapshots::measure::work::row(element);
                        element
                    })
                    .size_full()
                    .pb(bottom),
                ),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::vertical(&state).viewport_from_layout()),
            )
        })
}

/// A thread before its first message: what to do, and the keys that do it.
fn empty_message(tab: &ThreadTab, native: bool) -> Div {
    let state = if native {
        EmptyState::new("No timeline entries yet")
            .detail("The subagent's steps appear here as it works.")
    } else if matches!(tab.info.driver, DriverSpec::Scripted { .. }) {
        EmptyState::new("A prepared demo thread")
            .detail("Send a message to play this demo.")
            .hint("↵", "Send")
    } else {
        EmptyState::new("A new thread")
            .detail("Send a message to start the thread.")
            .hint("↵", "Send")
            .hint("⇧↵", "New line")
    };
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .px(column::GUTTER)
        .child(state)
}

fn watch_scroll(
    state: &ListState,
    tab: &ThreadTab,
    native: bool,
    view: &WeakEntity<WorkspaceView>,
) {
    let following = state.is_following_tail();
    let may_load_older = !native && tab.history.has_older();
    let may_load_newer = !native && tab.history.has_newer();
    let may_follow = !native && tab.history.needs_latest() && !may_load_newer;
    let count = state.item_count();
    let view = view.clone();
    let id = tab.info.id.clone();
    state.set_scroll_handler(move |event, _, cx| {
        let near_top = may_load_older && !event.is_following_tail && event.visible_range.start < 3;
        let near_bottom = may_load_newer && event.visible_range.end.saturating_add(2) >= count;
        if event.is_following_tail != following || near_top || near_bottom {
            let _ = view.update(cx, |view, cx| {
                if near_top {
                    view.load_older_near_top(&id, cx);
                } else if near_bottom {
                    view.load_newer_near_bottom(&id, cx);
                } else if may_follow && !following && event.is_following_tail {
                    view.latest_reply(cx);
                }
                cx.notify();
            });
        }
    });
}
