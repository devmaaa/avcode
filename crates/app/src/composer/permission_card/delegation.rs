//! Draws the common review of a delegated launch in its deck card.

use avcode_events::ThreadId;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, v_flex};
use gpui_kit::*;

use crate::composer::deck::fit::{self, Fit};
use crate::permission::ReviewDetails;
use crate::surface::texture_button;
use crate::theme::scale::{radius, space, typography};
use crate::theme::tokens::Palette;
use crate::view::WorkspaceView;

pub(super) fn review(
    details: &ReviewDetails,
    thread: &ThreadId,
    item: usize,
    layout: super::target::Layout,
    room: Pixels,
    cx: &Context<WorkspaceView>,
) -> super::target::Drawn {
    let thread = thread.clone();
    let disclosure = Button::new("delegation-assignment-preview").on_click(cx.listener(
        move |view, _, _, cx| {
            view.toggle_delegation_preview(&thread, item, cx);
        },
    ));
    let colors = Palette::of(cx);
    let scroll = &layout.scroll;
    let source = scroll.source(details);
    let opened = layout.expanded;
    let width = (layout.width - space::XS * 2.).max(typography::CODE_SMALL.size);
    let line_height = layout.line_height();
    let form = if opened {
        Fit::Full
    } else {
        let height =
            super::target::wrapped_height(&source.target.label, width, line_height, room, cx);
        fit::fit(height, room, false)
    };
    let assignment = match form {
        Fit::Line => div().child(super::target::one_line(
            "permission-assignment",
            &source.target,
            &layout.paint,
            cx,
        )),
        _ => div().child(super::target::block(
            "permission-assignment",
            &source.target,
            &layout,
            scroll,
            cx,
        )),
    };
    // The card's one Exact control shows every value on it exactly.
    let exact = scroll.exact();
    let content = v_flex()
        .w_full()
        .px(space::XS)
        .gap(space::XXS)
        .children(details.title.iter().map(|title| {
            div()
                .id("permission-review-title")
                .test_support()
                .role(Role::Group)
                .aria_label(SharedString::from(title.text().to_owned()))
                .text_size(typography::LABEL.size)
                .line_height(typography::LABEL.line_height)
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text.primary)
                .child(crate::composer::reviewed_value::line(title, exact, cx))
        }))
        .children(
            details
                .launch
                .as_ref()
                .map(|context| super::target::launch_context(context, exact, cx)),
        )
        .children(
            details
                .scope
                .as_ref()
                .map(|scope| super::target::grant_scope(scope, exact, cx)),
        )
        .children(super::review_tools::notes(
            &source, details, form, scroll, cx,
        ))
        .child(assignment);
    let toggle = (form != Fit::Whole).then(|| {
        let disclosure = disclosure
            .xsmall()
            .aria_expanded(opened)
            .label(if opened {
                "Show less"
            } else {
                "Show more assignment"
            })
            .accessibility_label(if opened {
                "Show less assignment"
            } else {
                "Show more assignment"
            });
        texture_button::link("delegation-assignment-preview", disclosure, radius::SM, cx)
            .into_any_element()
    });
    let toggle = super::review_tools::controls(toggle, details, form, scroll, cx);
    super::target::Drawn::new(content, form, toggle, layout, room)
}
