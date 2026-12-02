//! What a click anywhere on a parent row does: from one of its child
//! threads it goes back up to the parent (and opens the tree if folded);
//! on the parent itself it folds or opens the children; from anywhere
//! else it opens the parent.

use avcode_events::ThreadId;
use gpui_kit::{Context, Window};

use super::WorkspaceView;

/// Where the person is, seen from one parent row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Viewing {
    /// The parent itself is open.
    Parent,
    /// One of its descendants is open.
    Descendant,
    /// Any other thread or page.
    Elsewhere,
}

/// What the click does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ParentClick {
    /// Open the parent, its children as they are.
    Open,
    /// Open the parent and show its children.
    ReturnUp,
    /// Fold or open the children.
    Toggle,
}

pub(super) fn parent_click(viewing: Viewing) -> ParentClick {
    match viewing {
        Viewing::Parent => ParentClick::Toggle,
        Viewing::Descendant => ParentClick::ReturnUp,
        Viewing::Elsewhere => ParentClick::Open,
    }
}

/// Deeper than any tree the engine allows; a guard against a cycle.
const MAX_DEPTH: usize = 32;

impl WorkspaceView {
    /// Where the person is, seen from `parent`'s row.
    pub(super) fn viewing(&self, parent: &ThreadId, selected: bool) -> Viewing {
        if selected {
            return Viewing::Parent;
        }
        let mut current = self
            .active
            .as_ref()
            .and_then(|id| self.summary(id))
            .and_then(|open| open.info.parent.clone());
        for _ in 0..MAX_DEPTH {
            let Some(id) = current else {
                return Viewing::Elsewhere;
            };
            if &id == parent {
                return Viewing::Descendant;
            }
            current = self
                .summary(&id)
                .and_then(|thread| thread.info.parent.clone());
        }
        Viewing::Elsewhere
    }

    pub(super) fn click_parent(
        &mut self,
        parent: &ThreadId,
        (viewing, expanded): (Viewing, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match parent_click(viewing) {
            ParentClick::Toggle => self.toggle_children(parent, cx),
            ParentClick::ReturnUp => {
                if !expanded {
                    self.toggle_children(parent, cx);
                }
                self.select_thread(parent, window, cx);
            }
            ParentClick::Open => self.select_thread(parent, window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ParentClick, Viewing, parent_click};

    #[test]
    fn a_click_goes_up_from_a_child_and_folds_on_the_parent() {
        let cases = [
            (Viewing::Parent, ParentClick::Toggle),
            (Viewing::Descendant, ParentClick::ReturnUp),
            (Viewing::Elsewhere, ParentClick::Open),
        ];
        for (viewing, click) in cases {
            assert_eq!(parent_click(viewing), click, "{viewing:?}");
        }
    }
}
