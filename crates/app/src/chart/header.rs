//! A chart's header: the title in the weight of a small heading, one muted line with the
//! subtitle, the unit and (for several series) the legend, and the copy actions that
//! appear on hover or focus in the manner of a code block's Copy.

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClipboardItem, Div, FocusHandle, FontWeight, InteractiveElement as _, ParentElement as _,
    SharedString, Stateful, Styled as _, Window, div, px,
};

use super::cache::CachedChart;
use super::layout;
use super::number::{truncate_label, unit_name};
use super::palette;
use super::spec::{ChartKind, ChartSpec};
use crate::surface::texture_button::{Tone, adopt};
use crate::theme::scale::{radius, space, typography};

/// The muted text before the legend: subtitle and what the values measure.
pub(crate) fn meta_text(spec: &ChartSpec) -> Option<String> {
    let axis = match (spec.y_title.as_deref(), spec.unit.as_deref()) {
        (Some(axis), Some(unit)) => Some(format!("{axis} ({unit})")),
        (Some(axis), None) => Some(axis.to_owned()),
        (None, Some(unit))
            if matches!(
                spec.kind,
                ChartKind::Bar | ChartKind::Line | ChartKind::Area
            ) =>
        {
            Some(format!("in {}", unit_name(unit)))
        }
        _ => None,
    };
    // A subtitle that already names the unit ("Average milliseconds per stage") says it once.
    let axis = axis.filter(|_| {
        let named = spec
            .unit
            .as_deref()
            .map(unit_name)
            .unwrap_or_default()
            .to_lowercase();
        spec.y_title.is_some()
            || named.is_empty()
            || !spec
                .subtitle
                .as_deref()
                .unwrap_or_default()
                .to_lowercase()
                .contains(&named)
    });
    match (spec.subtitle.as_deref(), axis) {
        (Some(subtitle), Some(axis)) => Some(format!("{subtitle} · {axis}")),
        (Some(subtitle), None) => Some(subtitle.to_owned()),
        (None, Some(axis)) => Some(axis),
        (None, None) => None,
    }
}

/// Title and muted line, or `None` when the chart has neither.
pub(crate) fn header(spec: &ChartSpec, dark: bool, cx: &App) -> Option<Div> {
    let colors = cx.theme();
    let title = spec.title.as_ref().map(|title| {
        div()
            .h(px(layout::TITLE_LINE))
            .line_height(px(layout::TITLE_LINE))
            .text_size(typography::HEADING.size)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(colors.foreground)
            .truncate()
            .child(title.clone())
    });
    let meta = meta_line(spec, dark, cx);
    if title.is_none() && meta.is_none() {
        return None;
    }
    Some(
        v_flex()
            .w_full()
            .gap(px(layout::HEADER_GAP))
            .children(title)
            .children(meta),
    )
}

fn meta_line(spec: &ChartSpec, dark: bool, cx: &App) -> Option<Div> {
    let muted = cx.theme().muted_foreground;
    let text = meta_text(spec);
    let legend = spec.series.len() > 1
        && matches!(
            spec.kind,
            ChartKind::Bar | ChartKind::Line | ChartKind::Area
        );
    if text.is_none() && !legend {
        return None;
    }
    let entries = spec
        .series
        .iter()
        .enumerate()
        .filter(|_| legend)
        .map(|(index, series)| {
            h_flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .size(px(8.))
                        .rounded(px(2.))
                        .bg(palette::series_color(index, dark)),
                )
                .child(truncate_label(&series.name, layout::MAX_LEGEND_LABEL_CHARS))
        });
    Some(
        h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .min_h(px(layout::META_LINE))
            .line_height(px(layout::META_LINE))
            .gap_x(px(14.))
            .text_size(typography::SMALL.size)
            .text_color(muted)
            .children(text)
            .when(legend, |line| {
                line.child(h_flex().flex_wrap().gap_x(px(14.)).children(entries))
            }),
    )
}

/// The copy actions and, while a category is selected by keyboard, its readout.
pub(crate) struct Actions<'a> {
    pub(crate) key: u64,
    pub(crate) chart: &'a CachedChart,
    pub(crate) source: SharedString,
    pub(crate) focus: [&'a FocusHandle; 2],
    pub(crate) visible: bool,
    pub(crate) readout: Option<String>,
}

pub(crate) fn actions(actions: Actions<'_>, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let Actions {
        key,
        chart,
        source,
        focus,
        visible,
        readout,
    } = actions;
    let copied = window.use_keyed_state(("chart-copied", key), cx, |_, _| None::<&'static str>);
    let done = *copied.read(cx);
    let table = chart.markdown_table.clone();
    let button = |id: &'static str,
                  label: &'static str,
                  done_label: &'static str,
                  text: String,
                  focus: &FocusHandle| {
        let copied = copied.clone();
        Button::new((id, key))
            .label(if done == Some(id) { done_label } else { label })
            .small()
            .track_focus(focus)
            .on_click(move |_, window, cx| {
                crate::clipboard::write(cx, ClipboardItem::new_string(text.clone()));
                copied.update(cx, |copied, cx| {
                    *copied = Some(id);
                    cx.notify();
                });
                window.refresh();
            })
    };
    let background = cx.theme().background;
    h_flex()
        .id(("chart-actions", key))
        .absolute()
        .top(px(-3.))
        .right_0()
        .items_center()
        .gap(space::XS)
        .pl(space::SM)
        .bg(background)
        .when(!visible && readout.is_none(), |row| row.opacity(0.))
        .group_hover("chart-block", |style| style.opacity(1.))
        .children(readout.map(|text| {
            div()
                .text_size(typography::SMALL.size)
                .text_color(cx.theme().foreground)
                .pr(space::SM)
                .child(text)
        }))
        .child(adopt(
            ("chart-copy-table", key),
            button("chart-copy-table", "Copy table", "Copied", table, focus[0])
                .accessibility_label("Copy the chart's data as a Markdown table"),
            Tone::Ghost,
            radius::SM,
            cx,
        ))
        .child(adopt(
            ("chart-copy-json", key),
            button(
                "chart-copy-json",
                "Copy JSON",
                "Copied",
                source.to_string(),
                focus[1],
            )
            .accessibility_label("Copy the chart's description"),
            Tone::Ghost,
            radius::SM,
            cx,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::parse::parse;

    #[test]
    fn meta_text_names_the_unit_once() {
        let text = |json: &str| meta_text(&parse(json).expect("valid"));
        assert_eq!(
            text(r#"{"kind":"bar","subtitle":"cargo check","unit":"s","labels":["a"],"series":[{"values":[1]}]}"#).as_deref(),
            Some("cargo check · in seconds")
        );
        assert_eq!(
            text(r#"{"kind":"line","y_title":"Frame time","unit":"ms","labels":["a"],"series":[{"values":[1]}]}"#).as_deref(),
            Some("Frame time (ms)")
        );
        assert_eq!(
            text(r#"{"kind":"bar","subtitle":"Average milliseconds per stage","unit":"ms","labels":["a"],"series":[{"values":[1]}]}"#).as_deref(),
            Some("Average milliseconds per stage")
        );
        assert_eq!(
            text(r#"{"kind":"donut","unit":"MB","labels":["a"],"series":[{"values":[1]}]}"#),
            None
        );
    }
}
