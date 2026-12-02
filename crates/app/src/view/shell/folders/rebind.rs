//! The chooser and correlated receipt for changing a saved thread's folder.

use std::path::PathBuf;

use avcode_events::{
    Command, RejectionKind, RequestId, Seq, ThreadEvent, ThreadId, ThreadLogEntry,
};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::*;

use super::WorkspaceView;
use crate::surface::press::Press;
use crate::surface::texture_button::{self, Dress, Scale, Tone};
use crate::theme::scale::radius;

pub(super) enum Rebind {
    Choosing,
    Sending {
        request: RequestId,
        path: String,
        after: Option<Seq>,
    },
    Failed(&'static str),
}

impl Rebind {
    fn pending(&self) -> bool {
        !matches!(self, Self::Failed(_))
    }
}

impl WorkspaceView {
    pub(in crate::view) fn forget_rebind(&mut self, thread: &ThreadId) {
        self.shell.folders.rebind.remove(thread);
    }

    pub(in crate::view) fn disconnect_rebind(&mut self) {
        self.shell.folders.rebind.clear();
    }

    pub(super) fn rebind_button(&self, thread: &ThreadId, cx: &Context<Self>) -> Press<Button> {
        let state = self.shell.folders.rebind.get(thread);
        let id = thread.clone();
        let unavailable = self.conversation.disconnected || state.is_some_and(Rebind::pending);
        let button = Button::new("rebind-working-folder")
            .small()
            .disabled(unavailable)
            .label(match state {
                Some(Rebind::Choosing) => "Choosing folder…",
                Some(Rebind::Sending { .. }) => "Changing folder…",
                _ => "Use another folder",
            })
            .on_click(cx.listener(move |view, _, window, cx| {
                view.choose_rebind(id.clone(), window, cx);
            }));
        let dress = Dress::new(Tone::Raised, Scale::Small).unavailable(unavailable);
        texture_button::adopt_dressed("rebind-working-folder", button, dress, radius::SM, cx)
    }

    fn choose_rebind(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.as_ref() != Some(&thread)
            || self.conversation.disconnected
            || self
                .shell
                .folders
                .rebind
                .get(&thread)
                .is_some_and(Rebind::pending)
        {
            return;
        }
        self.shell
            .folders
            .rebind
            .insert(thread.clone(), Rebind::Choosing);
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose another folder for this thread".into()),
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = prompt.await;
            let _ = view.update(cx, |view, cx| {
                if !matches!(
                    view.shell.folders.rebind.get(&thread),
                    Some(Rebind::Choosing)
                ) {
                    return;
                }
                match result {
                    Ok(Ok(paths)) => {
                        view.shell.folders.rebind.remove(&thread);
                        if let Some(path) = paths.and_then(|paths| paths.into_iter().next()) {
                            view.request_rebind(&thread, path, cx);
                        }
                    }
                    _ => {
                        view.shell.folders.rebind.insert(
                            thread,
                            Rebind::Failed("Couldn’t open the folder chooser. Try again."),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::view) fn request_rebind(
        &mut self,
        thread: &ThreadId,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Ok(path) = path.into_os_string().into_string() else {
            self.shell.folders.rebind.insert(
                thread.clone(),
                Rebind::Failed("Choose a folder with a name avcode can save."),
            );
            cx.notify();
            return;
        };
        let after = self
            .tab_index(thread)
            .and_then(|index| self.tabs[index].copy.borrow().last_seq());
        let request = self.request_id();
        if self.send_command(Command::RebindWorkingFolder {
            thread: thread.clone(),
            working_directory: path.clone(),
            request: Some(request),
        }) {
            self.shell.folders.rebind.insert(
                thread.clone(),
                Rebind::Sending {
                    request,
                    path,
                    after,
                },
            );
        }
        cx.notify();
    }

    pub(in crate::view) fn finish_rebind(
        &mut self,
        thread: &ThreadId,
        entries: &[ThreadLogEntry],
    ) -> bool {
        let Some(Rebind::Sending { path, after, .. }) = self.shell.folders.rebind.get(thread)
        else {
            return false;
        };
        if entries.iter().any(|entry| {
            Some(entry.seq) > *after && matches!(&entry.event,
                ThreadEvent::WorkingFolderRebound { working_directory } if working_directory == path)
        }) {
            self.shell.folders.rebind.remove(thread);
            return true;
        }
        false
    }

    pub(in crate::view) fn reject_rebind(
        &mut self,
        thread: Option<&ThreadId>,
        request: RequestId,
        kind: RejectionKind,
    ) -> bool {
        let state = self.shell.folders.rebind.iter_mut().find_map(|(id, state)| {
            (thread.is_none_or(|thread| thread == id)
                && matches!(state, Rebind::Sending { request: expected, .. } if *expected == request))
                .then_some(state)
        });
        let Some(state) = state else { return false };
        *state = Rebind::Failed(match kind {
            RejectionKind::WorkingFolderUnusable => {
                "That folder is unavailable. Choose a readable folder and try again."
            }
            RejectionKind::SubtreeTurnRunning => {
                "Wait for this thread and its child threads to finish or stop them before changing the folder."
            }
            RejectionKind::ThreadNotFound => "This thread is no longer available.",
            RejectionKind::ThreadArchived => {
                "Restore this thread from Archive before changing its folder."
            }
            RejectionKind::Storage => {
                "Couldn’t save the working folder. Check avcode’s data folder and try again."
            }
            _ => "Couldn’t change the working folder. Try again.",
        });
        true
    }

    pub(super) fn rebind_notice(&self, thread: &ThreadId) -> Option<&'static str> {
        match self.shell.folders.rebind.get(thread)? {
            Rebind::Failed(text) => Some(text),
            _ => None,
        }
    }
}
