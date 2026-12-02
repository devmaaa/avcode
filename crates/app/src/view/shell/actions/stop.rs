//! Confirm stopping a parent and its descendants in the workspace overlay.

use avcode_events::ThreadId;
use gpui_kit::component::{button::Button, h_flex};
use gpui_kit::*;

use super::{ThreadActions, WorkspaceView};
use crate::conversation::delegation::command::Operation;
use crate::surface::texture_button::{Tone, adopt};
use crate::surface::{
    TextureCard, card_description, card_footer, card_header, card_title, etched_separator,
};
use crate::theme::{
    self,
    scale::{radius, space},
    tokens::SurfaceRole,
};
use crate::view::shell::switcher_view::overlay;

impl WorkspaceView {
    pub(crate) fn ask_subtree_stop(
        &mut self,
        id: &ThreadId,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let control = self.delegation_control(id, &Operation::Stop);
        if self.active.as_ref() != Some(id) || control.pending || control.unavailable || count == 0
        {
            return;
        }
        let focus = cx.focus_handle();
        let confirm = cx.focus_handle();
        focus.focus(window, cx);
        self.shell.actions = Some(ThreadActions::Stop {
            id: id.clone(),
            count,
            focus,
            confirm,
        });
        cx.notify();
    }

    fn confirm_subtree_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ThreadActions::Stop { id, count, .. }) = &self.shell.actions else {
            return;
        };
        let id = id.clone();
        let current = self.delegated_stop_count(&id);
        if current != *count && current > 0 {
            self.ask_subtree_stop(&id, current, window, cx);
            return;
        }
        self.close_thread_actions(window, cx);
        if current > 0 {
            self.send_delegation_command(&id, Operation::Stop, cx);
        }
    }

    pub(in crate::view) fn stop_overlay(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let ThreadActions::Stop {
            id,
            count,
            focus,
            confirm,
        } = self.shell.actions.as_ref()?
        else {
            return None;
        };
        let name = self
            .summary(id)
            .map_or_else(|| "New thread".to_owned(), crate::thread_index::title);
        let title = if *count == 1 {
            "Stop 1 thread?".to_owned()
        } else {
            format!("Stop {count} threads?")
        };
        let description = format!(
            "Active work in “{}” and its child threads will stop.",
            crate::permission::visible_controls(&name)
        );
        let controls = h_flex()
            .w_full()
            .justify_end()
            .gap(space::XS)
            .child(adopt(
                "keep-subtree",
                Button::new("keep-subtree")
                    .label("Keep working")
                    .track_focus(focus)
                    .on_click(
                        cx.listener(|view, _, window, cx| view.close_thread_actions(window, cx)),
                    ),
                Tone::Raised,
                radius::SM,
                cx,
            ))
            .child(adopt(
                "confirm-subtree-stop",
                Button::new("confirm-subtree-stop")
                    .label(if *count == 1 {
                        "Stop thread"
                    } else {
                        "Stop threads"
                    })
                    .track_focus(confirm)
                    .on_click(
                        cx.listener(|view, _, window, cx| view.confirm_subtree_stop(window, cx)),
                    ),
                Tone::Danger,
                radius::SM,
                cx,
            ));
        let dialog = div()
            .id("stop-subtree-confirmation")
            .test_support()
            .role(Role::Dialog)
            .aria_label(title.clone())
            .occlude()
            .w_full()
            .max_w(theme::SWITCHER_WIDTH)
            .child(
                TextureCard::new(SurfaceRole::Overlay)
                    .rounded(radius::LG)
                    .child(
                        card_header()
                            .pt(space::LG)
                            .child(card_title(title, cx))
                            .child(card_description(description, cx)),
                    )
                    .child(etched_separator(cx))
                    .child(card_footer().child(controls)),
            );
        Some(
            overlay(
                cx.listener(|view, _, window, cx| view.close_thread_actions(window, cx)),
                cx,
            )
            .child(dialog)
            .into_any_element(),
        )
    }
}
