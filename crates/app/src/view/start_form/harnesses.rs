//! Harness discovery choices and official setup links.

use avcode_engine::Script;
use avcode_events::DriverSpec;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Draft, Edit, Menu, WorkspaceView, field_label};
use crate::discovery::{self, Availability, HarnessChoice};
use crate::surface::{StatusPill, TextureCard};
use crate::theme;
use crate::theme::scale::{icon, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind};

impl WorkspaceView {
    pub(super) fn harness_choices(&self, draft: &Draft, cx: &Context<Self>) -> Div {
        let colors = cx.theme();
        let busy = draft.busy();
        let selected = draft.driver.as_ref();
        v_flex()
            .gap(space::XS)
            .child(
                h_flex()
                    .justify_between()
                    .gap(space::SM)
                    .child(field_label("Harness setup"))
                    .when(
                        !matches!(self.discovery, discovery::Discovery::Disabled),
                        |heading| {
                            heading.child(
                                Button::new("refresh-harnesses")
                                    .ghost()
                                    .small()
                                    .label("Refresh")
                                    .disabled(busy || !self.discovery.can_refresh())
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.refresh_discovery(cx)),
                                    ),
                            )
                        },
                    ),
            )
            .children(self.discovery.message().map(|message| {
                div()
                    .text_size(typography::LABEL.size)
                    .text_color(colors.muted_foreground)
                    .child(message)
            }))
            .children(
                (!matches!(self.discovery, discovery::Discovery::Disabled)
                    && self.discovery.choices().next().is_none())
                .then(|| discovery_help(cx)),
            )
            .children(
                self.discovery
                    .choices()
                    .map(|choice| harness_row(choice, selected, busy, cx)),
            )
    }
}

/// The word for a harness's state, as a pill, so the state never rests on
/// grey text alone.
fn status_pill(status: &Availability) -> StatusPill {
    let word = status.issue().unwrap_or("Signed in");
    let kind = match status {
        Availability::Ready(_) => StateKind::Success,
        Availability::SignedOut | Availability::Missing => StateKind::Neutral,
        Availability::Unsupported | Availability::Unchecked(_) => StateKind::Attention,
    };
    match kind {
        StateKind::Neutral => StatusPill::new(kind, word),
        _ => StatusPill::new(kind, word).icon(StatusPill::default_icon(kind)),
    }
}

fn harness_row(
    choice: HarnessChoice,
    selected: Option<&DriverSpec>,
    busy: bool,
    cx: &Context<WorkspaceView>,
) -> AnyElement {
    let palette = Palette::of(cx);
    let label = discovery::label(&choice.driver);
    let detail = choice.status.detail();
    let chosen = Some(&choice.driver) == selected && choice.status.ready();
    let note = match &choice.status {
        Availability::Ready(version) => version.clone(),
        _ => detail.clone(),
    };
    let content = h_flex()
        .w_full()
        .min_w_0()
        .gap(space::MD)
        .px(space::MD)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .child(
                    div()
                        .text_size(typography::LABEL.size)
                        .line_height(typography::LABEL.line_height)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.text.primary)
                        .child(label),
                )
                .child(
                    div()
                        .w_full()
                        .text_align(TextAlign::Left)
                        .truncate()
                        .text_size(typography::SMALL.size)
                        .line_height(typography::SMALL.line_height)
                        .text_color(palette.text.muted)
                        .child(note),
                ),
        )
        .child(status_pill(&choice.status))
        .child(
            div()
                .flex()
                .flex_none()
                .size(icon::XS)
                .children(chosen.then(|| {
                    svg()
                        .path("icons/check.svg")
                        .size(icon::XS)
                        .text_color(palette.accent.fill)
                })),
        );
    if let Availability::Ready(_) = choice.status {
        let layer = palette.surface.raised;
        Button::new(label)
            .outline()
            .w_full()
            .h(theme::HARNESS_ROW)
            .justify_start()
            .p_0()
            .rounded(radius::MD)
            .bg(if chosen {
                palette.accent.soft
            } else {
                layer.background
            })
            .border_color(if chosen {
                palette.accent.border
            } else {
                layer.border_outer
            })
            .selected(chosen)
            .toggled(chosen)
            .accessibility_label(format!("{label}, {detail}"))
            .disabled(busy)
            .child(content)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.change_draft(Edit::Driver(choice.driver.clone()), cx);
            }))
            .into_any_element()
    } else {
        TextureCard::raised()
            .rounded(radius::MD)
            .flat()
            .child(
                h_flex()
                    .min_h(theme::HARNESS_ROW)
                    .items_center()
                    .pr(space::XS)
                    .child(content)
                    .children(discovery::instructions(&choice.driver).map(|url| {
                        Button::new(format!("{label}-instructions"))
                            .ghost()
                            .small()
                            .label("Help")
                            .accessibility_label(format!("{label} setup instructions"))
                            .on_click(move |_, _, cx| cx.open_url(url))
                    })),
            )
            .into_any_element()
    }
}

pub(super) fn demo_menu(draft: &Draft, cx: &Context<WorkspaceView>) -> impl IntoElement {
    let selected = match &draft.driver {
        Some(DriverSpec::Scripted { script }) => Script::CATALOGUE
            .iter()
            .find(|(id, _)| id == script)
            .map(|(id, label)| (*id, *label)),
        _ => None,
    };
    let view = cx.weak_entity();
    h_flex()
        .gap(space::SM)
        .justify_between()
        .child(
            h_flex()
                .gap(space::SM)
                .child(field_label("Harness"))
                .children(draft.driver.as_ref().map(|driver| {
                    div()
                        .text_size(typography::SMALL.size)
                        .text_color(cx.theme().muted_foreground)
                        .child(discovery::label(driver))
                })),
        )
        .child(
            Button::new("choose-demo")
                .secondary()
                .small()
                .dropdown_caret(true)
                .label(selected.map_or("Use a demo", |(_, label)| label))
                .accessibility_label(selected.map_or_else(
                    || "Choose a demo".into(),
                    |(_, label)| format!("Demo, {label}"),
                ))
                .disabled(draft.busy())
                .dropdown_menu(move |menu, _, _| {
                    Script::CATALOGUE
                        .iter()
                        .fold(menu, |menu, &(script, label)| {
                            let view = view.clone();
                            menu.item(
                                PopupMenuItem::new(label)
                                    .checked(selected.is_some_and(|(id, _)| id == script))
                                    .on_click(move |_, _, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            this.change_draft(
                                                Edit::Driver(DriverSpec::Scripted {
                                                    script: script.into(),
                                                }),
                                                cx,
                                            );
                                        });
                                    }),
                            )
                        })
                })
                .on_open_change(
                    cx.listener(|this, open, _, _| this.menu_changed(Menu::Demo, *open)),
                ),
        )
}

fn discovery_help(cx: &Context<WorkspaceView>) -> impl IntoElement {
    let _ = cx;
    Button::new("harness-instructions")
        .ghost()
        .small()
        .label("Setup instructions")
        .dropdown_caret(true)
        .dropdown_menu(|menu, _, _| {
            [
                DriverSpec::Claude,
                DriverSpec::Codex,
                DriverSpec::Antigravity,
            ]
            .into_iter()
            .fold(menu, |menu, driver| {
                let Some(url) = discovery::instructions(&driver) else {
                    return menu;
                };
                menu.item(
                    PopupMenuItem::new(discovery::label(&driver))
                        .on_click(move |_, _, cx| cx.open_url(url)),
                )
            })
        })
}
