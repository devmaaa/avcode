//! Separate Settings & Harnesses modal (`⌘,`) with Recessed Latch navigation
//! and read-only CLI Discovery cards.

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
use crate::discovery::{self, Availability, Discovery};
use crate::preferences::{Appearance, Change, Grouping, Sort};
use crate::surface::press::{Press, looks};
use crate::surface::texture_button::{self, Dress, Scale, Tone};
use crate::surface::{
    Edge, EdgeOf as _, Entrance, EtchedSeparator, EtchedSeparatorVertical, IconButton, enter,
    scroll_area,
};
use crate::theme;
use crate::theme::motion;
use crate::theme::scale::{icon, overlay, radius, sidebar, space, typography};
use crate::theme::tokens::{Palette, StateKind, shadow};

const MODAL_WIDTH: Pixels = px(720.);
const MODAL_HEIGHT: Pixels = px(460.);
const NAV_WIDTH: Pixels = px(176.);
const HEAD_HEIGHT: Pixels = px(44.);
const SHEET_RADIUS: Pixels = px(15.);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SettingsTab {
    #[default]
    Harnesses,
    Appearance,
    Workspace,
}

impl SettingsTab {
    const ALL: [Self; 3] = [Self::Harnesses, Self::Appearance, Self::Workspace];

    const fn label(self) -> &'static str {
        match self {
            Self::Harnesses => "Harnesses & CLIs",
            Self::Appearance => "Appearance",
            Self::Workspace => "Workspace",
        }
    }

    const fn heading(self) -> &'static str {
        match self {
            Self::Harnesses => "Harnesses & CLIs",
            Self::Appearance => "Appearance",
            Self::Workspace => "Workspace & Sidebar",
        }
    }
}

impl WorkspaceView {
    /// Toggle the separate Settings & Harnesses modal (`⌘,`).
    pub(in crate::view) fn toggle_settings_modal(&mut self, cx: &mut Context<Self>) {
        if self.shell.settings_modal.is_some() {
            self.shell.settings_modal = None;
        } else {
            self.shell.dir_picker = None;
            self.shell.settings_modal = Some(SettingsTab::Harnesses);
        }
        cx.notify();
    }

    pub(in crate::view) fn open_settings_modal(&mut self, cx: &mut Context<Self>) {
        self.shell.dir_picker = None;
        self.shell.settings_modal = Some(SettingsTab::Harnesses);
        cx.notify();
    }

    pub(super) fn close_settings_modal(&mut self, cx: &mut Context<Self>) {
        if self.shell.settings_modal.take().is_some() {
            cx.notify();
        }
    }

    pub(in crate::view) fn settings_modal_overlay(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let active_tab = self.shell.settings_modal?;
        let palette = Palette::of(cx);
        let width = MODAL_WIDTH.min(window.viewport_size().width - space::XL * 2.);
        let height = MODAL_HEIGHT.min(window.viewport_size().height - space::XL * 2.);
        let nav = settings_nav(active_tab, cx);
        let body = match active_tab {
            SettingsTab::Harnesses => self.harnesses_settings_body(cx),
            SettingsTab::Appearance => self.appearance_settings_body(cx),
            SettingsTab::Workspace => self.workspace_settings_body(cx),
        };
        let main = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                h_flex()
                    .w_full()
                    .h(HEAD_HEIGHT)
                    .flex_none()
                    .px(space::LG)
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(typography::LABEL.size)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.text.primary)
                            .child(active_tab.heading()),
                    )
                    .child(
                        IconButton::new(
                            "settings-close",
                            "icons/close.svg",
                            "Close settings · Esc",
                        )
                        .compact()
                        .on_click(cx.listener(|this, _, _, cx| this.close_settings_modal(cx))),
                    ),
            )
            .child(EtchedSeparator)
            .child(
                scroll_area(
                    v_flex()
                        .id("settings-modal-body")
                        .py(overlay::BODY_Y)
                        .px(space::LG)
                        .gap(overlay::BODY_GAP)
                        .child(body),
                    &self.shell.settings_scroll,
                    cx,
                )
                .flex_1()
                .w_full(),
            );
        let card = div()
            .size_full()
            .rounded(SHEET_RADIUS)
            .bg(palette.surface.overlay.background)
            .shadow(shadow::modal(palette.dark))
            .overflow_hidden()
            .child(
                h_flex()
                    .size_full()
                    .child(nav)
                    .child(EtchedSeparatorVertical)
                    .child(main),
            );
        Some(
            enter(
                "settings-scrim",
                Entrance::Scrim,
                div()
                    .id("settings-modal-overlay")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(space::XL)
                    .bg(palette.surface.scrim)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.close_settings_modal(cx)),
                    )
                    .child(enter(
                        "settings-in",
                        Entrance::Dialog,
                        div()
                            .id("settings-modal-card")
                            .test_support()
                            .w(width)
                            .h(height)
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(card),
                    )),
            )
            .into_any_element(),
        )
    }

    fn harnesses_settings_body(&self, cx: &Context<Self>) -> Div {
        let palette = Palette::of(cx);
        let refresh = (!matches!(self.discovery, Discovery::Disabled)).then(|| {
            let unavailable = !self.discovery.can_refresh();
            let button = Button::new("settings-refresh-harnesses")
                .small()
                .label("Refresh")
                .disabled(unavailable)
                .on_click(cx.listener(|this, _, _, cx| this.refresh_discovery(cx)));
            let dress = Dress::new(Tone::Raised, Scale::Small).unavailable(unavailable);
            texture_button::adopt_dressed(
                "settings-refresh-harnesses",
                button,
                dress,
                radius::SM,
                cx,
            )
        });
        let choices: Vec<_> = self.discovery.choices().collect();
        v_flex()
            .w_full()
            .gap(space::SM)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(space::SM)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(typography::SMALL.size)
                            .text_color(palette.text.muted)
                            .child(
                                "avcode launches the official CLI you already installed and signed in to. No credentials are read or stored.",
                            ),
                    )
                    .children(refresh),
            )
            .children(self.discovery.message().map(|msg| {
                div()
                    .text_size(typography::SMALL.size)
                    .text_color(palette.text.secondary)
                    .child(msg)
            }))
            .children(choices.into_iter().map(|choice| {
                let label = discovery::label(&choice.driver);
                let version = match &choice.status {
                    Availability::Ready(version) => {
                        Some(format!("v{}", version.trim_start_matches('v')))
                    }
                    _ => None,
                };
                let detail = (!choice.status.ready()).then(|| choice.settings_detail());
                let path = choice.path.as_ref().map(|path| crate::permission::visible_controls(&path.to_string_lossy()).into_owned());
                let command = choice.sign_in_command();
                let install = matches!(choice.status, Availability::Missing)
                    .then(|| discovery::instructions(&choice.driver))
                    .flatten();
                let (kind, word) = match &choice.status {
                    Availability::Ready(_) => (StateKind::Success, "Signed in"),
                    Availability::SignedOut => (StateKind::Attention, "Sign in needed"),
                    Availability::Missing => (StateKind::Neutral, "Not installed"),
                    Availability::Unsupported => (StateKind::Attention, "Update needed"),
                    Availability::Unchecked(_) => (StateKind::Attention, "Unchecked"),
                };
                provider_card((label, version), (detail, path), (kind, word), (command, install), cx)
            }))
    }

    fn appearance_settings_body(&self, cx: &Context<Self>) -> Div {
        let current = self.shell.preferences.value.appearance;
        v_flex().w_full().gap(space::SM).child(setting_group(
            "Theme",
            [
                (
                    "System",
                    current == Appearance::System,
                    Change::Appearance(Appearance::System),
                ),
                (
                    "Light — Porcelain",
                    current == Appearance::Light,
                    Change::Appearance(Appearance::Light),
                ),
                (
                    "Dark — Anodized Graphite",
                    current == Appearance::Dark,
                    Change::Appearance(Appearance::Dark),
                ),
            ],
            cx,
        ))
    }

    fn workspace_settings_body(&self, cx: &Context<Self>) -> Div {
        let prefs = &self.shell.preferences.value;
        v_flex()
            .w_full()
            .gap(space::MD)
            .child(setting_group(
                "Group threads",
                [
                    (
                        "By working folder",
                        prefs.grouping == Grouping::Folder,
                        Change::Grouping(Grouping::Folder),
                    ),
                    (
                        "One list",
                        prefs.grouping == Grouping::Flat,
                        Change::Grouping(Grouping::Flat),
                    ),
                ],
                cx,
            ))
            .child(setting_group(
                "Sort threads",
                [
                    (
                        "Recent activity",
                        prefs.sort == Sort::Activity,
                        Change::Sort(Sort::Activity),
                    ),
                    (
                        "Creation time",
                        prefs.sort == Sort::Created,
                        Change::Sort(Sort::Created),
                    ),
                ],
                cx,
            ))
            .child(setting_group(
                "Sidebar width",
                [
                    (
                        "Compact",
                        prefs.sidebar_width == Some(theme::SIDEBAR_COMPACT),
                        Change::SidebarWidth(theme::SIDEBAR_COMPACT),
                    ),
                    (
                        "Wide",
                        prefs.sidebar_width == Some(theme::SIDEBAR_WIDE),
                        Change::SidebarWidth(theme::SIDEBAR_WIDE),
                    ),
                ],
                cx,
            ))
    }
}

fn settings_nav(active: SettingsTab, cx: &Context<WorkspaceView>) -> Div {
    let palette = Palette::of(cx);
    let nav = v_flex()
        .w(NAV_WIDTH)
        .h_full()
        .flex_none()
        .edge_of(Edge::Left, SHEET_RADIUS)
        .bg(palette.surface.sidebar.background)
        .py(overlay::NAV_Y)
        .px(space::SM)
        .gap(overlay::NAV_GAP)
        .child(
            div()
                .pt(overlay::NAV_LABEL_TOP)
                .px(space::SM)
                .pb(space::SM)
                .text_size(typography::MICRO.size)
                .line_height(typography::MICRO.line_height)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text.muted)
                .child("SETTINGS"),
        );
    SettingsTab::ALL.into_iter().fold(nav, |nav, tab| {
        let selected = tab == active;
        let row = h_flex()
            .id(("settings-tab", tab as usize))
            .w_full()
            .h(sidebar::THREAD)
            .px(sidebar::THREAD_PAD)
            .items_center()
            .rounded(sidebar::THREAD_RADIUS)
            .text_size(typography::ROW.size)
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                typography::ROW.weight
            })
            .text_color(if selected {
                palette.text.primary
            } else {
                palette.text.secondary
            })
            .child(tab.label())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.settings_modal = Some(tab);
                this.shell.settings_scroll = ScrollHandle::new();
                cx.notify();
            }));
        // The prototype's latch rows: the chosen one milled in, the others
        // fading the hover fill in over 100ms.
        let look = if selected {
            looks::latched(palette)
        } else {
            looks::row(palette, palette.text.secondary)
        };
        nav.child(
            Press::new(("settings-tab-face", tab as usize), row, look, motion::ROW)
                .rounded(sidebar::THREAD_RADIUS)
                .inked(),
        )
    })
}

fn setting_group<const N: usize>(
    title: &'static str,
    options: [(&'static str, bool, Change); N],
    cx: &Context<WorkspaceView>,
) -> Div {
    let palette = Palette::of(cx);
    v_flex()
        .w_full()
        .gap(space::XS)
        .child(
            div()
                .text_size(typography::SMALL.size)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text.muted)
                .child(title),
        )
        .child(
            h_flex().w_full().flex_wrap().gap(space::XS).children(
                options
                    .into_iter()
                    .enumerate()
                    .map(|(idx, (label, active, change))| {
                        let button =
                            Button::new((title, idx))
                                .small()
                                .label(label)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.change_preference(change.clone(), window, cx);
                                }));
                        // The chosen option stands out raised, as a chosen
                        // segment does; the others stay quiet.
                        let tone = if active { Tone::Raised } else { Tone::Ghost };
                        texture_button::adopt((title, idx), button, tone, radius::SM, cx)
                    }),
            ),
        )
}

/// One harness as discovery found it (`.provider-card`): its mark on a
/// raised tile, its name, what discovery says, and the state in words.
fn provider_card(
    (label, version): (&'static str, Option<String>),
    (detail, path): (Option<String>, Option<String>),
    (kind, word): (StateKind, &'static str),
    (command, install): (Option<String>, Option<&'static str>),
    cx: &Context<WorkspaceView>,
) -> Div {
    let palette = Palette::of(cx);
    let tone = palette.state.tone(kind);
    h_flex()
        .w_full()
        .py(overlay::CARD_Y)
        .px(overlay::CARD_X)
        .gap(overlay::CARD_GAP)
        .items_center()
        .rounded(overlay::CARD_RADIUS)
        .bg(palette.surface.paper_soft)
        .shadow(vec![BoxShadow {
            color: palette.surface.edge.into(),
            offset: Point::default(),
            blur_radius: Pixels::ZERO,
            spread_radius: overlay::RING,
            inset: false,
        }])
        .child(
            div()
                .size(overlay::TILE)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(overlay::TILE_RADIUS)
                .bg(palette.surface.window.background)
                .shadow(shadow::button(palette.dark, false))
                .child(
                    svg()
                        .path("icons/bot.svg")
                        .size(icon::HARNESS)
                        .text_color(palette.text.secondary),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    h_flex()
                        .gap(overlay::NAME_GAP)
                        .items_baseline()
                        .child(
                            div()
                                .text_size(typography::LABEL.size)
                                .line_height(overlay::NAME_LINE)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text.primary)
                                .child(label),
                        )
                        .children(version.map(|version| {
                            div()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(typography::MICRO.size)
                                .text_color(palette.text.muted)
                                .child(version)
                        })),
                )
                .children(path.map(|path| {
                    div()
                        .truncate()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(typography::MICRO.size)
                        .line_height(typography::MICRO.line_height)
                        .text_color(palette.text.muted)
                        .child(path)
                }))
                .children(detail.map(|detail| {
                    div()
                        .text_size(typography::MICRO.size)
                        .line_height(typography::MICRO.line_height)
                        .text_color(palette.text.muted)
                        .child(detail)
                }))
                .children(provider_help(label, command, install, cx)),
        )
        .child(
            h_flex()
                .flex_none()
                .gap(overlay::DOT_GAP)
                .text_size(typography::CAPTION.size)
                .text_color(if kind == StateKind::Attention {
                    tone.foreground
                } else {
                    palette.text.secondary
                })
                .child(div().size(overlay::DOT).rounded(radius::PILL).bg(tone.mark))
                .child(word),
        )
}

fn provider_help(
    label: &'static str,
    command: Option<String>,
    install: Option<&'static str>,
    cx: &App,
) -> Option<AnyElement> {
    let button = if let Some(command) = command {
        let tooltip = command.clone();
        Button::new("copy-sign-in-command")
            .small()
            .label("Copy sign-in command")
            .tooltip(tooltip)
            .on_click(move |_, _, cx| {
                crate::clipboard::write(cx, ClipboardItem::new_string(command.clone()));
            })
    } else {
        let url = install?;
        Button::new("harness-install-instructions")
            .small()
            .label("Installation instructions")
            .on_click(move |_, _, cx| cx.open_url(url))
    };
    Some(
        texture_button::adopt(
            format!("harness-help-{label}"),
            button,
            Tone::Ghost,
            radius::SM,
            cx,
        )
        .into_any_element(),
    )
}
