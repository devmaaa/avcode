//! Binds the New Thread editor to the draft saved for its folder and parent.

use std::path::{Path, PathBuf};

use avcode_events::PermissionMode;
use gpui_kit::*;

use super::WorkspaceView;
use crate::composer::drafts::first::{Place, Settings};
use crate::new_thread::Edit;

impl WorkspaceView {
    pub(in crate::view) fn first_place(&self) -> Option<Place> {
        let draft = self.new_thread.draft.as_ref()?;
        Some(Place::new(
            self.new_thread.folder.as_deref().and_then(Path::to_str),
            draft.parent.as_ref(),
        ))
    }

    pub(in crate::view) fn first_message(&self) -> &str {
        self.first_place()
            .and_then(|place| self.conversation.drafts.first(&place))
            .map_or("", |first| first.text)
    }

    fn first_settings(&self) -> Option<Settings> {
        let draft = self.new_thread.draft.as_ref()?;
        Some(Settings {
            driver: draft.driver.clone(),
            choice: draft.choice.clone(),
            mode: draft.mode,
        })
    }

    pub(super) fn save_first_message(&mut self, text: &str) {
        if let (Some(place), Some(settings)) = (self.first_place(), self.first_settings()) {
            self.conversation.drafts.set_first(&place, text, &settings);
        }
    }

    pub(super) fn load_first_message(
        &mut self,
        place: &Place,
        limit: PermissionMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut text = SharedString::default();
        if let Some(first) = self.conversation.drafts.first(place) {
            text = first.text.to_owned().into();
            if let Some(draft) = &mut self.new_thread.draft {
                draft.driver = first.settings.driver;
                draft.choice = first.settings.choice;
                draft.mode = first.settings.mode.min(limit);
            }
        }
        self.draft_input
            .entity
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }

    pub(in crate::view) fn recover_first_message(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(place), Some(settings)) = (self.first_place(), self.first_settings()) else {
            return;
        };
        if self.conversation.drafts.recover_first(&place, &settings) {
            let input = self.draft_input.entity.clone();
            let text = self.first_message().to_owned();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
            self.focus_draft(window, cx);
            cx.notify();
        }
    }

    pub(in crate::view) fn change_first_folder(
        &mut self,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.persist_first_editor(window, cx);
        let Some(draft) = self.new_thread.draft.as_ref() else {
            return;
        };
        if self.new_thread.pending().is_some() {
            return;
        }
        let Some(folder) = folder else {
            self.new_thread.apply(Edit::Folder(None));
            cx.notify();
            return;
        };
        let Some(path) = folder.to_str().filter(|_| folder.is_absolute()) else {
            self.new_thread.apply(Edit::Folder(Some(folder)));
            cx.notify();
            return;
        };
        let target = Place::new(Some(path), draft.parent.as_ref());
        let limit = self.parent_limit(draft.parent.as_ref());
        let Some(current) = self.first_place() else {
            return;
        };
        let was_empty = self.first_message().is_empty();
        if !self.conversation.drafts.move_first(&current, &target) {
            self.new_thread.apply(Edit::FolderFailed(
                "There is already a first message saved for that folder. Choose another folder or reopen New Thread there.".into(),
            ));
        } else {
            self.new_thread.apply(Edit::Folder(Some(folder)));
            if was_empty && self.conversation.drafts.first(&target).is_some() {
                self.load_first_message(&target, limit, window, cx);
            }
        }
        cx.notify();
    }
}
