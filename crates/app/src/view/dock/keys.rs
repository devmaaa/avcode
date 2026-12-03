//! The keyboard while a shelf holds focus: ↑↓ move the highlight and keep
//! it in view, ↵ chooses, ←→ switch the harness shelf's tabs, ⌘1–⌘9 choose
//! a row, ⌘D pins the highlighted model, ⌥↑↓ step the reasoning level, Esc
//! clears the filter before it closes the shelf, Tab leaves, and typing goes
//! into the filter.

use gpui_kit::*;

use super::super::WorkspaceView;
use crate::composer::dock::shelf::{self, Pick, Shelf};

impl WorkspaceView {
    /// Keys while a shelf holds focus. Returns whether the key was used.
    pub(in crate::view) fn shelf_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = self.shown_shelf() else {
            return false;
        };
        let in_filter = self.filter_focused(window, cx);
        if !in_filter && !self.dock.focus.is_focused(window) || key.modifiers.control {
            return false;
        }
        if open == Shelf::Harness && self.harness_shortcut(key, window, cx) {
            return true;
        }
        if key.modifiers.platform || key.modifiers.alt {
            return false;
        }
        match key.key.as_str() {
            "up" | "down" => self.move_highlight(open, key.key == "down", cx),
            "left" | "right" if open == Shelf::Harness && !in_filter => {
                let tab = self.shelf_tab().beside(key.key == "right");
                self.show_shelf_tab(tab, window, cx);
            }
            "enter" => self.pick_highlighted(window, cx),
            "space" if !in_filter => self.pick_highlighted(window, cx),
            "escape" if !self.dock.filter_text.is_empty() => self.set_filter("", window, cx),
            "escape" => self.close_shelf(window, cx),
            "tab" => {
                let back = key.modifiers.shift;
                self.close_shelf(window, cx);
                if back {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
            }
            _ if !in_filter && open == Shelf::Harness => {
                return self.type_into_filter(key, window, cx);
            }
            _ => return false,
        }
        true
    }

    /// Whether the harness shelf's filter has the keyboard: its text keys
    /// are its own, never redirected to the composer.
    pub(in crate::view) fn filter_focused(&self, window: &Window, cx: &App) -> bool {
        self.dock
            .filter
            .as_ref()
            .is_some_and(|filter| filter.input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// ⌘1–⌘9, ⌘D and ⌥↑↓ on the harness shelf.
    fn harness_shortcut(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mods = key.modifiers;
        if mods.alt && !mods.platform && matches!(key.key.as_str(), "up" | "down") {
            self.step_level(key.key == "down", cx);
            return true;
        }
        if !mods.platform || mods.shift || mods.alt {
            return false;
        }
        if key.key == "d" {
            let rows = self.harness_rows();
            if let Some(Pick::Model(tab, id)) = self
                .dock
                .row
                .and_then(|row| rows.get(row))
                .map(|row| row.pick.clone())
            {
                self.toggle_pin(tab, &id, window, cx);
            }
            return true;
        }
        let Some(digit) = key
            .key
            .parse::<usize>()
            .ok()
            .filter(|digit| (1..=9).contains(digit))
        else {
            return false;
        };
        // The caps number the rows that can be chosen, in order.
        let chosen = self
            .harness_rows()
            .iter()
            .enumerate()
            .filter(|(_, row)| row.enabled)
            .nth(digit - 1)
            .map(|(index, _)| index);
        if let Some(index) = chosen {
            self.pick_shelf_row(index, window, cx);
        }
        true
    }

    fn move_highlight(&mut self, open: Shelf, down: bool, cx: &mut Context<Self>) {
        if open == Shelf::Agents {
            self.step_agent(down, cx);
            return;
        }
        let rows = self.shelf_rows(open);
        let count = rows.len();
        self.dock.row = shelf::step(self.dock.row, count, down);
        // The rows are the list's children in order, after any group
        // heading above them; the folder shelf's footer action comes last,
        // outside the list.
        if let Some(row) = self.dock.row.filter(|row| *row < count) {
            let headings = rows[..=row]
                .iter()
                .filter(|row| row.section.is_some())
                .count();
            self.dock.scroll.scroll_to_item(row + headings);
        }
        cx.notify();
    }

    fn pick_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown_shelf() == Some(Shelf::Agents) {
            if let Some(id) = self.dock.agent_row.clone() {
                self.pick_agent(&id, window, cx);
            }
            return;
        }
        if let Some(row) = self.dock.row {
            self.pick_shelf_row(row, window, cx);
        }
    }

    /// A printable key on the harness shelf starts the filter, as typing
    /// in the conversation starts the composer.
    fn type_into_filter(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(text) = key
            .key_char
            .clone()
            .filter(|text| text.chars().any(|character| !character.is_control()))
        else {
            return false;
        };
        let Some(filter) = &self.dock.filter else {
            return false;
        };
        filter.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.replace(text, window, cx);
        });
        cx.notify();
        true
    }
}
