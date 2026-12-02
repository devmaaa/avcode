//! The harness shelf's reasoning column: one row per level the shown model
//! takes, lowest first, each with its Pip Meter, the chosen one raised; or
//! in words, when the harness reported no levels or the model takes none.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::super::dock::meter::{LevelRow, Meter};
use crate::surface::PipMeter;
use crate::surface::press::{Press, looks};
use crate::theme::motion;
use crate::theme::scale::{shelf, space, typography};
use crate::theme::tokens::{Palette, shadow};
use crate::view::WorkspaceView;

/// The pips the unlit harness default draws.
const DEFAULT_STEPS: usize = 4;

pub(super) struct Column<'a> {
    pub(super) meter: &'a Meter,
    pub(super) width: Pixels,
    /// Whether a level can be chosen here.
    pub(super) enabled: bool,
    pub(super) scroll: &'a ScrollHandle,
}

pub(super) fn render(column: &Column<'_>, cx: &Context<WorkspaceView>) -> impl IntoElement {
    let palette = Palette::of(cx);
    let base = v_flex()
        .id("reasoning-meter")
        .test_support()
        .min_h_0()
        .justify_start()
        .py(shelf::MODELS_Y)
        .px(shelf::MODELS_X)
        .pr(shelf::MODELS_X + space::XS)
        .gap(shelf::TABS_GAP)
        .bg(palette.surface.paper_soft)
        .text_size(typography::CAPTION.size)
        .role(Role::Group);
    let content = match column.meter {
        Meter::HarnessDefault => base
            .aria_label("Reasoning: the harness default")
            .child(raised(
                h_flex()
                    .child(div().min_w_0().truncate().child("Harness default"))
                    .child(PipMeter::new(None, DEFAULT_STEPS)),
                cx,
            ))
            .child(note("The harness chooses until it reports its levels.", cx)),
        Meter::NoLevels => base
            .aria_label("Reasoning: this model takes no level")
            .child(note("This model takes no reasoning level.", cx)),
        Meter::Levels(rows) => base.aria_label("Reasoning level · ⌥↑↓").children(
            rows.iter()
                .map(|row| level(row, column.enabled, cx).into_any_element()),
        ),
    };
    crate::surface::scroll_area(content, column.scroll, cx)
        .w(column.width)
        .h_full()
        .flex_none()
}

/// One level (the design's `.eff-row`): its word and its pips, raised on
/// the page when it is the one chosen.
fn level(row: &LevelRow, enabled: bool, cx: &Context<WorkspaceView>) -> impl IntoElement {
    let palette = Palette::of(cx);
    let id = row.id.clone();
    let face = SharedString::from(format!("level-face-{}", row.id));
    let line = h_flex()
        .id(SharedString::from(format!("level-{}", row.id)))
        .test_support()
        .role(Role::ListBoxOption)
        .aria_label(format!(
            "{}{}",
            row.label,
            if row.default { ", default" } else { "" }
        ))
        .aria_selected(row.chosen)
        .child(
            div()
                .flex_1()
                .min_w(px(40.))
                .truncate()
                .child(row.label.clone()),
        )
        .child(level_pips(row));
    if row.chosen {
        // The chosen level is a raised thumb: it keeps its look and still
        // sinks under a press.
        let look = looks::held(
            palette.surface.window.background,
            shadow::thumb(palette.dark),
            palette.text.primary,
        );
        return Press::new(face, raised(line, cx), look, motion::INSTANT)
            .rounded(shelf::EFFORT_RADIUS)
            .into_any_element();
    }
    let line = rest(line)
        .text_color(palette.text.muted)
        .when(enabled, |line| {
            line.cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| view.pick_level(&id, cx)))
        });
    Press::new(
        face,
        line,
        looks::row(palette, palette.text.muted),
        motion::INSTANT,
    )
    .rounded(shelf::EFFORT_RADIUS)
    .disabled(!enabled)
    .inked()
    .into_any_element()
}

fn level_pips(row: &LevelRow) -> PipMeter {
    let (step, count) = pip_position(row.step, row.steps);
    PipMeter::new(Some(step), count)
}

fn pip_position(step: usize, steps: usize) -> (usize, usize) {
    let pips = steps.min(5);
    let step = (step * pips).checked_div(steps).unwrap_or(0);
    (step.min(pips.saturating_sub(1)), pips)
}

fn rest<E: Styled>(line: E) -> E {
    line.flex_none()
        .h(shelf::EFFORT_ROW)
        .px(shelf::EFFORT_PAD)
        .rounded(shelf::EFFORT_RADIUS)
        .justify_between()
        .gap(shelf::TAB_GAP)
}

fn raised<E: Styled>(line: E, cx: &Context<WorkspaceView>) -> E {
    let palette = Palette::of(cx);
    rest(line)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.text.primary)
}

fn note(text: &'static str, cx: &Context<WorkspaceView>) -> impl IntoElement {
    div()
        .px(shelf::EFFORT_PAD)
        .text_size(typography::MICRO.size)
        .line_height(typography::MICRO.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::pip_position;

    #[test]
    fn a_long_reasoning_scale_preserves_the_labels_room_and_both_ends() {
        assert_eq!(pip_position(0, 16), (0, 5));
        assert_eq!(pip_position(8, 16), (2, 5));
        assert_eq!(pip_position(15, 16), (4, 5));
        assert_eq!(pip_position(1, 3), (1, 3));
    }
}
