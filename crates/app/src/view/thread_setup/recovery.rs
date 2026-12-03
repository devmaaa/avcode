//! Offers earlier drafts in the existing New Thread recovery slot.

use avcode_events::ThreadId;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
use crate::composer::drafts::recovery::Source;
use crate::new_thread::Draft;
use crate::surface::texture_button::{Tone, adopt};
use crate::theme::scale::{radius, space, typography};

impl WorkspaceView {
    pub(in crate::view) fn draft_recovery(
        &self,
        draft: &Draft,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let drafts = &self.conversation.drafts;
        if draft.busy() {
            return None;
        }
        let recovery = self
            .conversation
            .recovery_key
            .as_deref()
            .and_then(|key| drafts.recovery(key))
            .or_else(|| drafts.next_recovery(None))?;
        let next = drafts
            .next_recovery(Some(recovery.key))
            .or_else(|| drafts.next_recovery(None))
            .filter(|next| next.key != recovery.key);
        let detail = self.recovery_origin(recovery.source);
        let restore = (!self.first_draft_locked() && self.first_message().is_empty()).then(|| {
            let key = recovery.key.to_owned();
            let button = Button::new("recover-first-message")
                .small()
                .label("Restore here")
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.recover_first_message(&key, window, cx);
                }));
            adopt(
                "recover-first-message",
                button,
                Tone::Raised,
                radius::SM,
                cx,
            )
        });
        let key = recovery.key.to_owned();
        let copy = Button::new("copy-earlier-draft")
            .small()
            .label("Copy draft")
            .on_click(cx.listener(move |view, _, _, cx| {
                if let Some(draft) = view.conversation.drafts.recovery(&key) {
                    crate::clipboard::write(cx, ClipboardItem::new_string(draft.text.to_owned()));
                }
            }));
        let next = next.map(|next| {
            let key = next.key.to_owned();
            let button = Button::new("next-earlier-draft")
                .small()
                .label("Next draft")
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.conversation.recovery_key = Some(key.clone());
                    cx.notify();
                }));
            adopt("next-earlier-draft", button, Tone::Ghost, radius::SM, cx)
        });
        Some(
            v_flex()
                .id("earlier-draft")
                .test_support()
                .aria_label(detail.clone())
                .text_size(typography::SMALL.size)
                .text_color(cx.theme().muted_foreground)
                .gap(space::XS)
                .pb(space::SM)
                .child(div().whitespace_normal().child(detail))
                .child(
                    h_flex()
                        .gap(space::XS)
                        .children(restore)
                        .child(adopt(
                            "copy-earlier-draft",
                            copy,
                            Tone::Ghost,
                            radius::SM,
                            cx,
                        ))
                        .children(next),
                ),
        )
    }

    fn recovery_origin(&self, source: Source<'_>) -> String {
        match source {
            Source::OlderDraftFile => "Earlier draft from the old drafts file.".into(),
            Source::Thread(id) => format!("Earlier draft from {}.", self.draft_thread_name(id)),
            Source::NewThread { folder, parent } => {
                let place = if folder.is_empty() {
                    "without a working folder".to_owned()
                } else {
                    format!("for {folder}")
                };
                if parent.is_empty() {
                    format!("Earlier New Thread draft {place}.")
                } else {
                    format!(
                        "Earlier New Thread draft {place}, under {}.",
                        self.draft_thread_name(parent)
                    )
                }
            }
        }
    }

    fn draft_thread_name(&self, id: &str) -> String {
        self.summary(&ThreadId::new(id)).map_or_else(
            || format!("thread {id}"),
            |thread| format!("thread ‘{}’", crate::thread_index::title(thread)),
        )
    }
}
