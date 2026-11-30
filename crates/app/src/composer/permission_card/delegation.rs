//! The ordinary permission card's review content for a delegated launch.

use avcode_events::{PermissionModeCause, ThreadId, ToolCall, ToolCallContent};
use gpui_kit::component::button::Button;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::conversation::delegation::{folded_text, harness_label};
use crate::theme::scale::{space, typography};
use crate::theme::tokens::Palette;
use crate::thread::delegation::Delegation;
use crate::view::WorkspaceView;

pub(super) fn review(
    card: &Delegation,
    call: &ToolCall,
    thread: &ThreadId,
    expanded: bool,
    cx: &Context<WorkspaceView>,
) -> Option<Div> {
    let request = card.request.as_ref()?;
    let item = card.item?;
    let assignment = request
        .assignment
        .as_deref()
        .or_else(|| {
            call.content.iter().find_map(|content| match content {
                ToolCallContent::Text { text } => Some(text.as_str()),
                _ => None,
            })
        })
        .unwrap_or_default();
    let mode = card
        .link
        .as_ref()
        .map(|link| link.effective_mode)
        .or(request.effective_mode)
        .unwrap_or(request.requested_mode);
    let harness = harness_label(request.selection.harness);
    let mode_label = crate::permission_mode::label(mode);
    let requested = crate::permission_mode::label(request.requested_mode);
    let parent = crate::permission_mode::label(card.parent_mode);
    let mode = match request.mode_narrowing {
        Some(PermissionModeCause::Parent) => {
            format!("{mode_label} · Narrowed from {requested} because the parent runs in {parent}.")
        }
        Some(PermissionModeCause::Harness) => {
            format!("{mode_label} · Narrowed from {requested} for this harness.")
        }
        _ => mode_label.to_owned(),
    };
    let model = crate::permission::visible_controls(&request.selection.model);
    let view = cx.weak_entity();
    let thread = thread.clone();
    let disclosure = Button::new("delegation-assignment-preview").on_click(move |_, _, cx| {
        let _ = view.update(cx, |view, cx| {
            view.toggle_delegation_preview(&thread, item, cx);
        });
    });
    let colors = Palette::of(cx);
    Some(
        v_flex()
            .w_full()
            .px(space::XS)
            .gap(space::XXS)
            .child(
                div()
                    .text_size(typography::LABEL.size)
                    .line_height(typography::LABEL.line_height)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text.primary)
                    .child(crate::permission::visible_controls(&request.title).into_owned()),
            )
            .child(
                div()
                    .text_size(typography::SMALL.size)
                    .line_height(typography::SMALL.line_height)
                    .text_color(colors.text.muted)
                    .child(format!("{harness} · {model} · {mode}")),
            )
            .when(!assignment.is_empty(), |area| {
                area.child(folded_text(
                    &crate::permission::visible_controls(assignment),
                    "assignment",
                    expanded,
                    disclosure,
                    cx,
                ))
            }),
    )
}
