//! Audit lines and links to the owning thread's permission choices.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::conversation::note;
use crate::permission;
use crate::surface::texture_button;
use crate::theme::scale::radius;
use crate::theme::tokens::StateKind;
use crate::thread::Item;

use super::Row;

impl Row<'_> {
    pub(super) fn permission(&self, item: &Item, cx: &App) -> Div {
        let Item::Permission {
            id,
            tool_call,
            options,
            outcome,
            grant,
            automatic,
            ..
        } = item
        else {
            return div();
        };
        let title = permission::tool_title(self.thread.items(), *tool_call);
        if let Some(automatic) = automatic {
            return audit_line(automatic.timeline_line(title, grant.as_deref()), false, cx);
        }
        let decision = outcome.as_ref().map_or_else(
            || {
                if self.native.is_some() || self.running {
                    crate::thread_markdown::PERMISSION_WAITING
                } else {
                    "Turn ended before a decision"
                }
            },
            |outcome| permission::resolution(outcome, options),
        );
        let line = if self.native.is_some() && tool_call.is_some() {
            decision.to_owned()
        } else {
            title.map_or_else(
                || decision.to_owned(),
                |title| format!("{decision} · {title}"),
            )
        };
        let view = self.view.clone();
        let id = id.clone();
        let waiting = outcome.is_none() && (self.native.is_some() || self.running);
        let line = if waiting {
            waiting_line(line, cx)
        } else {
            audit_line(line, false, cx)
        };
        line.when(self.native.is_some() && outcome.is_none(), |line| {
            let element = SharedString::from(format!("native-answer-{}", id.0));
            let button = Button::new(element.clone())
                .small()
                .flex_none()
                .label("Go to permission choices")
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.focus_native_permission(&id, window, cx);
                    });
                });
            line.child(texture_button::link(element, button, radius::SM, cx))
        })
    }
}

/// A quiet permission history line: what was decided and by whom.
pub(super) fn audit_line(text: String, mode: bool, cx: &App) -> Div {
    let kind = if mode {
        note::Kind::new("icons/shield.svg", StateKind::Neutral)
    } else {
        note::Kind::new("icons/check.svg", StateKind::Neutral)
    };
    note::line(kind, text, cx)
}

/// A request that still waits for the person.
fn waiting_line(text: String, cx: &App) -> Div {
    note::line(
        note::Kind::new("icons/triangle-alert.svg", StateKind::Attention),
        text,
        cx,
    )
}
