use avcode_events::ToolCall;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::surface::texture_button::{self, Tone};
use crate::theme::scale::radius;
use crate::tool_card;

use super::Row;

impl Row<'_> {
    pub(super) fn tool(
        &self,
        call: &ToolCall,
        expanded: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        v_flex()
            .w_full()
            .child(tool_card::render(
                tool_card::Call {
                    call,
                    full_content: call
                        .payload
                        .content_at
                        .and_then(|seq| self.tool_review.content(seq)),
                    expanded,
                    acp: self
                        .view
                        .upgrade()
                        .is_some_and(|view| view.read(cx).uses_acp(self.tab)),
                    running: self.running,
                    working_directory: self.working_directory,
                    revision: self.thread.text_revision(self.index),
                    owner: (self.thread.id(), self.native),
                },
                self.disclosure(),
                window,
                cx,
            ))
            .children(self.load_tool_content(call, expanded, cx))
            .when(self.native.is_some(), |row| {
                row.children(
                    self.thread
                        .permissions_changed_by(self.index)
                        .iter()
                        .map(|&item| self.permission(&self.thread.items()[item], cx)),
                )
            })
            .into_any_element()
    }

    fn load_tool_content(
        &self,
        call: &ToolCall,
        expanded: bool,
        cx: &App,
    ) -> Option<impl IntoElement> {
        let seq = call.payload.content_at.filter(|_| expanded)?;
        let (label, enabled) = self.tool_review.load_label(seq)?;
        let view = self.view.clone();
        let thread = self.tab.clone();
        let button = Button::new(("load-tool-content", self.index))
            .ghost()
            .small()
            .disabled(!enabled)
            .label(label)
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |view, cx| view.request_tool_content(&thread, seq, cx));
            });
        Some(texture_button::adopt(
            ("load-tool-content", self.index),
            button,
            Tone::Ghost,
            radius::SM,
            cx,
        ))
    }
}
