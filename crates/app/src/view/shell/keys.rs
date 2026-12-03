//! Window shortcuts and the keyboard paths through shell surfaces.

use gpui_kit::*;

use super::actions::{Action, ThreadActions};
use super::{Direction, RowKey, WorkspaceView};
use crate::preferences;

impl WorkspaceView {
    pub(in crate::view) fn route_shell_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modal = matches!(
            self.shell.actions,
            Some(ThreadActions::Delete { .. } | ThreadActions::Stop { .. })
        );
        if self.action_key(key, window, cx) {
            return true;
        }
        if modal {
            return key.key != "enter" && key.key != "space";
        }
        if key.modifiers.platform && key.key == "k" {
            self.open_switcher(window, cx);
            return true;
        }
        if key.modifiers.platform && !key.modifiers.shift && key.key == "o" {
            self.open_dir_picker(window, cx);
            return true;
        }
        if key.modifiers.platform && !key.modifiers.shift && key.key == "," {
            self.toggle_settings_modal(cx);
            return true;
        }
        if self.shell.dir_picker.is_some() {
            return self.dir_picker_key(key, window, cx);
        }
        if self.shell.settings_modal.is_some() {
            if key.key == "escape" {
                self.close_settings_modal(cx);
                return true;
            }
            return false;
        }
        if self.shell.switcher.is_some() {
            return self.switcher_key(key, window, cx);
        }
        if matches!(self.shell.actions, Some(ThreadActions::Rename { .. })) {
            return false;
        }
        if self.shortcut(key, window, cx) {
            return true;
        }
        if !self.shell.focus.is_focused(window) || self.new_thread.draft.is_some() {
            return false;
        }
        if matches!(key.key.as_str(), "left" | "right") && !key.modifiers.modified() {
            return self.sidebar_child_key(key.key == "right", cx);
        }
        let step = match key.key.as_str() {
            "up" => -1,
            "down" => 1,
            "pageup" => -6,
            "pagedown" => 6,
            "home" => i32::MIN,
            "end" => i32::MAX,
            "enter" | "space" => {
                self.activate_sidebar(window, cx);
                return true;
            }
            _ => return false,
        };
        self.move_sidebar(step, cx);
        true
    }

    fn sidebar_child_key(&mut self, expand: bool, cx: &mut Context<Self>) -> bool {
        let Some(RowKey::Thread(id)) = self.shell.cursor.clone() else {
            return false;
        };
        let Some(index) = self.shell.rows.positions.get(&id).copied() else {
            return false;
        };
        let Some(crate::thread_index::Row::Thread(row)) = self.shell.rows.visible.get(index) else {
            return false;
        };
        let Some(open) = self.shell.rows.threads[*row].children_expanded else {
            return false;
        };
        if open != expand {
            self.toggle_children(&id, cx);
        }
        true
    }

    fn shortcut(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mods = key.modifiers;
        match (mods.platform, mods.shift, key.key.as_str()) {
            (true, false, "n") => self.shortcut_new_thread(window, cx),
            (true, false, "w") if self.active.is_some() && self.new_thread.draft.is_none() => {
                self.close_selected_thread(window, cx);
            }
            (true, false, "b") => {
                self.change_preference(preferences::Change::ToggleSidebar, window, cx);
            }
            (true, false, "[") => self.navigate(Direction::Back, window, cx),
            (true, false, "]") => self.navigate(Direction::Forward, window, cx),
            (true, true, "c")
                if self.new_thread.draft.is_none() && self.shell.page != super::Page::Attention =>
            {
                self.copy_thread(cx);
            }
            (true, true, "j") => self.open_next_attention(window, cx),
            (_, _, "f6") => self.focus_sidebar(window, cx),
            _ => return self.action_shortcut(key, window, cx),
        }
        true
    }

    fn shortcut_new_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shell.focus.is_focused(window)
            && let Some(RowKey::Folder(folder)) = self.shell.cursor.clone()
        {
            self.open_in_folder(folder, window, cx);
        } else {
            self.open_new_thread(None, window, cx);
        }
    }

    fn action_shortcut(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.new_thread.draft.is_some() {
            return false;
        }
        let mods = key.modifiers;
        let action = match (mods.platform, mods.shift, key.key.as_str()) {
            (false, false, "f2") => Action::Rename,
            (true, true, "p") => Action::Pin,
            (true, true, "e") => Action::Archive,
            (true, true, "u") => Action::Unread,
            (true, false, "backspace") => Action::Delete,
            _ => return false,
        };
        let thread = if self.shell.focus.is_focused(window) {
            match &self.shell.cursor {
                Some(RowKey::Thread(id)) => Some(id.clone()),
                _ => None,
            }
        } else if matches!(action, Action::Delete) && self.input_is_focused(window, cx) {
            return false;
        } else {
            self.active.clone()
        };
        if let Some(id) = thread {
            self.run_thread_action(action, &id, window, cx);
            return true;
        }
        false
    }
}
