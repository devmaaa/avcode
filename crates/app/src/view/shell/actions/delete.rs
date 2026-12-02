//! Preview and confirm deletion of a thread and its descendants.

use std::collections::{HashMap, HashSet};

use avcode_events::{Command, RequestId, ThreadId};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, h_flex};
use gpui_kit::*;

use super::{ThreadActions, WorkspaceView};
use crate::sidebar_status::Status;
use crate::surface::texture_button::{self, Dress, Scale, Tone};
use crate::surface::{
    TextureCard, card_content, card_description, card_footer, card_header, card_title,
    etched_separator,
};
use crate::theme;
use crate::theme::scale::{icon, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind, SurfaceRole};
use crate::thread_index::{Summaries, title};
use crate::view::draft_saves::{Saved, Within};
use crate::view::shell::switcher_view::overlay;

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct Deletion {
    children: usize,
    pub(super) busy: bool,
    /// The thread and every descendant.
    threads: Vec<ThreadId>,
}

pub(super) fn deletion(summaries: &Summaries, id: &ThreadId) -> Deletion {
    let mut children = HashMap::<_, Vec<_>>::new();
    for thread in summaries.values() {
        if let Some(parent) = &thread.info.parent {
            children.entry(parent).or_default().push(&thread.info.id);
        }
    }
    let mut seen = HashSet::new();
    let mut stack = vec![id];
    let mut busy = false;
    while let Some(next) = stack.pop() {
        if !seen.insert(next) {
            continue;
        }
        busy |= summaries.get(next).is_some_and(|thread| {
            matches!(
                Status::of(thread),
                Status::Waiting | Status::Working | Status::Stalled
            )
        });
        stack.extend(children.get(next).into_iter().flatten().copied());
    }
    Deletion {
        children: seen.len().saturating_sub(1),
        busy,
        threads: seen.into_iter().cloned().collect(),
    }
}

const NOT_DELETED_UNREADABLE: &str =
    "The thread wasn’t deleted: saved drafts can’t be read. Retry saving your drafts first.";
const NOT_DELETED_FAILED: &str =
    "The thread wasn’t deleted: your drafts couldn’t be saved first. Retry saving your drafts.";
const NOT_DELETED_LATE: &str =
    "The thread wasn’t deleted: the disk hasn’t saved your drafts yet. Try again in a moment.";
/// A refused deletion the engine gave no words for.
pub(in crate::view) const NOT_DELETED: &str = "Couldn’t delete the thread. It is still here.";

fn delete_notice() -> &'static str {
    "Wait for this thread and its child threads to finish or stop them before deleting."
}

impl WorkspaceView {
    pub(in crate::view) fn begin_delete(
        &mut self,
        id: &ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if deletion(&self.shell.summaries, id).busy {
            self.shell.notice = Some(delete_notice().into());
            return;
        }
        let focus = cx.focus_handle();
        let confirm = cx.focus_handle();
        focus.focus(window, cx);
        self.shell.actions = Some(ThreadActions::Delete {
            id: id.clone(),
            focus,
            confirm,
        });
    }

    /// From here until the engine answers, the thread and its children
    /// are being deleted: their composers are closed and say so.
    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ThreadActions::Delete { id, .. }) = &self.shell.actions else {
            return;
        };
        let id = id.clone();
        self.close_thread_actions(window, cx);
        let details = deletion(&self.shell.summaries, &id);
        if details.busy {
            self.shell.notice = Some(delete_notice().into());
            return;
        }
        if self.conversation.drafts.unreadable() {
            self.shell.notice = Some(NOT_DELETED_UNREADABLE.into());
            return;
        }
        // Text typed up to this moment is saved with the drafts first.
        self.changed_draft(window, cx);
        let wait = self.request_id();
        let drafts = &self.conversation.drafts;
        let threads: Vec<_> = details
            .threads
            .into_iter()
            .map(|thread| {
                let draft = drafts.get(&thread).to_owned().into();
                (thread, draft)
            })
            .collect();
        self.shell.deletions.begin(wait, threads);
        if !self.conversation.drafts.dirty() {
            self.send_deletion(wait, id, cx);
            return;
        }
        let then: Within = Box::new(move |view, saved, _, cx| match saved {
            Saved::Yes => view.send_deletion(wait, id, cx),
            Saved::Failed => view.keep_thread(wait, NOT_DELETED_FAILED, cx),
            Saved::NotYet => view.keep_thread(wait, NOT_DELETED_LATE, cx),
        });
        self.save_drafts_within(then, window, cx);
        cx.notify();
    }

    fn send_deletion(&mut self, wait: RequestId, id: ThreadId, cx: &mut Context<Self>) {
        if !self.shell.deletions.waiting(wait) {
            return;
        }
        if deletion(&self.shell.summaries, &id).busy {
            self.shell.deletions.abandon(wait);
            self.shell.notice = Some(delete_notice().into());
            cx.notify();
            return;
        }
        let request = self.request_id();
        self.shell.deletions.sent(wait, request);
        if !self.send_command(Command::DeleteThread {
            thread: id,
            request: Some(request),
        }) {
            self.shell.deletions.abandon(wait);
        }
        cx.notify();
    }

    /// A deletion the engine completed: the composers of threads that
    /// remain open again.
    pub(in crate::view) fn deletion_completed(
        &mut self,
        event: &avcode_events::EngineEvent,
    ) -> bool {
        match event {
            avcode_events::EngineEvent::CommandCompleted { request } => {
                self.shell.deletions.answered(*request)
            }
            _ => false,
        }
    }

    /// The deletion is not sent: the thread stays, and its composers come
    /// back with their text as it was.
    fn keep_thread(&mut self, wait: RequestId, why: &'static str, cx: &mut Context<Self>) {
        if self.shell.deletions.waiting(wait) {
            self.shell.deletions.abandon(wait);
            self.shell.notice = Some(why.into());
            cx.notify();
        }
    }

    pub(in crate::view) fn delete_overlay(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let ThreadActions::Delete { id, focus, confirm } = self.shell.actions.as_ref()? else {
            return None;
        };
        let thread = self.summary(id)?;
        let details = deletion(&self.shell.summaries, id);
        let palette = Palette::of(cx);
        let description = match details.children {
            0 => "The thread and its log will be permanently deleted.".into(),
            1 => "The thread, its child thread and both logs will be permanently deleted.".into(),
            count => format!(
                "The thread, its {count} child threads and their logs will be permanently deleted."
            ),
        };
        Some(
            overlay(
                cx.listener(|this, _, window, cx| this.close_thread_actions(window, cx)),
                cx,
            )
            .child(
                div()
                    .id("delete-thread-confirmation")
                    .test_support()
                    .occlude()
                    .w_full()
                    .max_w(theme::SWITCHER_WIDTH)
                    .child(
                        TextureCard::new(SurfaceRole::Overlay)
                            .rounded(radius::LG)
                            .child(
                                card_header()
                                    .pt(space::LG)
                                    .child(card_title("Delete thread?", cx))
                                    .child(
                                        div()
                                            .pt(space::XS)
                                            .truncate()
                                            .text_size(typography::LABEL.size)
                                            .line_height(typography::LABEL.line_height)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(palette.text.primary)
                                            .child(title(thread)),
                                    )
                                    .child(card_description(description, cx)),
                            )
                            .children(details.busy.then(|| busy_warning(cx)))
                            .child(etched_separator(cx))
                            .child(delete_actions(focus, confirm, details.busy, cx)),
                    ),
            )
            .into_any_element(),
        )
    }
}

/// Why deletion waits, shown while the thread or a child is still working.
fn busy_warning(cx: &App) -> Div {
    let attention = Palette::of(cx).state.tone(StateKind::Attention);
    card_content().child(
        h_flex()
            .items_start()
            .gap(space::SM)
            .child(
                svg()
                    .path("icons/triangle-alert.svg")
                    .size(icon::XS)
                    .flex_none()
                    .mt(space::XXS)
                    .text_color(attention.mark),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .text_size(typography::SMALL.size)
                    .line_height(typography::SMALL.line_height)
                    .text_color(attention.foreground)
                    .child(delete_notice()),
            ),
    )
}

/// Cancel, and the destructive button in the failure state's colours.
fn delete_actions(
    focus: &FocusHandle,
    confirm: &FocusHandle,
    busy: bool,
    cx: &Context<WorkspaceView>,
) -> Div {
    let keep = Button::new("keep-thread")
        .label("Cancel")
        .track_focus(focus)
        .on_click(cx.listener(|this, _, window, cx| {
            this.close_thread_actions(window, cx);
        }));
    let delete = Button::new("confirm-delete")
        .label("Delete thread")
        .disabled(busy)
        .track_focus(confirm)
        .on_click(cx.listener(|this, _, window, cx| {
            this.confirm_delete(window, cx);
        }));
    let danger = Dress::new(Tone::Danger, Scale::Regular).unavailable(busy);
    card_footer()
        .justify_end()
        .child(texture_button::adopt(
            "keep-thread",
            keep,
            Tone::Raised,
            radius::SM,
            cx,
        ))
        .child(texture_button::adopt_dressed(
            "confirm-delete",
            delete,
            danger,
            radius::SM,
            cx,
        ))
}

#[cfg(test)]
mod tests {
    use super::deletion;
    use avcode_events::{DriverSpec, ThreadActivity, ThreadInfo};
    use avcode_events::{ThreadId, ThreadSummary};
    use std::rc::Rc;

    #[test]
    fn a_busy_grandchild_blocks_deletion_and_all_descendants_are_counted() {
        let make = |id: &str, parent: Option<&str>, activity| {
            let id = ThreadId::new(id);
            let mut thread = ThreadSummary::new(
                ThreadInfo {
                    id: id.clone(),
                    parent: parent.map(ThreadId::new),
                    driver: DriverSpec::Codex,
                },
                id.to_string(),
                0,
            );
            thread.activity = activity;
            (id, Rc::new(thread))
        };
        let rows = [
            make("a", None, ThreadActivity::Idle),
            make("b", Some("a"), ThreadActivity::Idle),
            make("c", Some("b"), ThreadActivity::WaitingForPermission),
            make("d", None, ThreadActivity::Running),
        ]
        .into_iter()
        .collect();
        let found = deletion(&rows, &ThreadId::new("a"));
        assert_eq!((found.children, found.busy), (2, true));
        let mut threads = found.threads;
        threads.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        assert_eq!(
            threads,
            ["a", "b", "c"].map(ThreadId::new),
            "the thread and every descendant are deleted together"
        );
    }
}
