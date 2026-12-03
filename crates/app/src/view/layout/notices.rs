//! The two shell-wide messages: list failure and the dismissible notice.

use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex};
use gpui_kit::*;

use super::super::WorkspaceView;
use crate::surface::texture_button::{self, Dress, Scale, Tone};
use crate::surface::{IconButton, TextureCard, banner};
use crate::theme;
use crate::theme::scale::{border, control, icon, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind, SurfaceRole};

impl WorkspaceView {
    pub(super) fn draft_store_notice(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let drafts = &self.conversation.drafts;
        let (notice_id, text, state, button) = if drafts.failed() {
            let text = if drafts.unreadable() {
                "Saved drafts are unavailable. You can keep editing and retry saving."
            } else {
                "Couldn’t save your drafts. Unsaved edits are held in avcode."
            };
            let retry = Button::new("retry-drafts")
                .small()
                .label("Retry")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.retry_draft_store(window, cx);
                }));
            (
                "draft-store-failure",
                SharedString::from(text),
                StateKind::Failure,
                texture_button::adopt("retry-drafts", retry, Tone::Raised, radius::SM, cx),
            )
        } else if let Some((_, why)) = drafts.waiting_recovery().into_iter().next() {
            let retry = Button::new("retry-waiting-recovery")
                .small()
                .label("Retry")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.retry_draft_store(window, cx);
                }));
            (
                "waiting-recovery-notice",
                SharedString::from(format!(
                    "Drafts kept at an earlier shutdown are waiting to be offered: {why}. Free some space, then Retry."
                )),
                StateKind::Attention,
                texture_button::adopt(
                    "retry-waiting-recovery",
                    retry,
                    Tone::Raised,
                    radius::SM,
                    cx,
                ),
            )
        } else if let Some(kept) = drafts.damaged_recovery().into_iter().next() {
            let shown = kept.clone();
            let open = Button::new("show-damaged-recovery")
                .small()
                .label("Show file")
                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&shown)));
            (
                "damaged-recovery-notice",
                damaged_words(&kept).into(),
                StateKind::Attention,
                texture_button::adopt("show-damaged-recovery", open, Tone::Raised, radius::SM, cx),
            )
        } else if self.new_thread.draft.is_none() && drafts.next_recovery(None).is_some() {
            let open = Button::new("review-earlier-drafts")
                .small()
                .label("Open New Thread")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_new_thread(None, window, cx);
                }));
            (
                "draft-recovery-notice",
                SharedString::from("Earlier drafts are available in New Thread."),
                StateKind::Attention,
                texture_button::adopt("review-earlier-drafts", open, Tone::Raised, radius::SM, cx),
            )
        } else {
            return None;
        };
        let tone = Palette::of(cx).state.tone(state);
        Some(
            banner(
                message(text, tone.mark.into(), tone.foreground.into()),
                [button.into_any_element()],
            )
            .id(notice_id)
            .test_support()
            .role(Role::Alert)
            .flex_none()
            .px(space::MD)
            .py(space::XXS)
            .bg(tone.background)
            .border_b(border::hairline(window.scale_factor()))
            .border_color(tone.border),
        )
    }

    pub(super) fn shell_notice(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let notice = self.shell.notice.as_ref()?;
        let palette = Palette::of(cx);
        let failure = palette.state.tone(StateKind::Failure);
        let dismiss = IconButton::new("dismiss-notice", "icons/close.svg", "Dismiss")
            .on_click(cx.listener(|this, _, _, cx| this.dismiss_shell_notice(cx)));
        Some(
            div()
                .absolute()
                .bottom(space::LG)
                .right(space::LG)
                .left(self.visible_sidebar_width(window) + space::LG)
                .flex()
                .justify_end()
                .child(
                    div()
                        .id("shell-notice")
                        .role(Role::Alert)
                        .max_w(theme::SWITCHER_WIDTH)
                        .min_w_0()
                        .child(
                            TextureCard::new(SurfaceRole::Overlay)
                                .rounded(radius::LG)
                                .state_border(StateKind::Failure)
                                .child(
                                    banner(
                                        message(
                                            notice.clone(),
                                            failure.mark.into(),
                                            palette.text.primary.into(),
                                        ),
                                        [dismiss.into_any_element()],
                                    )
                                    .pl(space::MD)
                                    .pr(space::XS)
                                    .py(space::XS),
                                ),
                        ),
                ),
        )
    }

    pub(super) fn list_failure(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        if !self.list_failed {
            return None;
        }
        let failure = Palette::of(cx).state.tone(StateKind::Failure);
        let retrying = self.pending_list.is_some();
        let retry = Button::new("retry-list")
            .small()
            .label(if retrying { "Retrying…" } else { "Retry" })
            .disabled(retrying)
            .on_click(cx.listener(|this, _, _, cx| {
                this.refresh_threads();
                cx.notify();
            }));
        let dress = Dress::new(Tone::Raised, Scale::Small).unavailable(retrying);
        let retry = texture_button::adopt_dressed("retry-list", retry, dress, radius::SM, cx);
        Some(
            banner(
                message(
                    "Couldn’t load the thread list.".into(),
                    failure.mark.into(),
                    failure.foreground.into(),
                ),
                [retry.into_any_element()],
            )
            .id("thread-list-failure")
            .test_support()
            .role(Role::Alert)
            .flex_none()
            .min_h(control::LIST_ROW + space::SM)
            .px(space::MD)
            .py(space::XXS)
            .bg(failure.background)
            .border_b(border::hairline(window.scale_factor()))
            .border_color(failure.border),
        )
    }
}

fn message(text: SharedString, mark: Hsla, color: Hsla) -> Div {
    h_flex()
        .items_center()
        .gap(space::SM)
        .child(
            svg()
                .path("icons/circle-x.svg")
                .size(icon::XS)
                .flex_none()
                .text_color(mark),
        )
        .child(
            div()
                .min_w_0()
                .text_size(typography::LABEL.size)
                .line_height(typography::LABEL.line_height)
                .text_color(color)
                .child(text),
        )
}

/// Where a recovery file that could not be read back is kept.
fn damaged_words(kept: &std::path::Path) -> String {
    format!(
        "Some unsaved drafts couldn’t be read back. The file is kept untouched at {}.",
        kept.display()
    )
}
