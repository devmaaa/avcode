//! Separate Settings & Harnesses modal (`⌘,`) with Recessed Latch navigation
//! and installation readiness cards.

use avcode_events::Readiness;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
use crate::discovery::{self, Discovery, HarnessChoice};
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

/// Said once in Settings when the previous run ended while saving a
/// change that decides what runs.
fn earlier_unsaved(what: &str) -> String {
    format!(
        "Your last change to {what} wasn’t saved before avcode closed. The setting below is the one in use; choose it again if it isn’t what you want."
    )
}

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
            self.open_settings_modal(cx);
        }
        cx.notify();
    }

    pub(in crate::view) fn open_settings_modal(&mut self, cx: &mut Context<Self>) {
        self.shell.dir_picker = None;
        self.shell.settings_modal = Some(SettingsTab::Harnesses);
        if let Some(what) = self.shell.preferences.take_earlier_unsaved() {
            self.shell.settings_note = Some(earlier_unsaved(&what));
        }
        cx.notify();
    }

    pub(in crate::view) fn close_settings_modal(&mut self, cx: &mut Context<Self>) {
        self.shell.settings_note = None;
        if self.shell.settings_modal.take().is_some() {
            cx.notify();
        }
    }

    /// The note said once: a change the previous run did not save.
    fn settings_note(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let note = self.shell.settings_note.clone()?;
        Some(
            div()
                .id("settings-unsaved-note")
                .test_support()
                .text_size(typography::SMALL.size)
                .text_color(Palette::of(cx).state.tone(StateKind::Attention).foreground)
                .child(note),
        )
    }

    fn settings_body(&self, tab: SettingsTab, cx: &Context<Self>) -> Div {
        match tab {
            SettingsTab::Harnesses => self.harnesses_settings_body(cx),
            SettingsTab::Appearance => self.appearance_settings_body(cx),
            SettingsTab::Workspace => self.workspace_settings_body(cx),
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
        let body = self.settings_body(active_tab, cx);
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
                        .children(self.settings_note(cx))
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
                let pinned = choice.report.harness.index().and_then(|index| {
                    self.shell.preferences.value.harness_pins[index].as_deref()
                });
                provider_card(&choice, pinned, cx)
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
    choice: &HarnessChoice<'_>,
    pinned: Option<&std::path::Path>,
    cx: &Context<WorkspaceView>,
) -> Div {
    let label = discovery::label(&choice.driver);
    let kind = match choice.status {
        Readiness::Ready => StateKind::Success,
        Readiness::NotInstalled | Readiness::NotChecked => StateKind::Neutral,
        _ => StateKind::Attention,
    };
    let word = discovery::state_label(choice.status);
    let command = choice.sign_in_command();
    let install = matches!(choice.status, Readiness::NotInstalled)
        .then(|| discovery::instructions(&choice.driver))
        .flatten();
    let palette = Palette::of(cx);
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
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(typography::LABEL.size)
                                .line_height(overlay::NAME_LINE)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text.primary)
                                .child(label),
                        )
                        .child(provider_state(kind, word, cx)),
                )
                .child(
                    div()
                        .text_size(typography::MICRO.size)
                        .line_height(typography::MICRO.line_height)
                        .text_color(palette.text.muted)
                        .child(choice.detail()),
                )
                .children(installations(choice, pinned, cx))
                .children(provider_help(label, command, install, cx)),
        )
}

fn provider_state(kind: StateKind, word: &'static str, cx: &App) -> Div {
    let palette = Palette::of(cx);
    let tone = palette.state.tone(kind);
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
        .child(word)
}

fn provider_help(
    label: &'static str,
    command: Option<String>,
    install: Option<&'static str>,
    cx: &Context<WorkspaceView>,
) -> Option<AnyElement> {
    let button = if let Some(command) = command {
        let tooltip = command.clone();
        Button::new("copy-sign-in-command")
            .small()
            .label("Copy sign-in command")
            .tooltip(tooltip)
            .on_click(cx.listener(move |this, _, _, cx| {
                crate::clipboard::write(cx, ClipboardItem::new_string(command.clone()));
                this.discovery_recheck.copied_command();
            }))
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

mod installations;
use installations::installations;
