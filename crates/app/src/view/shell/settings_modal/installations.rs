use std::path::Path;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
use crate::discovery::{self, HarnessChoice, shown_path};
use crate::surface::texture_button::{self, Tone};
use crate::theme::scale::{radius, space, typography};
use crate::theme::tokens::Palette;

pub(super) fn installations(
    choice: &HarnessChoice<'_>,
    pinned: Option<&Path>,
    cx: &Context<WorkspaceView>,
) -> Option<Div> {
    let report = choice.report;
    if report.installations.is_empty() && pinned.is_none() && report.cleared_pin.is_none() {
        return None;
    }
    let palette = Palette::of(cx);
    let harness = report.harness;
    Some(
        v_flex()
            .gap(space::XS)
            .text_size(typography::MICRO.size)
            .text_color(palette.text.muted)
            .children(
                report
                    .cleared_pin
                    .as_deref()
                    .map(|path| div().child(format!("Removed missing pin · {}", shown_path(path)))),
            )
            .children(
                pinned
                    .filter(|path| {
                        !report
                            .installations
                            .iter()
                            .any(|installation| installation.executable == *path)
                    })
                    .map(|path| {
                        let id = format!("missing-pin-{}", harness.key());
                        h_flex()
                            .gap(space::XS)
                            .child(div().flex_1().child(shown_path(path)))
                            .child(texture_button::adopt(
                                id.clone(),
                                Button::new(id).small().label("Unpin").on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.set_harness_pin(harness, None, cx);
                                    },
                                )),
                                Tone::Ghost,
                                radius::SM,
                                cx,
                            ))
                    }),
            )
            .children(
                report
                    .installations
                    .iter()
                    .enumerate()
                    .map(|(index, installation)| {
                        let path = &installation.executable;
                        let is_pinned = pinned == Some(path.as_path());
                        let selected = report.selected == Some(index);
                        let pin = (!is_pinned).then(|| path.clone());
                        let id = format!("installation-{}-{index}", harness.key());
                        let describe = format!(
                            "{} · {}{}",
                            discovery::release_label(installation.version.release()),
                            discovery::state_label(&installation.readiness),
                            if selected { " · Selected" } else { "" },
                        );
                        let update = (!selected)
                            .then(|| choice.installation_update_detail(installation))
                            .flatten();
                        h_flex()
                            .gap(space::XS)
                            .items_center()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .child(shown_path(path)),
                                    )
                                    .child(describe)
                                    .children(update),
                            )
                            .child(texture_button::adopt(
                                id.clone(),
                                Button::new(id)
                                    .small()
                                    .label(if is_pinned { "Unpin" } else { "Pin" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_harness_pin(harness, pin.clone(), cx);
                                    })),
                                Tone::Ghost,
                                radius::SM,
                                cx,
                            ))
                    }),
            ),
    )
}
