//! Cancelling a delegation from its row: a quiet danger button in a place
//! every row of the well keeps, and, while it is asked, the confirmation
//! line under the row (`Cancel this delegation? Keep · Confirm`).

use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex};
use gpui_kit::*;

use super::model::WellRow;
use super::{Cancel, Owner};
use crate::surface::press::Press;
use crate::surface::texture_button::{Dress, Scale, Tone, adopt, adopt_dressed};
use crate::theme::scale::{control, radius, space};
use crate::theme::tokens::Palette;

/// The cancel button's place at the end of a row.
pub(super) const SLOT: Pixels = control::MIN_HIT_AREA;

pub(super) fn cancel_button(
    cancel: &Cancel,
    row: &WellRow,
    owner: &Owner,
    cx: &App,
) -> Press<Button> {
    let item = row.item;
    let unavailable = cancel.pending || cancel.unavailable;
    let label = if cancel.pending {
        "Cancelling…"
    } else {
        "Cancel delegation"
    };
    let owner = owner.clone();
    let id = cancel.id.clone();
    let button = Button::new(("cancel-delegation", item))
        .xsmall()
        .size(SLOT)
        .icon(Icon::default().path("icons/close.svg"))
        .disabled(unavailable)
        .tooltip(label)
        .accessibility_label(format!("{label} for {}", row.title.text))
        .on_click(move |_, window, cx| {
            let _ = owner.view.update(cx, |view, cx| {
                view.ask_cancel_delegation(&owner.tab, &id, item, window, cx);
            });
        });
    let dress = Dress::new(Tone::Danger, Scale::Small).unavailable(unavailable);
    adopt_dressed(("cancel-delegation", item), button, dress, radius::SM, cx)
}

/// The confirmation under the row, while the person is asked.
pub(super) fn confirmation(cancel: &Cancel, owner: &Owner, cx: &App) -> Option<Div> {
    let (keep, confirm) = cancel.confirm.as_ref()?;
    let keep_view = owner.view.clone();
    let confirm_owner = owner.clone();
    let id = cancel.id.clone();
    Some(
        h_flex()
            .w_full()
            .min_w_0()
            .h(super::layout::CONFIRM)
            .pl(px(10.))
            .gap(space::XS)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(Palette::of(cx).text.secondary)
                    .child("Cancel this delegation?"),
            )
            .child(adopt(
                "keep-delegation",
                Button::new("keep-delegation")
                    .small()
                    .label("Keep")
                    .track_focus(keep)
                    .on_click(move |_, window, cx| {
                        let _ = keep_view.update(cx, |view, cx| view.keep_delegation(window, cx));
                    }),
                Tone::Raised,
                radius::SM,
                cx,
            ))
            .child(adopt_dressed(
                "confirm-cancel-delegation",
                Button::new("confirm-cancel-delegation")
                    .small()
                    .label("Confirm")
                    .track_focus(confirm)
                    .accessibility_label("Confirm cancellation of this delegation")
                    .disabled(cancel.unavailable)
                    .on_click(move |_, window, cx| {
                        let _ = confirm_owner.view.update(cx, |view, cx| {
                            view.confirm_cancel_delegation(&confirm_owner.tab, &id, window, cx);
                        });
                    }),
                Dress::new(Tone::Danger, Scale::Small).unavailable(cancel.unavailable),
                radius::SM,
                cx,
            )),
    )
}
