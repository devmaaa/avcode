//! Translates thread setup controls into draft edits and engine commands.

use std::path::PathBuf;

use avcode_events::{Command, PermissionMode, ThreadId};
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::*;

use super::WorkspaceView;
use crate::composer::drafts::first::Place;
use crate::new_thread::{Draft, Edit, StartState};

mod first_message;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Sidebar,
    ThreadActions,
}

pub(super) struct DraftInput {
    pub(super) entity: Entity<TextareaState>,
    _events: Subscription,
}

impl DraftInput {
    pub(super) fn new(window: &mut Window, cx: &mut Context<WorkspaceView>) -> Self {
        let entity = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("What would you like to work on?")
                .auto_grow(1, 4)
                .submit_on_enter(true)
        });
        let events = cx.subscribe_in(
            &entity,
            window,
            |this, input, event, window, cx| match event {
                InputEvent::Change if this.new_thread.draft.is_some() => {
                    this.changed_first_message(input, window, cx);
                }
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => this.submit_new_thread(window, cx),
                _ => {}
            },
        );
        Self {
            entity,
            _events: events,
        }
    }
}

impl WorkspaceView {
    /// Saves the first message as it is edited. An edit past the draft
    /// limit that reached the editor another way than a paste is undone, so
    /// what is shown is always what is saved.
    pub(super) fn changed_first_message(
        &mut self,
        input: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = input.read(cx).value();
        if self.first_draft_locked() {
            let saved = self.first_message();
            if value.as_ref() != saved {
                let saved = SharedString::from(saved.to_owned());
                input.update(cx, |input, cx| input.set_value(saved, window, cx));
            }
            return;
        }
        if value.len() > crate::composer::drafts::MAX_DRAFT_BYTES {
            let saved = SharedString::from(self.first_message().to_owned());
            input.update(cx, |input, cx| input.set_value(saved, window, cx));
            self.change_draft(
                Edit::InputNotice(Some(crate::composer::drafts::LIMIT_NOTICE.into())),
                cx,
            );
            return;
        }
        if value.as_ref() != self.first_message() {
            if self
                .new_thread
                .draft
                .as_ref()
                .is_some_and(|draft| draft.input_notice.is_some())
            {
                self.change_draft(Edit::InputNotice(None), cx);
            }
            self.save_first_message(&value, cx);
        }
    }

    /// Save the visible text before changing its working folder or parent,
    /// even when the editor's Change event is still queued.
    pub(super) fn persist_first_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .new_thread
            .draft
            .as_ref()
            .is_some_and(|draft| !draft.busy())
        {
            let input = self.draft_input.entity.clone();
            self.changed_first_message(&input, window, cx);
        }
    }

    pub(crate) fn open_new_thread(
        &mut self,
        parent: Option<ThreadId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .new_thread
            .draft
            .as_ref()
            .is_some_and(|draft| draft.parent == parent)
        {
            self.focus_draft(window, cx);
            return;
        }
        let folder = parent
            .as_ref()
            .or(self.active.as_ref())
            .and_then(|id| self.summary(id))
            .and_then(|thread| thread.working_directory.clone())
            .or_else(|| self.shell.preferences.value.recent_folders.first().cloned());
        self.open_draft(parent, folder, window, cx);
    }

    pub(super) fn open_in_folder(
        &mut self,
        folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_draft(None, folder, window, cx);
    }

    fn open_draft(
        &mut self,
        parent: Option<ThreadId>,
        folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = Place::new(folder.as_deref(), parent.as_ref());
        if self.new_thread.draft.as_ref().is_some_and(Draft::busy)
            || self.first_place().as_ref() == Some(&place)
        {
            self.focus_draft(window, cx);
            return;
        }
        self.persist_first_editor(window, cx);
        self.park_draft_preview(window, cx);
        if !self.flush_drafts(window, cx) {
            return;
        }
        let return_focus = if self.new_thread.draft.is_none() {
            window.focused(cx)
        } else {
            self.new_thread_return_focus.take()
        };
        let prefs = &self.shell.preferences.value;
        let remembered = folder
            .as_ref()
            .and_then(|path| prefs.last_driver.get(path))
            .or_else(|| {
                parent
                    .as_ref()
                    .or(self.active.as_ref())
                    .and_then(|id| self.summary(id))
                    .map(|thread| &thread.info.driver)
            });
        let driver = self.discovery.draft_driver(remembered);
        let limit = self.parent_limit(parent.as_ref());
        self.new_thread.apply(Edit::Open(parent, limit));
        self.new_thread
            .apply(Edit::Defaults(folder.map(PathBuf::from), driver));
        self.new_thread_return_focus = return_focus;
        self.load_first_message(&place, limit, window, cx);
        self.focus_draft(window, cx);
        cx.notify();
    }

    pub(super) fn focus_draft(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.draft_input
            .entity
            .update(cx, |input, cx| input.focus(window, cx));
    }

    pub(super) fn remember_new_thread(&mut self) {
        let Some(folder) = self
            .new_thread
            .folder
            .as_deref()
            .and_then(std::path::Path::to_str)
        else {
            return;
        };
        if let Some(driver) = self
            .new_thread
            .draft
            .as_ref()
            .and_then(|draft| draft.driver.as_ref())
        {
            self.shell.preference(crate::preferences::Change::Started(
                folder.to_owned(),
                driver.clone(),
            ));
        }
    }

    pub(super) fn close_new_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_thread.draft.as_ref().is_some_and(Draft::busy) {
            return;
        }
        self.persist_first_editor(window, cx);
        if !self.flush_drafts(window, cx) {
            return;
        }
        let return_focus = self.new_thread_return_focus.take();
        self.leave_new_thread();
        return_focus
            .as_ref()
            .unwrap_or(&self.new_thread_focus)
            .focus(window, cx);
        cx.notify();
    }

    pub(super) fn leave_new_thread(&mut self) {
        self.new_thread.apply(Edit::Close);
        self.new_thread_return_focus = None;
        self.menu = None;
    }

    pub(super) fn parent_limit(&self, parent: Option<&ThreadId>) -> PermissionMode {
        let Some(parent) = parent else {
            return PermissionMode::FullAccess;
        };
        let copy = self
            .tab_index(parent)
            .map(|index| &self.tabs[index])
            .filter(|tab| {
                tab.replay == crate::thread_tab::Replay::Ready && tab.copy.borrow().has_saved_mode()
            })
            .map(|tab| tab.copy.borrow());
        crate::permission_mode::child_limit(
            copy.as_deref(),
            self.summary(parent).map(|summary| summary.permission_mode),
        )
    }

    pub(crate) fn change_draft(&mut self, event: Edit, cx: &mut Context<Self>) {
        if self.new_thread.draft.as_ref().is_some_and(Draft::busy) {
            return;
        }
        let settings_changed = matches!(event, Edit::Driver(_) | Edit::Model(_, _) | Edit::Mode(_));
        self.new_thread.apply(event);
        if settings_changed && !self.first_message().is_empty() {
            let text = self.first_message().to_owned();
            self.save_first_message(&text, cx);
        }
        cx.notify();
    }

    pub(super) fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.first_draft_locked()
            || !self
                .new_thread
                .draft
                .as_ref()
                .is_some_and(|draft| !draft.busy())
        {
            return;
        }
        self.persist_first_editor(window, cx);
        if !self.flush_drafts(window, cx) {
            return;
        }
        self.change_draft(Edit::ChooseFolder, cx);
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose working folder".into()),
        });
        cx.spawn_in(window, async move |view, cx| {
            let event = match selected.await {
                Ok(Ok(paths)) => Edit::Folder(paths.and_then(|paths| paths.into_iter().next())),
                _ => Edit::FolderFailed(
                    "Couldn’t open the folder chooser. Try choosing a folder again.".into(),
                ),
            };
            let _ = cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    if matches!(
                        view.new_thread.draft.as_ref().map(|draft| &draft.state),
                        Some(StartState::ChoosingFolder)
                    ) {
                        match event {
                            Edit::Folder(folder) => view.change_first_folder(folder, window, cx),
                            event => view.new_thread.apply(event),
                        }
                        view.dock.folder_trigger.focus(window, cx);
                        cx.notify();
                    }
                })
            });
        })
        .detach();
    }

    /// "Check again" on a turn that failed on the harness's sign-in or on
    /// discovery: the same check the Refresh button in Settings runs.
    pub(crate) fn check_harnesses_again(&mut self, cx: &mut Context<Self>) {
        self.refresh_discovery(cx);
    }

    pub(super) fn refresh_discovery(&mut self, cx: &mut Context<Self>) {
        if self.discovery.refresh() {
            if !self.send_command(Command::DiscoverHarnesses) {
                self.discovery = crate::discovery::Discovery::Disabled;
            }
            cx.notify();
        }
    }

    pub(super) fn submit_new_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.conversation.disconnected || self.first_draft_locked() {
            return;
        }
        let Some(draft) = self.new_thread.draft.as_ref().filter(|draft| !draft.busy()) else {
            return;
        };
        if draft.needs_folder() && self.new_thread.folder.is_none() {
            self.choose_folder(window, cx);
            return;
        }
        let value = self.draft_input.entity.read(cx).value();
        if value.trim().is_empty() {
            self.change_draft(
                Edit::Rejected("Write a message to start the thread.".into()),
                cx,
            );
            self.focus_draft(window, cx);
            return;
        }
        if crate::composer::submission::too_long(value.len()) {
            self.change_draft(
                Edit::Rejected("The message exceeds 256 KiB. Shorten it and try again.".into()),
                cx,
            );
            return;
        }
        self.persist_first_editor(window, cx);
        self.send_start(Some(value.to_string()), cx);
    }

    fn send_start(&mut self, prompt: Option<String>, cx: &mut Context<Self>) {
        if self.conversation.disconnected {
            return;
        }
        let parent = self
            .new_thread
            .draft
            .as_ref()
            .and_then(|draft| draft.parent.as_ref());
        let limit = self.parent_limit(parent);
        let request = self.request_id();

        let Some(command) = self
            .new_thread
            .start(request, limit, &self.discovery, prompt.clone())
        else {
            self.change_draft(
                Edit::Rejected("Choose an available harness or use the demo.".into()),
                cx,
            );
            return;
        };
        let start_id = if prompt.is_some() {
            let Some(place) = self.first_place() else {
                return;
            };
            let id = avcode_engine::Engine::new_thread_id();
            if self
                .conversation
                .drafts
                .record_start(&place, id.clone())
                .is_err()
            {
                self.change_draft(
                    Edit::Rejected(
                        "Couldn’t save the first message before sending. Retry saving your drafts."
                            .into(),
                    ),
                    cx,
                );
                return;
            }
            Some(id)
        } else {
            None
        };
        self.new_thread.apply(Edit::Submitted(request, prompt));
        if self.engine.send_with_start_id(command, start_id).is_err() {
            if let Some(place) = self.first_place() {
                self.conversation.drafts.reject_start(&place);
                self.watch_draft_save(cx);
            }
            self.engine_stopped();
        }
        cx.notify();
    }

    pub(super) fn stop_opening(&mut self, cx: &mut Context<Self>) -> bool {
        let request = self.request_id();
        let Some(command) = self.new_thread.stop(request) else {
            return false;
        };
        self.send_command(command);
        cx.notify();
        true
    }

    pub(super) fn select_mode(
        &mut self,
        mode: PermissionMode,
        thread: Option<&ThreadId>,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = thread else {
            let parent = self
                .new_thread
                .draft
                .as_ref()
                .and_then(|draft| draft.parent.as_ref());
            if mode <= self.parent_limit(parent) {
                self.change_draft(Edit::Mode(mode), cx);
            }
            return;
        };
        let Some(index) = self.tab_index(thread) else {
            return;
        };
        let tab = &self.tabs[index];
        if tab.ready()
            && self.can_use(&tab.info.driver)
            && mode <= self.parent_limit(tab.info.parent.as_ref())
        {
            self.send_command(Command::SetPermissionMode {
                thread: thread.clone(),
                mode,
                request: None,
            });
            cx.notify();
        }
    }

    pub(super) fn menu_changed(&mut self, menu: Menu, open: bool) {
        if open {
            self.menu = Some(menu);
        } else if self.menu == Some(menu) {
            self.menu = None;
        }
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn start_under(
        &mut self,
        script: &str,
        parent: Option<ThreadId>,
        cx: &mut Context<Self>,
    ) {
        self.start_prepared(script, parent, None, cx);
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn start_prepared(
        &mut self,
        script: &str,
        parent: Option<ThreadId>,
        folder: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.new_thread.pending().is_none() {
            let limit = self.parent_limit(parent.as_ref());
            self.new_thread.apply(Edit::Open(parent, limit));
            self.new_thread
                .apply(Edit::Driver(avcode_events::DriverSpec::Scripted {
                    script: script.into(),
                }));
            if folder.is_some() {
                self.new_thread.apply(Edit::Folder(folder));
            }
            self.send_start(None, cx);
        }
    }
}
