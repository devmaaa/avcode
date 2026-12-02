//! Thread lifecycle commands, inline rename and deletion confirmation.

use avcode_events::{Command, RejectionKind, RequestId, ThreadId, ThreadSummary};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::*;

use super::{Change, Page, RowKey, WorkspaceView};
use crate::preferences;
use crate::surface::texture_button;
use crate::theme::scale::{radius, typography};
use crate::theme::tokens::Palette;
use crate::thread_index::title;
use crate::view::sidebar::tool;

mod delete;
pub(in crate::view) mod pending_delete;
mod stop;
use delete::deletion;

pub(super) enum ThreadActions {
    Rename {
        id: ThreadId,
        input: Entity<InputState>,
        pending: Option<(RequestId, String)>,
    },
    Delete {
        id: ThreadId,
        focus: FocusHandle,
        confirm: FocusHandle,
    },
    Stop {
        id: ThreadId,
        count: usize,
        focus: FocusHandle,
        confirm: FocusHandle,
    },
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Rename,
    Pin,
    Archive,
    Delete,
    Unread,
}

impl WorkspaceView {
    pub(in crate::view) fn row_menu(&self, id: &ThreadId, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let id = id.clone();
        let face = SharedString::from(format!("thread-menu-face-{id}"));
        let menu = tool(
            SharedString::from(format!("thread-menu-{id}")),
            "Thread actions",
            "icons/ellipsis.svg",
            cx,
        )
        .tab_stop(false)
        .dropdown_menu(move |menu, _, cx| {
            let values = view.upgrade().and_then(|view| {
                view.read(cx).summary(&id).map(|thread| {
                    let busy = deletion(&view.read(cx).shell.summaries, &id).busy;
                    (thread.pinned, thread.archived, thread.unread, busy)
                })
            });
            let Some((pinned, archived, unread, busy)) = values else {
                return menu;
            };
            let mut menu = menu
                .item(menu_action("Rename", "F2", Action::Rename, &id, &view))
                .item(menu_action(
                    if pinned { "Unpin" } else { "Pin" },
                    "⌘⇧P",
                    Action::Pin,
                    &id,
                    &view,
                ))
                .item(menu_action(
                    if unread {
                        "Mark as read"
                    } else {
                        "Mark as unread"
                    },
                    "⌘⇧U",
                    Action::Unread,
                    &id,
                    &view,
                ))
                .item(menu_action(
                    if archived {
                        "Restore from archive"
                    } else {
                        "Archive"
                    },
                    "⌘⇧E",
                    Action::Archive,
                    &id,
                    &view,
                ))
                .separator();
            if busy {
                menu = menu.label("Stop active work before deleting");
            } else {
                menu = menu.item(menu_action("Delete…", "⌘⌫", Action::Delete, &id, &view));
            }
            menu
        })
        .on_open_change(cx.listener(|this, open, _, _| {
            this.menu_changed(crate::view::thread_setup::Menu::ThreadActions, *open);
        }));
        // The quiet face the list header's tools have: the hover fill and
        // the press.
        texture_button::quiet(face, menu, radius::SM, false, cx)
    }

    pub(super) fn run_thread_action(
        &mut self,
        action: Action,
        id: &ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.shell.summaries.get(id).cloned() else {
            return;
        };
        self.shell.notice = None;
        match action {
            Action::Rename => self.begin_rename(&thread, window, cx),
            Action::Delete => self.begin_delete(id, window, cx),
            _ => {
                let request = Some(self.request_id());
                if let Some(command) = thread_command(action, &thread, request) {
                    self.send_command(command);
                }
            }
        }
        cx.notify();
    }

    fn begin_rename(
        &mut self,
        thread: &ThreadSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = thread.info.id.clone();
        let page = if thread.archived {
            Page::Archived
        } else {
            Page::Threads
        };
        if self.shell.page != page {
            self.open_page(page, window, cx);
        }
        if let Some(folder) = self.shell.rows.folders.get(&id).cloned()
            && self.shell.preferences.value.collapsed.contains(&folder)
        {
            self.shell
                .preference(preferences::Change::ToggleFolder(folder));
        }
        while let Some(parent) = self.shell.rows.hidden_by.get(&id).cloned() {
            self.shell
                .preference(preferences::Change::ToggleChildren(parent));
        }
        self.shell
            .apply(Change::Cursor(Some(RowKey::Thread(id.clone()))));
        self.focus_sidebar(window, cx);
        // The field takes no input past the engine's title limit.
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(title(thread))
                .validate(|text, _| avcode_events::title_fits(text.trim()))
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.shell.actions = Some(ThreadActions::Rename {
            id,
            input,
            pending: None,
        });
    }

    fn submit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ThreadActions::Rename {
            id,
            input,
            pending: None,
        }) = &self.shell.actions
        else {
            return;
        };
        let id = id.clone();
        let value = input.read(cx).value().trim().to_owned();
        if self.summary(&id).is_some_and(|thread| {
            if value.is_empty() {
                !thread.title_is_manual
            } else {
                thread.title_is_manual && thread.title == value
            }
        }) {
            self.close_thread_actions(window, cx);
            return;
        }
        let request = self.request_id();
        if let Some(ThreadActions::Rename { pending, .. }) = &mut self.shell.actions {
            *pending = Some((request, value.clone()));
        }
        self.send_command(Command::RenameThread {
            thread: id,
            title: value,
            request: Some(request),
        });
        cx.notify();
    }

    pub(in crate::view) fn renaming(&self, id: &ThreadId) -> bool {
        matches!(&self.shell.actions, Some(ThreadActions::Rename { id: current, .. }) if current == id)
    }

    pub(in crate::view) fn rename_input(&self, cx: &Context<Self>) -> impl IntoElement {
        let mut field = div()
            .id("rename-thread")
            .test_support()
            .flex()
            .items_center()
            .h_full()
            .min_w_0()
            .flex_1();
        if let Some(ThreadActions::Rename { input, pending, .. }) = &self.shell.actions {
            // One line, as tall as the row it replaces; the keys sit at the
            // end of the field.
            field = field.child(
                Input::new(input)
                    .small()
                    .aria_label("Thread title · Leave blank to restore the original title")
                    .disabled(pending.is_some())
                    .suffix(
                        div()
                            .text_size(typography::SMALL.size)
                            .line_height(typography::SMALL.line_height)
                            .text_color(Palette::of(cx).text.muted)
                            .whitespace_nowrap()
                            .child("↵ Save · Esc"),
                    ),
            );
        }
        field
    }

    pub(super) fn action_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match (&self.shell.actions, key.key.as_str()) {
            (None, _) => return false,
            (_, "escape") => self.close_thread_actions(window, cx),
            (Some(ThreadActions::Rename { .. }), "enter") => self.submit_rename(window, cx),
            (
                Some(
                    ThreadActions::Delete { focus, confirm, .. }
                    | ThreadActions::Stop { focus, confirm, .. },
                ),
                "tab",
            ) => {
                if confirm.is_focused(window) {
                    focus.focus(window, cx);
                } else {
                    confirm.focus(window, cx);
                }
            }
            _ => return false,
        }
        true
    }

    fn close_thread_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.shell.actions.take(), Some(ThreadActions::Stop { .. })) {
            self.focus_input(window, cx);
            cx.notify();
        } else {
            self.focus_sidebar(window, cx);
        }
    }

    pub(super) fn remove_thread_actions(&mut self, thread: &ThreadId) -> bool {
        let removed = self
            .shell
            .actions
            .as_ref()
            .is_some_and(|action| match action {
                ThreadActions::Rename { id, .. }
                | ThreadActions::Delete { id, .. }
                | ThreadActions::Stop { id, .. } => id == thread,
            });
        if removed {
            self.shell.actions = None;
        }
        removed
    }

    pub(in crate::view) fn summary_for_actions(
        &mut self,
        thread: &ThreadSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(&self.shell.actions, Some(ThreadActions::Rename {
            id, pending: Some((_, submitted)), ..
        }) if id == &thread.info.id
            && ((!thread.title_is_manual && submitted.is_empty()) || (thread.title_is_manual && &thread.title == submitted)))
        {
            self.close_thread_actions(window, cx);
        }
    }

    pub(in crate::view) fn reject_shell_command(
        &mut self,
        request: RequestId,
        kind: RejectionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(ThreadActions::Rename { input, pending, .. }) = &mut self.shell.actions
            && pending.as_ref().is_some_and(|(sent, _)| *sent == request)
        {
            *pending = None;
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        self.shell.notice =
            crate::rejection::notice(kind, crate::rejection::Scope::Thread).map(Into::into);
        if self.shell.deletions.answered(request) {
            // Refused: the thread stays and its composers open again.
            self.shell
                .notice
                .get_or_insert_with(|| delete::NOT_DELETED.into());
        }
        self.shell.notice.is_some()
    }
}

fn menu_action(
    label: &'static str,
    shortcut: &'static str,
    action: Action,
    id: &ThreadId,
    view: &WeakEntity<WorkspaceView>,
) -> PopupMenuItem {
    let view = view.clone();
    let id = id.clone();
    let label = if shortcut.is_empty() {
        label.to_owned()
    } else {
        format!("{label}  {shortcut}")
    };
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _ = view.update(cx, |this, cx| {
            this.run_thread_action(action, &id, window, cx);
        });
    })
}

fn thread_command(
    action: Action,
    summary: &ThreadSummary,
    request: Option<RequestId>,
) -> Option<Command> {
    let thread = summary.info.id.clone();
    Some(match action {
        Action::Pin => Command::SetThreadPinned {
            thread,
            pinned: !summary.pinned,
            request,
        },
        Action::Archive => Command::SetThreadArchived {
            thread,
            archived: !summary.archived,
            request,
        },
        Action::Unread if summary.unread => Command::MarkThreadRead {
            thread,
            through: summary.last_attention_seq?,
            request,
        },
        Action::Unread => Command::MarkThreadUnread { thread, request },
        _ => return None,
    })
}
