//! The chart block inside a reply: the custom Markdown parser that recognises a `chart`
//! fence, and the renderer that draws it, its placeholder or its fallback.

use std::sync::Arc;

use gpui_kit::base::text::{MarkdownNode, MarkdownParseContext, markdown_ast};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, Entity, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};

use super::bars::BarsPlot;
use super::cache::{self, CachedChart};
use super::fallback;
use super::fence;
use super::header::{self, Actions};
use super::keys;
use super::layout::{self, Shape};
use super::lines::LinesPlot;
use super::measure::measured_height;
use super::pie;
use super::spec::ChartKind;
use super::stats;

pub(crate) const BLOCK_NAME: &str = "avcode-chart";

/// What the parser found in a `chart` fence.
#[derive(Clone, Debug)]
pub(crate) enum ChartBlock {
    Unclosed {
        source: SharedString,
    },
    Ready {
        chart: Arc<CachedChart>,
        source: SharedString,
        hash: u64,
    },
    Invalid {
        source: SharedString,
        reason: SharedString,
        hash: u64,
    },
}

/// Turn a `chart` code block into a chart node; every other node is left to Markdown.
/// What a `chart` block shows while its fence is still open.
const UNCLOSED: &str = "Drawing chart…";

/// The text a `chart` block draws in place of its code, as `parse_block`
/// gives it: the waiting words while its fence is open, its table when it
/// draws, its source when it cannot. Find reads the same text.
pub(crate) fn drawn_text(value: &str, block_source: &str) -> String {
    if !fence::is_closed(block_source) {
        return UNCLOSED.into();
    }
    match cache::parse_cached(value).as_ref() {
        Ok(chart) => chart.markdown_table.clone(),
        Err(_) => value.to_owned(),
    }
}

pub(crate) fn parse_block(
    node: &markdown_ast::Node,
    cx: &MarkdownParseContext<'_>,
) -> Option<MarkdownNode> {
    let markdown_ast::Node::Code(code) = node else {
        return None;
    };
    if !code.lang.as_deref()?.eq_ignore_ascii_case("chart") {
        return None;
    }
    let source = SharedString::from(code.value.clone());
    if !cx.node_source(node).is_some_and(fence::is_closed) {
        let block = ChartBlock::Unclosed { source };
        return Some(MarkdownNode::new(BLOCK_NAME, block).text(UNCLOSED));
    }
    let hash = cache::hash_body(&code.value);
    let outcome = cache::parse_cached(&code.value);
    match outcome.as_ref() {
        Ok(chart) => {
            let chart = Arc::new(chart.clone());
            let table = SharedString::from(chart.markdown_table.clone());
            let summary = SharedString::from(chart.summary.clone());
            let block = ChartBlock::Ready {
                chart,
                source,
                hash,
            };
            Some(
                MarkdownNode::new(BLOCK_NAME, block)
                    .text(table.clone())
                    .markdown(table)
                    .accessibility_label(summary),
            )
        }
        Err(error) => {
            let reason = SharedString::from(error.reason.clone());
            let markdown = format!("```chart\n{}\n```", code.value);
            let label = format!("Chart not drawn: {reason}");
            let block = ChartBlock::Invalid {
                source: source.clone(),
                reason,
                hash,
            };
            Some(
                MarkdownNode::new(BLOCK_NAME, block)
                    .text(source)
                    .markdown(markdown)
                    .accessibility_label(label),
            )
        }
    }
}

/// Draw a parsed chart node. `streaming` is whether the reply is still arriving.
pub(crate) fn render_block(
    node: &MarkdownNode,
    streaming: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Some(block) = node.data::<ChartBlock>() else {
        return div().into_any_element();
    };
    let offset = node.source_range().map_or(0, |range| range.start as u64);
    match block {
        ChartBlock::Unclosed { source } if streaming => fallback::placeholder(source, cx),
        ChartBlock::Unclosed { source } => {
            fallback::invalid(offset, source, "the fence was never closed.", cx)
        }
        ChartBlock::Invalid {
            source,
            reason,
            hash,
        } => fallback::invalid(hash ^ offset, source, reason, cx),
        ChartBlock::Ready {
            chart,
            source,
            hash,
        } => render_chart(chart, source, hash ^ offset, window, cx),
    }
}

fn focus_handle(
    key: (&'static str, u64),
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::FocusHandle {
    window
        .use_keyed_state(key, cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone()
}

fn render_chart(
    chart: &Arc<CachedChart>,
    source: &SharedString,
    key: u64,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let spec = Arc::new(chart.spec.clone());
    let dark = cx.theme().mode.is_dark();
    let focus = focus_handle(("chart-focus", key), window, cx);
    let copy_table = focus_handle(("chart-copy-table-focus", key), window, cx);
    let copy_json = focus_handle(("chart-copy-json-focus", key), window, cx);
    let selected: Entity<Option<usize>> =
        window.use_keyed_state(("chart-selected", key), cx, |_, _| None);
    let selection = *selected.read(cx);
    let focused = focus.is_focused(window);
    let visible = focused || copy_table.is_focused(window) || copy_json.is_focused(window);
    let actions = header::actions(
        Actions {
            key,
            chart,
            source: source.clone(),
            focus: [&copy_table, &copy_json],
            visible,
            readout: selection.and_then(|index| keys::readout(&spec, index)),
        },
        window,
        cx,
    );
    let count = spec.labels.len();
    let ring = cx.theme().ring;
    v_flex()
        .id(("chart-block", key))
        .group("chart-block")
        .relative()
        .w_full()
        .gap(px(layout::BODY_GAP))
        .track_focus(&focus)
        .tab_stop(true)
        .role(Role::Figure)
        .aria_label(chart.summary.clone())
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let current = *selected.read(cx);
            if let Some(next) = keys::step(&event.keystroke.key, current, count) {
                selected.update(cx, |slot, cx| {
                    *slot = next;
                    cx.notify();
                });
                window.refresh();
            }
        })
        .when(focused, |block| {
            block.child(
                div()
                    .absolute()
                    .top(px(-6.))
                    .bottom(px(-6.))
                    .left(px(-8.))
                    .right(px(-8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(ring.opacity(0.7)),
            )
        })
        .children(header::header(&spec, dark, cx))
        .child(body(&spec, key, dark, selection, cx))
        .child(actions)
        .into_any_element()
}

fn body(
    spec: &Arc<super::spec::ChartSpec>,
    key: u64,
    dark: bool,
    selected: Option<usize>,
    cx: &App,
) -> AnyElement {
    let plot = match spec.kind {
        ChartKind::Stats => return stats::render(&spec.tiles, cx),
        ChartKind::Pie | ChartKind::Donut => {
            return pie::render(ElementId::from(("chart-pie", key)), spec, dark, cx);
        }
        ChartKind::Bar => BarsPlot::new(("chart-bars", key).into(), spec.clone(), dark, selected)
            .into_any_element(),
        ChartKind::Line | ChartKind::Area => {
            LinesPlot::new(("chart-lines", key).into(), spec.clone(), dark, selected)
                .into_any_element()
        }
    };
    let shape = Shape::of(spec);
    div()
        .relative()
        .w_full()
        .child(measured_height(move |width| {
            layout::body_height(&shape, width)
        }))
        .child(div().absolute().inset_0().child(plot))
        .into_any_element()
}
