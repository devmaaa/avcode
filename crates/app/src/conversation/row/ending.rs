//! A turn's ending: what happened, avcode's advice, and the actions that
//! follow from it (check the harness again, retry, restore the prompt).

use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::Row;
use crate::conversation::{note, turn};
use crate::surface::texture_button::{self, Tone};
use crate::theme::scale::{column, radius, space};
use crate::thread::retry::Retry;
use crate::thread_status;

/// The end of a turn that said nothing after the person's message.
const NO_REPLY: &str = "The harness ended the turn without a reply";

impl Row<'_> {
    pub(super) fn ending(
        &self,
        reason: avcode_events::StopReason,
        (failure, detail): (Option<avcode_events::TurnFailure>, Option<&str>),
        origin: Option<avcode_events::StopOrigin>,
        cx: &App,
    ) -> Div {
        if let Some(label) = origin.and_then(turn::stop_origin_label) {
            return note::line(thread_status::end_kind(reason, false), label, cx);
        }
        // Kept only when nothing followed the person's message.
        if reason == avcode_events::StopReason::Completed && detail.is_none() {
            return note::line(thread_status::end_kind(reason, false), NO_REPLY, cx);
        }
        let end = turn::ending(reason, detail);
        if end.next.is_none() {
            return thread_status::end(reason, detail, cx);
        }
        let retry = match self.thread.retry(self.index) {
            Retry::Offer(_) => end.retry,
            _ => false,
        };
        let held_back = match self.thread.retry(self.index) {
            Retry::Acted if end.retry => Some(turn::ACTED),
            Retry::Unknown if end.retry => Some(end.advice.unwrap_or(turn::UNKNOWN_WORK)),
            _ => None,
        };
        let view = self.view.clone();
        let tab = self.tab.clone();
        let index = self.index;
        let kind = thread_status::end_kind(reason, end.error);
        let advice = held_back.or(end.advice);
        let detail = match (end.detail, advice) {
            (Some(detail), Some(advice)) => Some(format!("{detail} {advice}")),
            (detail, advice) => detail.or(advice).map(str::to_owned),
        };
        let detail = match (detail, self.limit_reset(reason)) {
            (Some(detail), Some(reset)) => Some(format!("{detail} {reset}")),
            (detail, reset) => detail.or(reset),
        };
        v_flex()
            .w_full()
            .items_start()
            .gap(space::XS)
            .child(note::titled(
                kind,
                end.title,
                detail.map(SharedString::from),
                cx,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::XS)
                    .ml(column::NOTE_INDENT)
                    .children(turn::checks_again(reason, failure).then(|| self.check_again(cx)))
                    .children(retry.then(|| self.retry(cx)))
                    // A turn avcode opened has no prompt of the person's
                    // to restore.
                    .children(
                        end.next
                            .filter(|_| self.thread.turn_prompt(index).is_some())
                            .map(|next| {
                                let button = Button::new(("edit-prompt", index))
                                    .small()
                                    .label(next)
                                    .on_click(move |_, window, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            this.edit_turn_prompt(&tab, index, window, cx);
                                        });
                                    });
                                texture_button::adopt(
                                    ("edit-prompt", index),
                                    button,
                                    Tone::Raised,
                                    radius::SM,
                                    cx,
                                )
                            }),
                    ),
            )
    }

    /// When the limit the latest turn ran into resets, from the usage
    /// windows the harness reported.
    fn limit_reset(&self, reason: avcode_events::StopReason) -> Option<String> {
        if reason != avcode_events::StopReason::UsageLimit
            || !self.thread.in_latest_turn(self.index)
        {
            return None;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        crate::usage_limit::reset(self.thread.usage_limits()?, now)
    }

    fn check_again(&self, cx: &App) -> impl IntoElement + use<> {
        let view = self.view.clone();
        let button = Button::new(("check-harness", self.index))
            .small()
            .label("Check again")
            .tooltip("Check the harness's installation and sign-in again")
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| this.check_harnesses_again(cx));
            });
        texture_button::adopt(
            ("check-harness", self.index),
            button,
            Tone::Ghost,
            radius::SM,
            cx,
        )
    }

    fn retry(&self, cx: &App) -> impl IntoElement + use<> {
        let view = self.view.clone();
        let tab = self.tab.clone();
        let index = self.index;
        let button = Button::new(("retry-turn", index))
            .small()
            .label("Retry")
            .tooltip("Send this turn's prompt again")
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| this.retry_turn(&tab, index, window, cx));
            });
        texture_button::adopt(("retry-turn", index), button, Tone::Raised, radius::SM, cx)
    }
}
