//! Hold one in-place cancellation question while its controls have focus.

use avcode_events::{DelegationId, ThreadId};
use gpui_kit::*;

use super::super::WorkspaceView;
use crate::conversation::delegation::command::Operation;

pub(in crate::view) struct Confirmation {
    parent: ThreadId,
    id: DelegationId,
    item: usize,
    keep: FocusHandle,
    confirm: FocusHandle,
    _blur: [Subscription; 2],
}

impl WorkspaceView {
    pub(crate) fn cancel_delegation_confirmation(
        &self,
        parent: &ThreadId,
        id: &DelegationId,
    ) -> Option<(&FocusHandle, &FocusHandle)> {
        let current = self.cancel_delegation.as_ref()?;
        (&current.parent == parent && &current.id == id)
            .then_some((&current.keep, &current.confirm))
    }

    pub(crate) fn ask_cancel_delegation(
        &mut self,
        parent: &ThreadId,
        id: &DelegationId,
        item: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let control = self.delegation_control(parent, &Operation::Cancel(id.clone()));
        if self.active.as_ref() != Some(parent) || control.pending || control.unavailable {
            return;
        }
        self.dismiss_cancel_delegation(cx);
        let keep = cx.focus_handle();
        let confirm = cx.focus_handle();
        let blur = [
            cx.on_blur(&keep, window, Self::cancel_confirmation_blurred),
            cx.on_blur(&confirm, window, Self::cancel_confirmation_blurred),
        ];
        self.cancel_delegation = Some(Confirmation {
            parent: parent.clone(),
            id: id.clone(),
            item,
            keep: keep.clone(),
            confirm,
            _blur: blur,
        });
        self.remeasure_cancel(parent, item);
        window.on_next_frame(move |window, cx| keep.focus(window, cx));
        cx.notify();
    }

    fn cancel_confirmation_blurred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_delegation.as_ref().is_some_and(|current| {
            !current.keep.is_focused(window) && !current.confirm.is_focused(window)
        }) {
            self.dismiss_cancel_delegation(cx);
        }
    }

    pub(crate) fn keep_delegation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_cancel_delegation(cx);
        self.focus_input(window, cx);
    }

    pub(in crate::view) fn dismiss_cancel_delegation(&mut self, cx: &mut Context<Self>) {
        if let Some(current) = self.cancel_delegation.take() {
            self.remeasure_cancel(&current.parent, current.item);
            cx.notify();
        }
    }

    pub(crate) fn confirm_cancel_delegation(
        &mut self,
        parent: &ThreadId,
        id: &DelegationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cancel_delegation_confirmation(parent, id).is_none() {
            return;
        }
        self.keep_delegation(window, cx);
        if self.active.as_ref() == Some(parent) && self.can_cancel_delegation(parent, id) {
            self.send_delegation_command(parent, Operation::Cancel(id.clone()), cx);
        }
    }

    fn can_cancel_delegation(&self, parent: &ThreadId, id: &DelegationId) -> bool {
        let Some(index) = self.tab_index(parent) else {
            return false;
        };
        let copy = self.tabs[index].copy.borrow();
        let Some(delegation) = copy.delegations.get(id) else {
            return false;
        };
        let child = delegation
            .link
            .as_ref()
            .and_then(|link| self.summary(&link.child));
        delegation.card_state(child).can_cancel()
    }

    fn remeasure_cancel(&self, parent: &ThreadId, item: usize) {
        if let Some(index) = self.tab_index(parent) {
            let tab = &self.tabs[index];
            if let Some(row) = tab.copy.borrow().timeline.row(item) {
                tab.list.remeasure_items(row..row + 1);
            }
        }
    }
}
