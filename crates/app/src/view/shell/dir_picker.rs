//! In-app native working directory navigator (`⌘O`).
//!
//! Lets the person browse local directories, filter by typing, drill in with
//! `Enter`, step back with `Backspace`, and add a folder with `⌘Enter` without
//! leaving the window, while keeping `Open in Finder` as a quiet fallback.

use std::path::PathBuf;

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use super::dir_browser::{DirBrowser, read_subdirectories};
use crate::surface::press::{self, Press, looks};
use crate::surface::texture_button::{self, Dress, Scale, Tone, texture};
use crate::surface::{
    Edge, EdgeOf as _, Entrance, EtchedSeparator, IconButton, KeyCap, enter, scroll_area,
};
use crate::theme::motion;
use crate::theme::scale::{control, dock, icon, overlay, radius, space, typography};
use crate::theme::tokens::{Palette, shadow};

const PALETTE_WIDTH: Pixels = px(500.);
const LIST_MAX_HEIGHT: Pixels = px(292.);
const TOP_BAR_HEIGHT: Pixels = px(46.);
const FOOTER_HEIGHT: Pixels = px(36.);
const ROW_HEIGHT: Pixels = px(34.);
const ROW_RADIUS: Pixels = px(8.);

pub(super) struct DirPicker {
    browser: DirBrowser,
    input: Entity<InputState>,
    /// The list's scroll; the keyboard keeps the highlighted row in view.
    scroll: ScrollHandle,
    return_focus: Option<FocusHandle>,
    load: Listing,

    _input_events: Subscription,
}

enum Listing {
    Loaded,
    Loading { _task: Task<()> },
    Unreadable(PathBuf),
}

impl WorkspaceView {
    /// Open or close the in-app directory navigator (`⌘O`).
    pub(in crate::view) fn open_dir_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shell.dir_picker.is_some() {
            self.close_dir_picker(window, cx);
            return;
        }
        if self
            .new_thread
            .draft
            .as_ref()
            .is_some_and(crate::new_thread::Draft::busy)
        {
            return;
        }
        self.shell.settings_modal = None;
        let return_focus = window.focused(cx);
        let home = std::env::home_dir();
        let initial = home.clone().unwrap_or_else(|| PathBuf::from("/"));
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("filter…"));
        let events = cx.subscribe_in(&input, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value().to_string();
                if let Some(picker) = &mut this.shell.dir_picker {
                    picker.browser.set_query(value);
                    cx.notify();
                }
            }
        });
        self.shell.dir_picker = Some(DirPicker {
            browser: DirBrowser::new(initial.clone(), home, Vec::new()),
            input: input.clone(),
            scroll: ScrollHandle::new(),
            return_focus,
            load: Listing::Loaded,
            _input_events: events,
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.navigate_dir_picker(initial, window, cx);
    }

    pub(super) fn close_dir_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker) = self.shell.dir_picker.take() {
            if let Some(focus) = picker.return_focus {
                focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    /// Show prepared folders instead of the disk's, so pictures never
    /// carry a real home folder's contents.
    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_directories(
        &mut self,
        home: PathBuf,
        names: &[(&str, bool)],
        cx: &mut Context<Self>,
    ) {
        if let Some(picker) = &mut self.shell.dir_picker {
            let entries = names
                .iter()
                .map(|&(name, has_children)| super::dir_browser::DirEntry {
                    name: name.to_owned(),
                    path: home.join(name),
                    has_children,
                })
                .collect();
            picker.load = Listing::Loaded;
            picker.browser = DirBrowser::new(home.clone(), Some(home), entries);
            cx.notify();
        }
    }

    fn navigate_dir_picker(
        &mut self,
        target: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &mut self.shell.dir_picker else {
            return;
        };
        if matches!(picker.load, Listing::Loading { .. }) {
            return;
        }
        let path = target.clone();
        let result = cx.background_spawn(async move { read_subdirectories(&path) });
        picker.load = Listing::Loading {
            _task: cx.spawn_in(window, async move |view, cx| {
                let result = result.await;
                let _ = cx.update(|window, cx| {
                    view.update(cx, |view, cx| {
                        let Some(picker) = &mut view.shell.dir_picker else {
                            return;
                        };
                        match result {
                            Ok(entries) => {
                                picker.load = Listing::Loaded;
                                let query = (picker.browser.current == target)
                                    .then(|| picker.browser.query.clone());
                                picker.browser.navigate(target, entries);
                                picker.scroll = ScrollHandle::new();
                                if let Some(query) = query {
                                    picker.browser.set_query(query);
                                } else {
                                    picker
                                        .input
                                        .update(cx, |input, cx| input.set_value("", window, cx));
                                }
                            }
                            Err(_) => picker.load = Listing::Unreadable(target),
                        }
                        cx.notify();
                    })
                });
            }),
        };
        cx.notify();
    }

    fn confirm_dir_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self
            .shell
            .dir_picker
            .as_ref()
            .filter(|picker| matches!(picker.load, Listing::Loaded))
            .map(|picker| picker.browser.target_to_add())
        else {
            return;
        };
        self.close_dir_picker(window, cx);
        if self.new_thread.draft.is_some() {
            self.change_first_folder(Some(target), window, cx);
        } else if let Some(path) = target.to_str() {
            self.open_in_folder(Some(path.to_owned()), window, cx);
        }
    }

    pub(super) fn dir_picker_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(picker) = &mut self.shell.dir_picker else {
            return false;
        };
        if key.modifiers.platform && key.key == "enter" {
            self.confirm_dir_picker(window, cx);
            return true;
        }
        match key.key.as_str() {
            "escape" => self.close_dir_picker(window, cx),
            "up" | "down" => {
                picker
                    .browser
                    .move_selection(if key.key == "up" { -1 } else { 1 });
                let header = 1 + usize::from(matches!(picker.load, Listing::Unreadable(_)));
                picker
                    .scroll
                    .scroll_to_item(picker.browser.selected + header);
                cx.notify();
            }
            "enter" => {
                let next = picker
                    .browser
                    .selected_entry()
                    .map(|entry| entry.path.clone())
                    .or_else(|| match &picker.load {
                        Listing::Unreadable(path) => Some(path.clone()),
                        _ => None,
                    });
                if let Some(next) = next {
                    self.navigate_dir_picker(next, window, cx);
                } else {
                    self.confirm_dir_picker(window, cx);
                }
            }
            "backspace" if picker.browser.query.is_empty() => {
                if let Some(parent) = picker.browser.parent() {
                    self.navigate_dir_picker(parent, window, cx);
                }
            }
            _ => return false,
        }
        true
    }

    pub(in crate::view) fn dir_picker_overlay(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let picker = self.shell.dir_picker.as_ref()?;
        let palette = Palette::of(cx);
        let width = PALETTE_WIDTH.min(window.viewport_size().width - space::LG * 2.);
        let top = dir_top_bar(picker, cx);
        let body = dir_body(picker, self, cx);
        let footer = dir_footer(cx);
        let card = v_flex()
            .w_full()
            .rounded(radius::LG)
            .bg(palette.surface.overlay.background)
            .shadow(shadow::modal(palette.dark))
            .overflow_hidden()
            .child(top)
            .child(EtchedSeparator)
            .child(scroll_area(body, &picker.scroll, cx))
            .child(EtchedSeparator)
            .child(footer);
        Some(
            enter(
                "dir-picker-scrim",
                Entrance::Scrim,
                div()
                    .id("dir-picker-overlay")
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
                        cx.listener(|this, _, window, cx| this.close_dir_picker(window, cx)),
                    )
                    .child(enter(
                        "dir-picker-in",
                        Entrance::Dialog,
                        div()
                            .id("dir-picker-card")
                            .test_support()
                            .w(width)
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(card),
                    )),
            )
            .into_any_element(),
        )
    }
}

fn dir_top_bar(picker: &DirPicker, cx: &Context<WorkspaceView>) -> Div {
    let palette = Palette::of(cx);
    let parent = picker.browser.parent();
    let prefix = picker.browser.display_prefix();
    let can_add = matches!(picker.load, Listing::Loaded);
    h_flex()
        .w_full()
        .h(TOP_BAR_HEIGHT)
        .pl(space::SM)
        .pr(overlay::TOP_PAD_RIGHT)
        .gap(overlay::TOP_GAP)
        .items_center()
        .child(
            IconButton::new(
                "dir-picker-back",
                "icons/arrow-left.svg",
                "Parent directory · ⌫",
            )
            .compact()
            .disabled(parent.is_none() || matches!(picker.load, Listing::Loading { .. }))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(parent) = parent.clone() {
                    this.navigate_dir_picker(parent, window, cx);
                }
            })),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .text_size(typography::CODE.size)
                        .text_color(palette.text.primary)
                        .whitespace_nowrap()
                        .child(prefix),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&picker.input).appearance(false).pl_0()),
                ),
        )
        .child(texture_button::press(
            "dir-picker-add",
            texture(
                Button::new("dir-picker-add"),
                Tone::Raised,
                Scale::Small,
                cx,
            )
            .flex_none()
            .accessibility_label("Add")
            .disabled(!can_add)
            .tooltip("Add working folder · ⌘↵")
            .child(
                h_flex()
                    .items_center()
                    .gap(dock::PILL_GAP)
                    .child(texture_button::label("Add"))
                    .child(KeyCap::new("⌘↵")),
            )
            .on_click(cx.listener(|this, _, window, cx| this.confirm_dir_picker(window, cx))),
            Dress::new(Tone::Raised, Scale::Small).unavailable(!can_add),
            cx,
        ))
}

fn dir_body(
    picker: &DirPicker,
    view: &WorkspaceView,
    cx: &Context<WorkspaceView>,
) -> impl StatefulInteractiveElement + Styled + IntoElement + 'static {
    let palette = Palette::of(cx);
    let list = if matches!(picker.load, Listing::Loading { .. }) {
        Vec::new()
    } else {
        picker.browser.filtered()
    };
    let selected = picker.browser.selected.min(list.len().saturating_sub(1));
    let recent = &view.shell.preferences.value.recent_folders;
    let notice = match &picker.load {
        Listing::Loading { .. } => Some("Reading directories…".into()),
        Listing::Unreadable(path) => {
            let hint = if list.is_empty() {
                " Press Return to retry."
            } else {
                ""
            };
            Some(format!("Couldn’t read {}.{hint}", path.display()))
        }
        Listing::Loaded if list.is_empty() => {
            Some("No matching subdirectories — press ⌘↵ to add this folder.".into())
        }
        Listing::Loaded => None,
    };
    let body = v_flex()
        .id("dir-picker-list")
        .w_full()
        .max_h(LIST_MAX_HEIGHT)
        .p(space::XS + space::XXS)
        .gap(overlay::LIST_GAP)
        .child(
            div()
                .px(overlay::ROW_X)
                .pt(space::XS)
                .pb(overlay::LABEL_BOTTOM)
                .text_size(typography::MICRO.size)
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.text.muted)
                .child("Directories"),
        )
        .children(notice.map(|notice| dir_status(notice, palette)));
    dir_rows(body, list, selected, recent, view, cx).test_support()
}

fn dir_status(message: impl Into<SharedString>, palette: &Palette) -> Div {
    div()
        .px(space::MD)
        .py(space::LG)
        .text_size(typography::SMALL.size)
        .text_color(palette.text.muted)
        .child(message.into())
}

fn dir_rows(
    body: Stateful<Div>,
    list: Vec<&super::dir_browser::DirEntry>,
    selected: usize,
    recent: &[String],
    view: &WorkspaceView,
    cx: &Context<WorkspaceView>,
) -> Stateful<Div> {
    list.into_iter()
        .enumerate()
        .fold(body, |body, (idx, entry)| {
            let already_added = entry.path.to_str().is_some_and(|p| {
                recent.iter().any(|item| item == p)
                    || view
                        .shell
                        .summaries
                        .values()
                        .any(|s| s.working_directory.as_deref() == Some(p))
            });
            body.child(dir_entry_row(
                idx,
                entry,
                idx == selected,
                already_added,
                cx,
            ))
        })
}

fn dir_entry_row(
    idx: usize,
    entry: &super::dir_browser::DirEntry,
    highlighted: bool,
    already_added: bool,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let palette = Palette::of(cx);
    let path = entry.path.clone();
    let row = h_flex()
        .id(("dir-entry", idx))
        .test_support()
        .w_full()
        .h(ROW_HEIGHT)
        .px(overlay::ROW_X)
        .gap(overlay::ROW_GAP)
        .items_center()
        .rounded(ROW_RADIUS)
        .child(press::inked(
            svg()
                .path("icons/folder.svg")
                .size(icon::GLYPH)
                .flex_none()
                .text_color(palette.text.muted),
        ))
        .child(press::inked(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(typography::LABEL.size)
                .text_color(palette.text.secondary)
                .child(entry.name.clone()),
        ))
        .when(already_added, |row| {
            row.child(
                svg()
                    .path("icons/check.svg")
                    .size(icon::GLYPH)
                    .flex_none()
                    .text_color(palette.text.muted),
            )
        })
        .when(entry.has_children, |row| {
            row.child(
                svg()
                    .path("icons/chevron-right.svg")
                    .size(icon::GLYPH)
                    .flex_none()
                    .text_color(palette.text.muted),
            )
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            this.navigate_dir_picker(path.clone(), window, cx);
        }));
    // The keyboard highlight is held at once; the pointer's fill fades in
    // over the prototype's 90ms, and a press sinks the row (`scale(0.99)`).
    let look = looks::listed(
        palette,
        highlighted.then_some(palette.control.active),
        Vec::new(),
        palette.text.secondary,
    );
    Press::new(("dir-entry-face", idx), row, look, motion::CHILD_ROW).rounded(ROW_RADIUS)
}

fn dir_footer(cx: &Context<WorkspaceView>) -> Div {
    let palette = Palette::of(cx);
    h_flex()
        .w_full()
        .h(FOOTER_HEIGHT)
        .px(space::MD)
        .edge_of(Edge::Bottom, radius::LG)
        .bg(palette.surface.paper_soft)
        .items_center()
        .justify_between()
        .gap(space::SM)
        .child(
            h_flex()
                .items_center()
                .gap(space::SM)
                .text_size(typography::MICRO.size)
                .text_color(palette.text.muted)
                .child(
                    h_flex()
                        .items_center()
                        .gap(space::XS)
                        .child(KeyCap::new("↑"))
                        .child(KeyCap::new("↓"))
                        .child("Navigate"),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap(space::XS)
                        .child(KeyCap::new("↵"))
                        .child("Open"),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap(space::XS)
                        .child(KeyCap::new("⌫"))
                        .child("Back"),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap(space::XS)
                        .child(KeyCap::new("Esc"))
                        .child("Close"),
                ),
        )
        .child(texture_button::quiet_button(
            "dir-picker-finder",
            texture_button::clear(Button::new("dir-picker-finder"), cx)
                .flex_none()
                .h(control::MIN_HIT_AREA)
                .px(overlay::FINDER_X)
                .rounded(radius::SM)
                .text_color(palette.text.muted)
                .child(
                    div()
                        .text_size(typography::CAPTION.size)
                        .child("Open in Finder"),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_dir_picker(window, cx);
                    if this.new_thread.draft.is_none() {
                        this.open_new_thread(None, window, cx);
                    }
                    this.choose_folder(window, cx);
                })),
            radius::SM,
            false,
            cx,
        ))
}
