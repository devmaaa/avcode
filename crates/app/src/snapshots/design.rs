//! Design pictures: the gallery of tokens and primitives, and the title row in
//! its variants. Both draw prepared elements, without the engine.

mod foundation;
mod mocks;

use std::path::Path;
use std::sync::Arc;

use gpui_kit::component::{ActiveTheme as _, ThemeMode, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Result;
use crate::theme;
use crate::theme::scale::{space, typography};
use crate::theme::tokens::Palette;
use crate::title_row::{RowAction, TitleRow};

/// Sidebar width used by the pictures, the shell's compact width.
const SIDEBAR: Pixels = px(theme::SIDEBAR_COMPACT as f32);
const FOLDER: &str = "/Projects/Operations/weekly-reports";
const TITLE: &str = "Review weekly reports and confirm the reconciliation totals";

/// The design pictures by scene name.
#[derive(Clone, Copy)]
pub(super) enum Picture {
    Gallery,
    TitleRow,
}

impl Picture {
    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "design-gallery" => Some(Self::Gallery),
            "title-row" => Some(Self::TitleRow),
            _ => None,
        }
    }

    /// Draw the picture into `path` at `dimensions` in `mode`.
    pub(super) fn capture(
        self,
        dimensions: Size<Pixels>,
        mode: ThemeMode,
        path: &Path,
    ) -> Result<()> {
        let mut cx = HeadlessAppContext::with_platform(
            platform::current_platform(true).text_system(),
            Arc::new(crate::assets::AppAssets),
            platform::current_headless_renderer,
        );
        cx.update(|cx| {
            init(cx);
            theme::install(mode, cx);
            // Pictures show the end state of every animation.
            cx.set_reduce_motion(true);
        });
        let window = cx.open_window(dimensions, |window, cx| {
            let view = cx.new(|_| PictureView(self));
            cx.new(|cx| base::Root::new(view, window, cx))
        })?;
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            })?;
        }
        cx.capture_screenshot(window.into())?.save(path)?;
        Ok(())
    }
}

struct PictureView(Picture);

impl Render for PictureView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let page = v_flex()
            .size_full()
            .bg(palette.surface.window.background)
            .text_color(palette.text.primary)
            .text_size(typography::BODY.size)
            .line_height(typography::BODY.line_height)
            .font_family(cx.theme().font_family.clone());
        match self.0 {
            Picture::Gallery => page.child(sample_row(true)).child(gallery(window, cx)),
            Picture::TitleRow => page.children(title_variants(cx)),
        }
    }
}

fn gallery(window: &Window, cx: &App) -> Div {
    h_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .p(space::LG)
        .gap(space::XL)
        .items_start()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::LG)
                .child(foundation::surfaces(window, cx))
                .child(foundation::type_scale(cx))
                .child(foundation::states(cx))
                .child(foundation::buttons(cx))
                .child(foundation::pip_meters(cx)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::LG)
                .child(mocks::texture_card(cx))
                .child(mocks::tool_card(cx))
                .child(mocks::permission_card(cx))
                .child(mocks::sidebar_rows(window, cx)),
        )
}

/// A title row as the workspace builds it for an open thread.
fn sample_row(sidebar: bool) -> TitleRow {
    TitleRow::new(sidebar, SIDEBAR, TITLE.into())
        .working_directory(Some(FOLDER.into()))
        .history(true, false)
        .action(RowAction::new(
            "switcher",
            "icons/search.svg",
            "Switch threads · ⌘K",
        ))
        .action(RowAction::new(
            "new-child",
            "icons/git-branch-plus.svg",
            "New child thread",
        ))
        .action(RowAction::new("copy", "icons/copy.svg", "Copy thread"))
        .panel_toggle(
            RowAction::new("panel", "icons/panel-right.svg", "Hide panel")
                .selected(true)
                .expanded(true),
        )
}

/// The row with the sidebar open, hidden, and with no thread open, each with
/// a strip of the sidebar or content below it so the divider can be judged.
fn title_variants(cx: &App) -> Vec<AnyElement> {
    let palette = Palette::of(cx);
    let empty = TitleRow::new(true, SIDEBAR, SharedString::default()).history(false, false);
    let rows = [
        ("Sidebar open", sample_row(true), true),
        ("Sidebar hidden", sample_row(false), false),
        ("No thread open", empty, true),
    ];
    rows.into_iter()
        .enumerate()
        .map(|(index, (label, row, sidebar))| {
            v_flex()
                .id(("title-variant", index))
                .w_full()
                .child(row)
                .child(
                    h_flex()
                        .w_full()
                        .h(space::XXL * 2.)
                        .when(sidebar, |strip| {
                            strip.child(
                                div()
                                    .w(SIDEBAR)
                                    .h_full()
                                    .flex_none()
                                    .bg(palette.surface.sidebar.background)
                                    .border_r_1()
                                    .border_color(palette.surface.divider),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .p(space::MD)
                                .text_size(typography::SMALL.size)
                                .text_color(palette.text.muted)
                                .child(label),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(space::XS)
                        .bg(palette.surface.sunken.background),
                )
                .into_any_element()
        })
        .collect()
}
