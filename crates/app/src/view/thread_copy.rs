//! Copies a whole thread as Markdown. Its log is read page by page into a
//! separate window, so the thread on screen keeps its reading position and
//! copying never depends on scrolling or on how much of it is loaded. The
//! pages are replayed and the Markdown is written on a background task; the
//! window thread only moves pages and the finished text, and never copies
//! the conversation it holds.
//!
//! A copy says that it is working and when it is done, apart from the
//! composer's own notices. It writes the clipboard only if nothing was
//! copied since it began (`clipboard::unchanged`): anything the person
//! copied in the meantime, in avcode or elsewhere, wins, and a newer Copy
//! thread replaces an older one.

use avcode_events::{Command, ReplayPage, RequestId, ThreadId, ThreadLogPage};
use gpui_kit::*;

use super::WorkspaceView;
use crate::clipboard::{self, Mark};
use crate::thread::Thread;
use crate::thread::replay::Window as History;

pub(crate) mod worker;

/// Entries per page while reading a thread for a copy.
const PAGE_ENTRIES: u32 = 512;
const CLIPBOARD_BYTES: usize = 32 * 1024 * 1024;

use crate::thread_tab::copy_notice::CopyNotice;
#[cfg(feature = "snapshots")]
pub(crate) use crate::thread_tab::copy_notice::{COPIED, COPYING, SUPERSEDED};

pub(super) struct CopyLoad {
    thread: ThreadId,
    stage: Stage,
    /// The clipboard when the copy began.
    began: Mark,
}

enum Stage {
    Reading {
        request: RequestId,
        history: History,
    },
    /// The Markdown is being written; dropping the task stops it.
    Writing(#[allow(dead_code)] Task<()>),
}

impl WorkspaceView {
    pub(super) fn copy_thread(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_index().map(|index| &self.tabs[index]) else {
            return;
        };
        if tab.replay != crate::thread_tab::Replay::Ready || tab.copy.borrow().items().is_empty() {
            return;
        }
        // A newer copy replaces one still reading or writing.
        self.cancel_copy();
        let Some(tab) = self.active_index().map(|index| &self.tabs[index]) else {
            return;
        };
        let thread = tab.info.id.clone();
        let began = clipboard::mark(cx);
        self.say_copy(&thread, Some(CopyNotice::Copying));
        self.request_copy_page(thread, History::default(), None, began);
        cx.notify();
    }

    /// Whether a copy is reading the thread's log, for the off-screen checks.
    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_copy_reading(&self) -> bool {
        self.conversation
            .copy_load
            .as_ref()
            .is_some_and(|load| matches!(load.stage, Stage::Reading { .. }))
    }

    /// Drops a copy still reading pages or writing, and its words.
    pub(crate) fn cancel_copy(&mut self) {
        if let Some(load) = self.conversation.copy_load.take() {
            self.say_copy(&load.thread, None);
        }
    }

    fn request_copy_page(
        &mut self,
        thread: ThreadId,
        history: History,
        before: Option<avcode_events::Seq>,
        began: Mark,
    ) {
        let request = self.request_id();
        let command = Command::ReplayThread {
            thread: thread.clone(),
            after: None,
            page: Some(ReplayPage {
                before,
                limit: PAGE_ENTRIES,
                forward: false,
            }),
            request: Some(request),
        };
        if self.send_command(command) {
            self.conversation.copy_load = Some(CopyLoad {
                thread,
                stage: Stage::Reading { request, history },
                began,
            });
        } else {
            self.say_copy(&thread, None);
        }
    }

    pub(super) fn awaits_copy_page(&self, thread: &ThreadId, request: Option<RequestId>) -> bool {
        self.conversation.copy_load.as_ref().is_some_and(|load| {
            &load.thread == thread
                && matches!(load.stage, Stage::Reading { request: waiting, .. } if Some(waiting) == request)
        })
    }

    /// Adds a page read for a copy, then asks for the next older one or
    /// starts writing the whole thread.
    pub(super) fn receive_copy_page(&mut self, page: ThreadLogPage, cx: &mut Context<Self>) {
        let Some(CopyLoad {
            thread,
            stage: Stage::Reading { mut history, .. },
            began,
        }) = self
            .conversation
            .copy_load
            .take_if(|load| matches!(load.stage, Stage::Reading { .. }))
        else {
            return;
        };
        let older = page.older_before;
        history.prepend(page);
        if older.is_some() {
            self.request_copy_page(thread, history, older, began);
            return;
        }
        self.write_copy(thread, history, (false, began), cx);
    }

    /// A page for a copy was refused: copy the newer pages already read and
    /// say that it is only those, or say that nothing could be read.
    pub(super) fn reject_copy_page(&mut self, request: RequestId, cx: &mut Context<Self>) -> bool {
        let Some(CopyLoad {
            thread,
            stage: Stage::Reading { history, .. },
            began,
        }) = self.conversation.copy_load.take_if(
            |load| matches!(load.stage, Stage::Reading { request: waiting, .. } if waiting == request),
        )
        else {
            return false;
        };
        if history.is_empty() {
            self.say_copy(&thread, Some(CopyNotice::Unread));
        } else {
            self.write_copy(thread, history, (true, began), cx);
        }
        cx.notify();
        true
    }

    /// Writes the Markdown on a background task, then puts it on the
    /// clipboard unless something was copied since the copy began.
    fn write_copy(
        &mut self,
        thread: ThreadId,
        history: History,
        (partial, began): (bool, Mark),
        cx: &mut Context<Self>,
    ) {
        let title = self
            .summary(&thread)
            .map_or("New thread", |summary| summary.title.as_str())
            .to_owned();
        let id = thread.clone();
        let task = cx.spawn(async move |view, cx| {
            let markdown = cx
                .background_spawn(
                    async move { worker::run(|| markdown(&title, id, &history, partial)) },
                )
                .await;
            let _ = view.update(cx, |view, cx| view.finish_copy(markdown, cx));
        });
        self.conversation.copy_load = Some(CopyLoad {
            thread,
            stage: Stage::Writing(task),
            began,
        });
    }

    fn finish_copy(&mut self, markdown: String, cx: &mut Context<Self>) {
        let Some(load) = self
            .conversation
            .copy_load
            .take_if(|load| matches!(load.stage, Stage::Writing(_)))
        else {
            return;
        };
        let notice = if !fits_clipboard(markdown.len(), markdown.capacity()) {
            CopyNotice::TooLarge
        } else if clipboard::unchanged(&load.began, &clipboard::mark(cx)) {
            clipboard::write(cx, ClipboardItem::new_string(markdown));
            CopyNotice::Copied(clipboard::stamp(cx))
        } else {
            CopyNotice::Superseded
        };
        self.say_copy(&load.thread, Some(notice));
        cx.notify();
    }

    /// The copy's words, kept apart from the composer's own notices.
    fn say_copy(&mut self, thread: &ThreadId, notice: Option<CopyNotice>) {
        if let Some(index) = self.tab_index(thread) {
            self.tabs[index].copy_status = notice;
        }
    }

    /// Drops "Thread copied." from the active thread once the clipboard no
    /// longer holds the copy: anything copied since, by anyone.
    pub(super) fn settle_copy_notice(&mut self, cx: &App) {
        if let Some(index) = self.active_index()
            && let Some(notice) = self.tabs[index].copy_status
        {
            self.tabs[index].copy_status = notice.after_clipboard(clipboard::stamp(cx));
        }
    }
}

fn fits_clipboard(bytes: usize, capacity: usize) -> bool {
    // GPUI moves the String, creates NSData from its UTF-8 bytes and gives
    // those bytes to the pasteboard. Allow room for both handoff copies.
    capacity.saturating_add(bytes.saturating_mul(2)) <= CLIPBOARD_BYTES
}

/// Replays the pages read and writes them as Markdown, on the worker.
fn markdown(title: &str, thread: ThreadId, history: &History, partial: bool) -> String {
    worker::note_markdown();
    let mut copy = Thread::new(thread);
    history.replay(&mut copy);
    let markdown = crate::thread_markdown::thread(title, &copy);
    if partial {
        format!(
            "> This copy includes the newest history only: older history could not be read.\n\n{markdown}"
        )
    } else {
        markdown
    }
}

#[cfg(test)]
mod tests {
    use super::{CLIPBOARD_BYTES, fits_clipboard};

    #[test]
    fn copy_charges_the_finished_buffer_and_platform_copies() {
        let exact = CLIPBOARD_BYTES / 4;
        assert!(fits_clipboard(exact, exact * 2));
        assert!(!fits_clipboard(exact, exact * 2 + 1));
        assert!(!fits_clipboard(43 * 1024 * 1024, 43 * 1024 * 1024));
        assert!(!fits_clipboard(usize::MAX, usize::MAX));
    }
}
