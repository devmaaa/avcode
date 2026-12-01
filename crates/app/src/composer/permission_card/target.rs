//! The exact command, path or host a permission request is about, composed
//! as one block: a sunken well nested in the card with the input (its head
//! and tail when it is long, the hidden count between them), a footer inside
//! the well with the harness's own title and the way to the full input, and
//! the grant's scope and folder under it.

use avcode_events::{PermissionId, ThreadId};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::preview::{Preview, preview};
use crate::markdown;
use crate::permission::ReviewDetails;
use crate::surface::{EtchedSeparator, TextureCard};
use crate::theme::scale::{column, control, space, typography};
use crate::theme::tokens::Palette;
use crate::tool_card::contained_scroll;
use crate::view::WorkspaceView;

#[derive(Clone, Copy)]
pub(crate) struct Layout {
    pub(crate) expanded: bool,
    /// The well's width after the surrounding card and column insets.
    pub(crate) width: Pixels,
}

pub(crate) fn review(
    details: &ReviewDetails,
    thread: &ThreadId,
    id: &PermissionId,
    layout: Layout,
    cx: &Context<WorkspaceView>,
) -> Div {
    let theme = base::Theme::global(cx);
    let font_tokens = &theme.tokens.typography;
    let mut wrapper = cx
        .text_system()
        .line_wrapper(font(font_tokens.mono.clone()), font_tokens.mono_md.size);
    let width = (layout.width - space::SM * 2.).max(typography::CODE.size);
    let mut shorten = |text| {
        preview(text, |line, starts| {
            starts.extend(
                wrapper
                    .wrap_line(
                        &[LineFragment::Text { text: line }],
                        width,
                        IndentAdjustment::NoIndent,
                    )
                    .map(|boundary| boundary.ix),
            );
        })
    };
    let target = [details.target.as_str()];
    let (target, target_short) = block(
        "permission-details",
        &target,
        layout.expanded,
        &mut shorten,
        cx,
    );
    let input: Vec<_> = details.input.iter().map(String::as_str).collect();
    let (input, input_short) = block(
        "permission-full-input",
        &input,
        layout.expanded,
        &mut shorten,
        cx,
    );
    let has_input = !details.input.is_empty();
    let body = v_flex()
        .px(space::SM)
        .py(space::XS)
        .child(target)
        .when(has_input, |body| {
            body.child(
                div()
                    .pt(space::XS)
                    .text_size(typography::SMALL.size)
                    .line_height(typography::SMALL.line_height)
                    .text_color(Palette::of(cx).text.muted)
                    .child("Full input from the harness"),
            )
            .child(input)
        });
    let footer = footer(
        details,
        target_short || input_short,
        thread,
        id,
        layout.expanded,
        cx,
    );
    let well = v_flex()
        .w_full()
        .child(
            div()
                .id(SharedString::from(format!(
                    "permission-well-{thread}-{}",
                    id.0
                )))
                .child(WellBody {
                    body,
                    has_input,
                    expanded: layout.expanded,
                }),
        )
        .when_some(footer, |well, footer| {
            well.child(EtchedSeparator).child(footer)
        });
    v_flex()
        .w_full()
        .gap(space::XS)
        .child(
            TextureCard::sunken()
                .rounded(column::WELL_RADIUS)
                .flat()
                .child(well),
        )
        .children(
            details
                .folder
                .as_ref()
                .map(|folder| detail_line(folder.clone(), cx)),
        )
        .children(details.scope.map(|scope| detail_line(scope, cx)))
}

fn block<'a>(
    id: &'static str,
    parts: &[&'a str],
    expanded: bool,
    mut shorten: impl FnMut(&'a str) -> Option<Preview<'a>>,
    cx: &App,
) -> (AnyElement, bool) {
    let mut body = div().id(id);
    let mut label = Vec::new();
    let mut plain = Vec::new();
    let mut can_expand = false;
    for (index, &part) in parts.iter().enumerate() {
        let preview = shorten(part);
        can_expand |= preview.is_some();
        if let Some(preview) = preview.filter(|_| !expanded) {
            body = append_plain(body, index, &mut plain, cx);
            label.push(format!(
                "{}\n… {} characters hidden …\n{}",
                preview.head, preview.hidden, preview.tail
            ));
            body = body.child(
                div()
                    .id(("shortened-input", index))
                    .child(shortened(&preview, cx)),
            );
        } else {
            label.push(part.to_owned());
            plain.push(part);
        }
    }
    let body = append_plain(body, parts.len(), &mut plain, cx);
    (
        body.test_support()
            .role(Role::Group)
            .aria_label(label.join("\n"))
            .into_any_element(),
        can_expand,
    )
}

fn append_plain(
    body: Stateful<Div>,
    index: usize,
    plain: &mut Vec<&str>,
    cx: &App,
) -> Stateful<Div> {
    if plain.is_empty() {
        return body;
    }
    let text = plain.join("\n");
    plain.clear();
    body.child(code(("permission-input", index), &text, cx))
}

#[derive(IntoElement)]
struct WellBody {
    body: Div,
    has_input: bool,
    expanded: bool,
}

impl RenderOnce for WellBody {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let area = div().id(("permission-review-body", usize::from(self.expanded)));
        if !self.has_input && !self.expanded {
            return div().child(area.child(self.body));
        }
        let handle = window
            .use_keyed_state(
                ("permission-review-scroll", usize::from(self.expanded)),
                cx,
                |_, _| ScrollHandle::new(),
            )
            .read(cx)
            .clone();
        let keyboard = handle.clone();
        let focus = Palette::of(cx).control.selected;
        let cap = (column::target_max() * 1.5).min(window.viewport_size().height * 0.34);
        let area = area
            .max_h(cap)
            .overflow_y_scroll()
            .tab_index(0)
            .role(Role::Group)
            .aria_label("Permission input. Use arrow keys or Page Up and Page Down to scroll.")
            .focus_visible(move |area| area.bg(focus))
            .on_key_down(move |event, window, cx| {
                scroll_input(event, &keyboard, window, cx);
            });
        let scrollbar = Scrollbar::vertical(&handle)
            .viewport_from_layout()
            .mode(ScrollbarMode::Always);
        div()
            .relative()
            .child(contained_scroll::with_handle(area, handle, self.body))
            .child(div().absolute().inset_0().child(scrollbar))
    }
}

fn scroll_input(event: &KeyDownEvent, handle: &ScrollHandle, window: &mut Window, cx: &mut App) {
    if event.keystroke.modifiers.modified() {
        return;
    }
    let delta = match event.keystroke.key.as_str() {
        "up" => typography::CODE.line_height,
        "down" => -typography::CODE.line_height,
        "pageup" => handle.bounds().size.height,
        "pagedown" => -handle.bounds().size.height,
        _ => return,
    };
    let before = handle.offset();
    let y = (before.y + delta).max(-handle.max_offset().y).min(px(0.));
    if y != before.y {
        handle.set_offset(point(before.x, y));
        window.refresh();
        cx.stop_propagation();
    }
}

/// The input in the code face, on the well's colour.
fn code(id: impl Into<ElementId>, text: &str, cx: &App) -> Div {
    let well = Palette::of(cx).surface.sunken.background;
    div()
        .w_full()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(typography::CODE.size)
        .line_height(typography::CODE.line_height)
        .child(markdown::literal(id, text, well.into(), cx))
}

/// A long input as its head and tail with the hidden count between them, the
/// count in the quiet face so it never reads as part of the command.
fn shortened(Preview { head, hidden, tail }: &Preview<'_>, cx: &App) -> Div {
    v_flex()
        .w_full()
        .child(code("permission-target-head", head, cx))
        .child(
            div()
                .text_size(typography::SMALL.size)
                .line_height(typography::CODE.line_height)
                .text_color(Palette::of(cx).text.muted)
                .child(format!("··· {hidden} characters hidden ···")),
        )
        .child(code("permission-target-tail", tail, cx))
}

/// The well's footer: the harness's own title on the left, the way to the
/// whole input on the right; absent when there is neither.
fn footer(
    details: &ReviewDetails,
    shortened: bool,
    thread: &ThreadId,
    id: &PermissionId,
    expanded: bool,
    cx: &Context<WorkspaceView>,
) -> Option<Div> {
    if details.title.is_none() && !shortened {
        return None;
    }
    let thread = thread.clone();
    let id = id.clone();
    let toggle = shortened.then(|| {
        Button::new("permission-expand-target")
            .ghost()
            .xsmall()
            .flex_none()
            .aria_expanded(expanded)
            .label(if expanded {
                "Show less"
            } else {
                "Show full input"
            })
            .tooltip(if expanded {
                "Show the head and tail only"
            } else {
                "Show the whole input; it scrolls when long"
            })
            .on_click(cx.listener(move |view, _, _, cx| {
                view.toggle_permission_target(&thread, &id, cx);
            }))
    });
    Some(
        h_flex()
            .w_full()
            .min_h(control::BUTTON_SM)
            .pl(space::SM)
            .pr(space::XS)
            .gap(space::SM)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .children(details.title.as_ref().map(|title| harness_title(title, cx))),
            )
            .children(toggle),
    )
}

pub(crate) fn harness_title(title: &str, cx: &App) -> impl IntoElement {
    let label = SharedString::from(format!("Harness title · {title}"));
    let palette = Palette::of(cx);
    div()
        .min_w_0()
        .truncate()
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(palette.text.muted)
        .child(label.clone())
        .id("permission-harness-title")
        .test_support()
        .role(Role::Group)
        .aria_label(label)
}

fn detail_line(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .px(space::XS)
        .min_w_0()
        .line_clamp(2)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child(text.into())
}
