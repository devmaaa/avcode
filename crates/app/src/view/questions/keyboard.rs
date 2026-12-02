//! Keep answer shortcuts in the card's focus scope and ignore key repeat.

use gpui_kit::*;

use super::{DecisionId, Form, WorkspaceView};
use crate::composer::question_card;

impl WorkspaceView {
    pub(in crate::view) fn question_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((shown, _, false)) = self.permissions.thread.value() else {
            return;
        };
        let DecisionId::Question(id) = &shown.id else {
            return;
        };
        let thread = shown.thread.clone();
        let id = id.clone();
        let key = &event.keystroke;
        if self.menu.is_some()
            || self.visible_thread_index().is_none()
            || self.shell_captures_text()
        {
            return;
        }
        let Some(form) = self.questions.get(&thread, &id) else {
            return;
        };
        let scope = &self.conversation.permission_focus;
        let in_card = scope.contains_focused(window, cx);
        let editor = form.focused_editor(window, cx);
        if send_shortcut(key) && in_card {
            cx.stop_propagation();
            let marked = editor.is_some_and(|editor| {
                editor.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                })
            });
            if !event.is_held && !marked && !self.composing(window, cx) {
                self.submit_question((&thread, &id), false, cx);
            }
            return;
        }
        if !in_card || editor.is_some() || key.modifiers.modified() {
            return;
        }
        if event.is_held
            && key.key == "space"
            && form.actions.iter().any(|focus| focus.is_focused(window))
        {
            cx.stop_propagation();
            return;
        }
        let Some(request) = self.active_tab_question(&thread, &id) else {
            return;
        };
        let room = self.visible_thread_index().map_or(px(162.), |index| {
            self.tabs[index].conversation.deck_frame.borrow().room
        });
        let (steps, _) = question_card::field_layout(&request, room);
        let fallback = scope.is_focused(window) || key.key.parse::<usize>().is_ok();
        let Some((field, options, current)) = choice_field(form, steps, fallback, window) else {
            return;
        };
        if key.key == "enter" {
            cx.stop_propagation();
            return;
        }
        let Some((next, pick)) = choice_key(&key.key, current, options.len()) else {
            return;
        };
        cx.stop_propagation();
        if !pick || !event.is_held {
            if let Some(focus) = options.get(next) {
                focus.focus(window, cx);
            }
            if pick {
                self.choose_question_option((&thread, &id), field, next, window, cx);
            }
        }
    }
}

fn choice_field<'a>(
    form: &'a Form,
    steps: bool,
    fallback: bool,
    window: &Window,
) -> Option<(usize, &'a [FocusHandle], Option<usize>)> {
    let first = if steps { form.page } else { 0 };
    form.fields
        .iter()
        .enumerate()
        .filter(|(field, _)| !steps || *field == first)
        .find_map(|(field, input)| {
            let current = input
                .options
                .iter()
                .position(|focus| focus.is_focused(window))?;
            Some((field, input.options.as_slice(), Some(current)))
        })
        .or_else(|| fallback.then_some((first, form.fields.get(first)?.options.as_slice(), None)))
}

fn send_shortcut(key: &Keystroke) -> bool {
    key.key == "enter"
        && key.modifiers.platform
        && !key.modifiers.alt
        && !key.modifiers.control
        && !key.modifiers.shift
}

fn choice_key(key: &str, current: Option<usize>, count: usize) -> Option<(usize, bool)> {
    if count == 0 {
        return None;
    }
    Some(match key {
        "left" | "up" => (
            current.map_or(count - 1, |current| (current + count - 1) % count),
            false,
        ),
        "right" | "down" => (current.map_or(0, |current| (current + 1) % count), false),
        "space" => (current?, true),
        number => (
            number
                .parse::<usize>()
                .ok()?
                .checked_sub(1)
                .filter(|&index| index < count)?,
            true,
        ),
    })
}
