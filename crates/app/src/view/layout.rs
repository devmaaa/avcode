use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

mod notices;
pub(crate) mod reveal;

use super::WorkspaceView;
use super::shell::Page;
use super::sidebar::SidebarResize;
use crate::composer::dock::choice;
use crate::surface::texture_button::{self, Dress, Scale, Tone};
use crate::surface::{EmptyState, EtchedSeparatorVertical, KeyCap};
use crate::theme::scale::{radius, space, typography};
use crate::thread_tab::{Replay, ThreadTab};
use crate::title_row::{RowAction, TitleRow};
use crate::{composer, conversation, preferences, theme, thread_index, thread_status};

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.clock_frame();
        let permission_deadline = self.prepare_decisions(window, cx);
        self.settle_copy_notice(cx);
        let index = self.active_index();
        if let Some(index) = index {
            let tab = &mut self.tabs[index];
            tab.flush_streamed_search();
            let shown = tab.conversation_copy();
            if let Some(open) = &mut tab.native {
                open.sync(&shown.borrow());
            } else {
                tab.sync_list();
            }
        }
        self.fit_dock_editor(window, cx);
        let tab = index.map(|index| &self.tabs[index]);
        let panel_available = window.viewport_size().width >= theme::PANEL_BREAKPOINT;
        let show_panel = self.panel
            && panel_available
            && self.new_thread.draft.is_none()
            && self.shell.page != Page::Attention;
        let main_width = window.viewport_size().width - self.visible_sidebar_width(window);
        let colors = cx.theme();
        let layout = v_flex()
            .id("workspace")
            .relative()
            .size_full()
            .bg(colors.background)
            .text_color(colors.foreground)
            .text_size(typography::BODY.size)
            .line_height(typography::BODY.line_height)
            .font_family(colors.font_family.clone())
            .capture_key_down(cx.listener(Self::question_key_down))
            .capture_key_down(cx.listener(Self::deck_key_down))
            .capture_key_down(cx.listener(Self::permission_key_down))
            .capture_action(cx.listener(Self::guard_draft_paste))
            .on_drop(cx.listener(|this, _: &SidebarResize, _, cx| this.finish_sidebar_resize(cx)))
            .child(self.title_row(tab, show_panel, panel_available, window, cx))
            .children(self.connection_notice(cx))
            .children(self.draft_store_notice(window, cx))
            .children(self.list_failure(window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .children(
                        self.shell
                            .preferences
                            .value
                            .sidebar_visible
                            .then(|| self.sidebar(window, cx)),
                    )
                    .child(match self.new_thread.draft.as_ref() {
                        Some(draft) => self
                            .start_form(draft, main_width, window, cx)
                            .into_any_element(),
                        None if self.shell.page == Page::Attention => self
                            .attention_page(main_width, window.scale_factor(), cx)
                            .into_any_element(),
                        None => self
                            .main_column(
                                tab,
                                main_width - if show_panel { theme::PANEL } else { px(0.) },
                                window,
                                cx,
                            )
                            .into_any_element(),
                    })
                    .when(show_panel, |row| {
                        row.child(EtchedSeparatorVertical).child(
                            div()
                                .id("right-panel")
                                .test_support()
                                .w(theme::PANEL)
                                .h_full()
                                .flex_none()
                                .bg(colors.sidebar),
                        )
                    }),
            )
            .children(self.shell_notice(window, cx))
            .children(self.critical_save_line(false, cx))
            .children(self.switcher_overlay(window, cx))
            .children(self.dir_picker_overlay(window, cx))
            .children(self.settings_modal_overlay(window, cx))
            .children(self.delete_overlay(cx))
            .children(self.stop_overlay(cx))
            // Last, so it is painted after every label of the frame.
            .child(self.shell.clock.frame_marker());
        self.wake_permission_reviews(permission_deadline, cx);
        layout
    }
}

impl WorkspaceView {
    fn prepare_decisions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<std::time::Instant> {
        self.sync_dock_owner();
        let surface = self
            .visible_thread_index()
            .map(|index| super::dock::Surface::of(&self.tabs[index]));
        if self.dock.measured.begin(surface) {
            self.permissions.thread.clear();
        }
        self.restart_moved_card();
        let deadline = self.present_permissions(cx);
        self.sync_dock(window, cx);
        self.prepare_question(window, cx);
        deadline
    }

    fn connection_notice(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        self.conversation.disconnected.then(|| {
            div()
                .id("engine-stopped")
                .test_support()
                .role(Role::Alert)
                .px(space::MD)
                .py(space::XS)
                .text_size(typography::SMALL.size)
                .text_color(cx.theme().danger)
                .child(if self.new_thread.draft.is_some() {
                    "The engine stopped. Copy your draft, then restart avcode to send it."
                } else {
                    crate::rejection::ENGINE_STOPPED
                })
        })
    }

    fn main_column(
        &self,
        tab: Option<&ThreadTab>,
        width: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let colors = cx.theme();
        let Some(tab) = tab else {
            return self.empty_state(cx).into_any_element();
        };
        if let Some(open) = &tab.native {
            let summary = self.summary(&tab.info.id);
            let title = summary.map_or_else(|| "Thread".into(), thread_index::title);
            let folder = summary.and_then(|thread| thread.working_directory.as_deref());
            let measured = self.dock.measured.clone();
            return div()
                .flex_1()
                .min_w_0()
                .h_full()
                .on_children_prepainted(move |bounds, window, _| {
                    if let Some(area) = bounds.first() {
                        measured.record_area(*area, window);
                    }
                })
                .child(conversation::native::render(
                    tab,
                    open,
                    &title,
                    folder,
                    self.native_decision_card(tab, width, window, cx),
                    cx,
                ))
                .into_any_element();
        }
        let ready = self.composer_open(tab);
        let _ = colors;
        let measured = self.dock.measured.clone();
        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .children(self.delegated_header(tab, cx))
            .children(self.folder_notice(&tab.info.id, cx))
            .children(composer::search_bar::render(
                &tab.conversation.search,
                &self.conversation.search,
                tab.history.unsearched(),
                cx,
            ))
            // The thread scrolls at full height; the dock floats over its
            // bottom, and the thread's padding keeps its last line clear.
            .child(
                div()
                    .on_children_prepainted(move |bounds, window, _| {
                        if let Some(area) = bounds.first() {
                            measured.record_area(*area, window);
                        }
                    })
                    .id("thread-body")
                    .relative()
                    .overflow_hidden()
                    .flex_1()
                    .min_h_0()
                    .child(div().absolute().inset_0().child(self.thread_history(
                        tab,
                        self.thread_padding(tab),
                        cx,
                    )))
                    .child(composer::render(
                        tab,
                        &self.input,
                        self.thread_controls(tab, ready, width, window, cx),
                        cx,
                    )),
            )
            .into_any_element()
    }

    /// A native timeline's own request card, drawn outside the deck and
    /// measured the same way.
    fn native_decision_card(
        &self,
        tab: &ThreadTab,
        width: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let measured = self.dock.measured.clone();
        *tab.conversation.deck_frame.borrow_mut() = composer::deck::fit::Frame {
            visible: measured.visible(&tab.info.id),
            ..composer::deck::fit::Frame::default()
        };
        let card = self.draw_decision_card(tab, width, window, cx)?;
        let id = self
            .permissions
            .thread
            .value()
            .map(|(key, _, _)| key.id.clone())?;
        Some(self.measure_front(
            (tab.info.id.clone(), composer::deck::Card::Decision(id)),
            card,
        ))
    }

    fn thread_history(&self, tab: &ThreadTab, padding: Pixels, cx: &Context<Self>) -> Div {
        let (padding, covered) = reveal::find_viewport(tab, &self.dock.measured, padding);
        let history = match tab.replay {
            Replay::Ready => conversation::render(
                tab,
                self.summary(&tab.info.id)
                    .and_then(|thread| thread.working_directory.as_deref()),
                self.reply(tab),
                cx.weak_entity(),
                padding,
            )
            .into_any_element(),
            Replay::Waiting => centered().child("Opening thread…").into_any_element(),
            Replay::Failed => centered()
                .child(texture_button::adopt_dressed(
                    "retry-replay",
                    Button::new("retry-replay")
                        .label("Retry opening thread")
                        .disabled(self.conversation.disconnected)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(id) = this.active.clone() {
                                this.select_thread(&id, window, cx);
                            }
                        })),
                    Dress::new(Tone::Raised, Scale::Regular)
                        .unavailable(self.conversation.disconnected),
                    radius::SM,
                    cx,
                ))
                .into_any_element(),
        };
        v_flex()
            .absolute()
            .inset_0()
            .bottom(covered)
            .child(history)
            .children(self.history_actions(tab, cx))
    }

    /// The model the harness reported in use, by its catalogue name.
    pub(in crate::view) fn thread_model(&self, tab: &ThreadTab) -> Option<SharedString> {
        let copy = tab.copy.borrow();
        let summary = self.summary(&tab.info.id);
        let id = copy
            .model()
            .or_else(|| summary.and_then(|thread| thread.model.as_deref()))
            .filter(|model| !model.is_empty())?;
        Some(choice::model_name(self.thread_catalogue(tab), id).into())
    }

    /// The catalogue a thread uses, by the engine's rule.
    pub(in crate::view) fn thread_catalogue(
        &self,
        tab: &ThreadTab,
    ) -> Option<&avcode_events::HarnessCatalogue> {
        let delegated = self
            .summary(&tab.info.id)
            .and_then(|thread| thread.delegated_harness);
        self.catalogues
            .get(&crate::catalogues::key_for(&tab.info.driver, delegated))
    }

    /// Who answers in `tab`, for the line above each reply.
    fn reply(&self, tab: &ThreadTab) -> conversation::Reply {
        conversation::Reply {
            harness: crate::discovery::label(&tab.info.driver).into(),
        }
    }

    /// The thread's reasoning level, when the harness reported one, as a
    /// word for the model control ("High").
    pub(in crate::view) fn thread_reasoning(&self, tab: &ThreadTab) -> Option<SharedString> {
        let level = tab
            .copy
            .borrow()
            .models()
            .reported_level
            .clone()
            .or_else(|| {
                self.summary(&tab.info.id)
                    .and_then(|thread| thread.reasoning_level.clone())
            })?;
        choice::level_name(self.thread_catalogue(tab), &level).map(Into::into)
    }

    fn history_actions(&self, tab: &ThreadTab, cx: &Context<Self>) -> Option<impl IntoElement> {
        use crate::thread_tab::PageKind;
        use gpui_kit::component::Sizable as _;

        if tab.replay != Replay::Ready || self.conversation.disconnected {
            return None;
        }
        let (id, button) = match tab.history.retry() {
            Some(kind) if kind != PageKind::Newest => (
                "retry-history",
                Button::new("retry-history")
                    .label("Couldn’t load history. Retry")
                    .on_click(cx.listener(|this, _, _, cx| this.retry_history(cx))),
            ),
            _ if tab.history.has_older() => {
                let id = tab.info.id.clone();
                (
                    "load-older-history",
                    Button::new("load-older-history")
                        .label("Load older history")
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.load_older_near_top(&id, cx)),
                        ),
                )
            }
            _ => return None,
        };
        Some(
            h_flex()
                .absolute()
                .top(space::XS)
                .right(space::LG)
                .child(texture_button::adopt(
                    id,
                    button.small(),
                    Tone::Raised,
                    radius::SM,
                    cx,
                )),
        )
    }

    fn empty_state(&self, cx: &Context<Self>) -> impl IntoElement {
        if (self.list_failed || self.conversation.disconnected) && !self.shell.loaded {
            return centered().into_any_element();
        }
        if !self.shell.loaded {
            return centered()
                .child(EmptyState::new("Loading threads…"))
                .into_any_element();
        }
        let first = self.shell.summaries.is_empty();
        let state = if first {
            EmptyState::new("Start your first thread").detail(
                "A thread is one conversation with a coding agent about one working folder.",
            )
        } else {
            EmptyState::new("No thread open")
                .detail("Choose a thread in the list, find one by name, or start a new one.")
        };
        let new_thread = Button::new("empty-new-thread")
            .label("New thread")
            .tooltip("New thread · ⌘N")
            .child(KeyCap::new("⌘N").on_accent())
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_new_thread(None, window, cx);
            }));
        let new_thread = texture_button::adopt(
            "empty-new-thread",
            new_thread,
            Tone::Primary,
            radius::SM,
            cx,
        );
        let switcher = Button::new("empty-switcher")
            .label("Switch threads")
            .tooltip("Switch threads · ⌘K")
            .child(KeyCap::new("⌘K"))
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_switcher(window, cx);
            }));
        let switcher =
            texture_button::adopt("empty-switcher", switcher, Tone::Ghost, radius::SM, cx);
        centered()
            .child(
                state
                    .action(new_thread)
                    .action(switcher)
                    .when(!first, |state| {
                        state.hint("⌘⇧J", "Open the next request that needs you")
                    }),
            )
            .into_any_element()
    }

    fn title_row(
        &self,
        tab: Option<&ThreadTab>,
        show_panel: bool,
        panel_available: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> TitleRow {
        let sidebar_visible = self.shell.preferences.value.sidebar_visible;
        let sidebar_width = self.visible_sidebar_width(window);
        let (folder, title, meta) = self.title_row_context(tab, panel_available);
        let (back, forward) = self.shell.history.available();
        let mut row = TitleRow::new(sidebar_visible, sidebar_width, title)
            .parent(self.parent_crumb(tab, cx))
            .working_directory(folder)
            .meta(meta)
            .history(back, forward)
            .on_toggle_sidebar(cx.listener(|this, _, window, cx| {
                this.change_preference(preferences::Change::ToggleSidebar, window, cx);
            }))
            .on_back(cx.listener(|this, _, window, cx| {
                if let Ok(key) = Keystroke::parse("cmd-[") {
                    this.route_shell_key(&key, window, cx);
                }
            }))
            .on_forward(cx.listener(|this, _, window, cx| {
                if let Ok(key) = Keystroke::parse("cmd-]") {
                    this.route_shell_key(&key, window, cx);
                }
            }))
            .action(
                RowAction::new("title-switcher", "icons/search.svg", "Switch threads · ⌘K")
                    .on_click(cx.listener(|this, _, window, cx| this.open_switcher(window, cx))),
            );
        // The sidebar's list header holds New thread; with the sidebar hidden
        // the title row offers it instead.
        if !sidebar_visible {
            row = row.action(
                RowAction::new(
                    "title-new-thread",
                    "icons/square-pen.svg",
                    "New thread · ⌘N",
                )
                .expanded(self.new_thread.draft.is_some())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_new_thread(None, window, cx);
                })),
            );
        }

        if let Some(tab) = tab
            && self.new_thread.draft.is_none()
            && self.shell.page != Page::Attention
        {
            let archived = self
                .summary(&tab.info.id)
                .is_some_and(|thread| thread.archived);
            row = row
                .action(
                    RowAction::new(
                        "new-child-thread",
                        "icons/git-branch-plus.svg",
                        "New child thread",
                    )
                    .disabled(!tab.ready() || archived)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_new_thread(this.active.clone(), window, cx);
                    })),
                )
                .action(
                    RowAction::new(
                        "copy-thread",
                        "icons/copy.svg",
                        if tab.history.partial() {
                            "Copy loaded history as Markdown · ⌘⇧C"
                        } else {
                            "Copy the thread as Markdown · ⌘⇧C"
                        },
                    )
                    .disabled(tab.replay != Replay::Ready || tab.copy.borrow().items().is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.copy_thread(cx))),
                )
                .panel_toggle(
                    RowAction::new(
                        "side-panel",
                        "icons/panel-right.svg",
                        if show_panel {
                            "Hide panel"
                        } else {
                            "Show panel"
                        },
                    )
                    .selected(show_panel)
                    .disabled(!panel_available)
                    .expanded(show_panel)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if window.viewport_size().width >= theme::PANEL_BREAKPOINT {
                            this.toggle_panel(cx);
                        }
                    })),
                );
        }

        row
    }

    fn title_row_context(
        &self,
        tab: Option<&ThreadTab>,
        panel_available: bool,
    ) -> (Option<String>, SharedString, Option<SharedString>) {
        if let Some(draft) = self.new_thread.draft.as_ref() {
            let title = if draft.parent.is_some() {
                "New child thread"
            } else {
                "New thread"
            };
            let folder = self
                .new_thread
                .folder
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned());
            // The design's New Thread title row ends with the folder's path.
            let meta = folder.clone().map(SharedString::from);
            return (folder, title.into(), meta);
        }
        if self.shell.page == Page::Attention {
            return (None, "Needs you".into(), None);
        }
        let Some(tab) = tab else {
            return (None, SharedString::default(), None);
        };
        let summary = self.summary(&tab.info.id);
        let folder = summary.and_then(|thread| thread.working_directory.clone());
        let title = summary.map_or_else(|| "New thread".into(), thread_index::title);
        // The model answering, as the design ends the row, with how full
        // its context is; the usage while no model is known.
        let copy = tab.copy.borrow();
        let meta = match self.thread_model(tab) {
            Some(model) => Some(crate::context_fill::meta(&model, copy.usage()).into()),
            None => panel_available
                .then(|| copy.usage().map(thread_status::usage))
                .flatten()
                .map(SharedString::from),
        };
        drop(copy);
        (folder, title.into(), meta)
    }
}

fn centered() -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .justify_center()
        .items_center()
        .gap(space::SM)
        .px(space::XL)
        .text_align(TextAlign::Center)
}
