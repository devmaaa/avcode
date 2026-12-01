use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, h_flex};
use gpui_kit::*;

use crate::conversation::{child_card, child_header};
use crate::surface::StatusPill;
use crate::theme::scale;
use crate::theme::tokens::{Palette, StateKind};
use crate::thread_index;
use crate::thread_tab::ThreadTab;

use super::WorkspaceView;

impl WorkspaceView {
    pub(in crate::view) fn delegated_header(
        &self,
        tab: &ThreadTab,
        cx: &Context<Self>,
    ) -> Option<child_header::Strip> {
        let copy = tab.copy.borrow();
        let summary = self.summary(&tab.info.id);
        let delegated = summary.is_some_and(|thread| thread.delegated_harness.is_some());
        let parent_id = copy
            .delegations
            .assignment_parent
            .as_ref()
            .or_else(|| delegated.then_some(tab.info.parent.as_ref()).flatten())?;
        let parent = self.summary(parent_id);
        let title = parent.map_or_else(|| "Parent thread".into(), thread_index::title);
        let title = crate::permission::visible_controls(&title).into_owned();
        let destination = parent_id.clone();
        let origin = match copy.items().last() {
            Some(crate::thread::Item::TurnEnd {
                stop_origin: Some(origin),
                ..
            }) => match origin {
                avcode_events::StopOrigin::Person => Some("You stopped it"),
                avcode_events::StopOrigin::SubtreeStop => Some("Stopped by parent"),
                avcode_events::StopOrigin::CancelledDelegation => Some("Delegation cancelled"),
                avcode_events::StopOrigin::Unknown => None,
            },
            _ => None,
        };
        let stopped = origin.or_else(|| {
            self.delegated_stop_from_parent(&tab.info.id, parent_id)
                .then_some("Stopped by parent")
        });
        let first = child_header::line()
            .child(child_header::back(
                Button::new("back-to-delegation-parent")
                    .label("Back")
                    .accessibility_label(format!("Back to parent thread, {title}"))
                    .tooltip(format!("Back to {title}"))
                    .disabled(parent.is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.select_thread(&destination, window, cx);
                    })),
            ))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(scale::space::SM)
                    .child(
                        svg()
                            .path(child_card::DELEGATED_MARK)
                            .size(scale::icon::XS)
                            .flex_none()
                            .text_color(Palette::of(cx).text.muted),
                    )
                    .child(child_header::origin("Delegated by", title, cx)),
            )
            .children(stopped.map(|label| StatusPill::new(StateKind::Attention, label)));
        Some(child_header::Strip::new([first.into_any_element()]))
    }
}
