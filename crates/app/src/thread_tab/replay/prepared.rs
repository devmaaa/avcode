//! Reduces a detached reading page while the live copy continues to apply entries.

use avcode_events::{RequestId, Seq, ThreadId, ThreadLogPage};

use super::window::HistoryWindow;
use super::{PageKind, ThreadTab};
use crate::thread::Thread;

pub(crate) struct Preparation {
    request: RequestId,
    thread: ThreadId,
    kind: PageKind,
    older: Option<Seq>,
    window: HistoryWindow,
    page: ThreadLogPage,
}

pub(crate) struct Prepared {
    request: RequestId,
    older: Option<Seq>,
    window: HistoryWindow,
    copy: Thread,
    reduced: usize,
}

impl ThreadTab {
    pub(crate) fn prepare_reading_page(
        &self,
        request: Option<RequestId>,
        page: ThreadLogPage,
    ) -> Result<Preparation, ThreadLogPage> {
        let Some(reading) = &self.history.reading else {
            return Err(page);
        };
        let Some((pending, kind)) = self.history.pending else {
            return Err(page);
        };
        if request != Some(pending) || !matches!(kind, PageKind::Older | PageKind::Newer) {
            return Err(page);
        }
        Ok(Preparation {
            request: pending,
            thread: self.info.id.clone(),
            kind,
            older: self.history.older,
            window: reading.archive.clone(),
            page,
        })
    }

    pub(crate) fn apply_reading_page(&mut self, page: Prepared) -> bool {
        let Some(reading) = &mut self.history.reading else {
            return false;
        };
        if self
            .history
            .pending
            .is_none_or(|(pending, _)| pending != page.request)
        {
            return false;
        }
        self.history.pending = None;
        self.history.older = page.older;
        reading.archive = page.window;
        self.history.note_reduced(page.reduced);
        self.replace_copy(page.copy);
        true
    }
}

impl Preparation {
    pub(crate) fn reduce(self) -> Prepared {
        let Self {
            request,
            thread,
            kind,
            mut older,
            mut window,
            page,
        } = self;
        let backwards = kind == PageKind::Older;
        if backwards {
            older = page.older_before;
        }
        let first = window.first();
        window.add(page, backwards);
        window.trim(backwards);
        if !backwards && first != window.first() {
            older = window.first();
        }
        let mut copy = Thread::new(thread);
        let reduced = window.project(&mut copy);
        Prepared {
            request,
            older,
            window,
            copy,
            reduced,
        }
    }
}
