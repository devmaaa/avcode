//! Keyboard-first switcher and its focus lifecycle.

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub(super) use super::switcher_card::overlay;
use super::switcher_card::{result_row, switcher_footer, switcher_height};
use super::{Direction, Page, WorkspaceView, switcher};
use crate::sidebar_status::Status;
use crate::surface::{EmptyState, TextureCard, etched_separator, texture_button};
use crate::theme::scale::{border, radius, space};
use crate::theme::tokens::{Palette, SurfaceRole};
use crate::thread_index::move_cursor;
use crate::{preferences, theme};
use switcher::{Command, ResultRow, Scope, Target};

pub(super) struct Switcher {
    input: Entity<InputState>,
    scope: Scope,
    results: Vec<ResultRow>,
    selection: Option<usize>,
    scroll: UniformListScrollHandle,
    return_focus: Option<FocusHandle>,
    result_focus: FocusHandle,
    _input_events: Subscription,
}

impl Switcher {
    fn replace_results(&mut self, results: Vec<ResultRow>) {
        self.results = results;
        self.selection = move_cursor(None, self.results.len(), 1);
        if let Some(index) = self.selection {
            self.scroll.scroll_to_item(index, ScrollStrategy::Top);
        }
    }

    fn move_selection(&mut self, step: i32) {
        self.selection = move_cursor(self.selection, self.results.len(), step);
        if let Some(index) = self.selection {
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }
}

impl WorkspaceView {
    pub(in crate::view) fn open_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shell.switcher.is_some() {
            self.close_switcher(window, cx);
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
        let return_focus = window.focused(cx);
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search titles, folders and harnesses")
        });
        let events = cx.subscribe_in(&input, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.filter_switcher(&input.read(cx).value(), cx);
            }
        });
        self.shell.switcher = Some(Switcher {
            input: input.clone(),
            scope: if self.shell.page == Page::Archived {
                Scope::Archive
            } else {
                Scope::Threads
            },

            results: Vec::new(),
            selection: None,
            scroll: UniformListScrollHandle::new(),
            return_focus,
            result_focus: cx.focus_handle(),
            _input_events: events,
        });
        self.filter_switcher("", cx);
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn filter_switcher(&mut self, query: &str, cx: &mut Context<Self>) {
        if let Some(switcher) = &mut self.shell.switcher {
            switcher.replace_results(switcher::search(
                &self.shell.summaries,
                &self.shell.history,
                query,
                switcher.scope,
            ));
            cx.notify();
        }
    }

    pub(in crate::view) fn refresh_switcher(&mut self, cx: &mut Context<Self>) {
        if let Some(switcher) = &mut self.shell.switcher {
            let query = switcher.input.read(cx).value();
            let previous = switcher
                .selection
                .and_then(|index| switcher.results.get(index))
                .map(|row| row.target.clone());
            let results = switcher::search(
                &self.shell.summaries,
                &self.shell.history,
                &query,
                switcher.scope,
            );
            switcher.selection = previous
                .and_then(|target| results.iter().position(|row| row.target == target))
                .or_else(|| move_cursor(None, results.len(), 1));
            switcher.results = results;
            if let Some(index) = switcher.selection {
                switcher
                    .scroll
                    .scroll_to_item(index, ScrollStrategy::Nearest);
            }
            cx.notify();
        }
    }

    fn close_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(switcher) = self.shell.switcher.take() {
            if let Some(focus) = switcher.return_focus {
                focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    fn toggle_switcher_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(switcher) = &mut self.shell.switcher {
            switcher.scope = switcher.scope.other();
            let input = switcher.input.clone();
            let query = input.read(cx).value();
            self.filter_switcher(&query, cx);
            input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub(super) fn switcher_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(switcher) = &mut self.shell.switcher else {
            return false;
        };
        match key.key.as_str() {
            "a" if key.modifiers.platform && key.modifiers.shift => {
                self.toggle_switcher_scope(window, cx);
            }
            "escape" => self.close_switcher(window, cx),
            "tab" => {
                if switcher.selection.is_some() && !switcher.result_focus.is_focused(window) {
                    switcher.result_focus.focus(window, cx);
                } else {
                    switcher
                        .input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
            }
            "up" | "down" | "pageup" | "pagedown" => {
                let step = match key.key.as_str() {
                    "up" => -1,
                    "pageup" => -6,
                    "pagedown" => 6,
                    _ => 1,
                };
                switcher.move_selection(step);
                cx.notify();
            }
            "enter" => {
                if let Some(index) = switcher.selection {
                    self.confirm_switcher(index, window, cx);
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn confirm_switcher(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self
            .shell
            .switcher
            .as_ref()
            .and_then(|switcher| switcher.results.get(index))
            .map(|row| row.target.clone())
        else {
            return;
        };
        self.close_switcher(window, cx);
        match target {
            Target::Thread(id) => self.select_thread(&id, window, cx),
            Target::Command(Command::New) => self.open_new_thread(None, window, cx),
            Target::Command(Command::Sidebar) => {
                self.change_preference(preferences::Change::ToggleSidebar, window, cx);
            }
            Target::Command(Command::Attention) => self.open_page(Page::Attention, window, cx),
            Target::Command(Command::NextAttention) => self.open_next_attention(window, cx),
            Target::Command(Command::Archived) => self.open_page(Page::Archived, window, cx),
            Target::Command(Command::Back) => self.navigate(Direction::Back, window, cx),
            Target::Command(Command::Forward) => self.navigate(Direction::Forward, window, cx),
        }
    }

    pub(in crate::view) fn switcher_overlay(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let switcher = self.shell.switcher.as_ref()?;
        let palette = Palette::of(cx);
        let hairline = border::hairline(window.scale_factor());
        let count = switcher.results.len();
        let card = TextureCard::new(SurfaceRole::Overlay)
            .rounded(radius::XL)
            .when(count > 0, TextureCard::fill)
            .child(switcher_filter(switcher, cx))
            .child(div().flex_none().h(hairline).bg(palette.surface.divider))
            .when(count == 0, |card| {
                card.child(
                    div().px(space::LG).py(space::LG).child(
                        EmptyState::new("No matching threads or commands")
                            .detail(
                                "Search matches titles, working folders, harnesses and commands.",
                            )
                            .hint("Esc", "Close")
                            .compact(),
                    ),
                )
            })
            .when(count > 0, |card| {
                card.child(
                    uniform_list(
                        "switcher-results",
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                            let Some(switcher) = &this.shell.switcher else {
                                return Vec::new();
                            };
                            range
                                .filter_map(|index| {
                                    let row = switcher.results.get(index)?;
                                    let focus = (switcher.selection == Some(index))
                                        .then_some(&switcher.result_focus);
                                    let status = match &row.target {
                                        Target::Thread(id) => {
                                            this.shell.summaries.get(id).map(|t| Status::of(t))
                                        }
                                        Target::Command(_) => None,
                                    };
                                    Some(
                                        result_row(row, status, index, focus, window, cx)
                                            .into_any_element(),
                                    )
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&switcher.scroll)
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .py(space::XS)
                    .px(space::SM),
                )
                .child(etched_separator(cx))
                .child(switcher_footer(count, palette))
            });
        Some(
            overlay(
                cx.listener(|this, _, window, cx| this.close_switcher(window, cx)),
                cx,
            )
            .child(
                div()
                    .id("thread-switcher")
                    .test_support()
                    .occlude()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(theme::SWITCHER_WIDTH)
                    .when(count > 0, |panel| {
                        panel.h(switcher_height(count, window.viewport_size().height))
                    })
                    .min_h_0()
                    .child(card),
            )
            .into_any_element(),
        )
    }
}

fn switcher_filter(switcher: &Switcher, cx: &Context<WorkspaceView>) -> Div {
    h_flex()
        .flex_none()
        .gap(space::SM)
        .p(space::SM)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(&switcher.input).aria_label("Search threads and commands")),
        )
        .child(texture_button::adopt(
            "switcher-scope",
            Button::new("switcher-scope")
                .small()
                .label(format!("Search {}", switcher.scope.other().label()))
                .tooltip("Switch search scope · ⌘⇧A")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_switcher_scope(window, cx);
                })),
            texture_button::Tone::Ghost,
            radius::SM,
            cx,
        ))
}
