//! The way up the thread tree from an open child thread, as the title row
//! shows it: `Parent / <child>`, the parent a button that opens it.

use std::rc::Rc;

use gpui_kit::{Context, SharedString};

use super::{Page, WorkspaceView};
use crate::surface::harness_mark::harness_of;
use crate::thread_tab::ThreadTab;
use crate::title_row::ParentCrumb;

impl WorkspaceView {
    /// The crumb for `tab` when it is an open child thread whose parent the
    /// app knows; none on the New Thread screen and the Needs you page.
    pub(in crate::view) fn parent_crumb(
        &self,
        tab: Option<&ThreadTab>,
        cx: &Context<Self>,
    ) -> Option<ParentCrumb> {
        let tab =
            tab.filter(|_| self.new_thread.draft.is_none() && self.shell.page != Page::Attention)?;
        let child = self.summary(&tab.info.id)?;
        let parent = self.summary(child.info.parent.as_ref()?)?;
        let title = crate::thread_index::title(parent);
        let target = parent.info.id.clone();
        Some(ParentCrumb {
            parent_title: SharedString::from(
                crate::permission::visible_controls(&title).into_owned(),
            ),
            parent_harness: harness_of(parent),
            child_harness: harness_of(child),
            child_untitled: crate::thread_index::untitled(child),
            on_click: Rc::new(cx.listener(move |this, _, window, cx| {
                this.select_thread(&target, window, cx);
            })),
        })
    }
}
