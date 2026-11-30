//! Snapshot scenes and scroll-cache verification for native GPUI charts.

use std::time::{Duration, Instant};

use avcode_engine::{EngineConfig, Script};
use avcode_events::ThreadEvent;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ListOffset, Pixels, ScrollDelta, Size, point, px, size};

use super::{Fixture, Result, scenes};
use crate::chart;
use crate::thread::Item;

#[derive(Clone, Copy)]
pub(super) enum Stage {
    Done { scroll_y: f32 },
    DoneBottom,
    StreamingOpenFence,
}

pub(super) const SCENES: &[(&str, &str, Stage)] = &[
    (
        "chart-build-times",
        "compare-build-times",
        Stage::Done { scroll_y: 0.0 },
    ),
    (
        "chart-tour-top",
        "benchmark-tour",
        Stage::Done { scroll_y: 0.0 },
    ),
    ("chart-tour-bottom", "benchmark-tour", Stage::DoneBottom),
    (
        "chart-tour-streaming",
        "benchmark-tour",
        Stage::StreamingOpenFence,
    ),
    (
        "chart-edges-top",
        "chart-edge-cases",
        Stage::Done { scroll_y: 0.0 },
    ),
    (
        "chart-edges-zeros",
        "chart-edge-cases",
        Stage::Done { scroll_y: 640.0 },
    ),
    (
        "chart-edges-mid",
        "chart-edge-cases",
        Stage::Done { scroll_y: 1120.0 },
    ),
    ("chart-edges-invalid", "chart-edge-cases", Stage::DoneBottom),
];

pub(super) fn prompt(script: &str) -> &'static str {
    match script {
        "compare-build-times" => "Compare build times before and after splitting the parser crate.",
        "benchmark-tour" => "Show the benchmark tour across all chart types.",
        "chart-edge-cases" => "Run the chart edge-case suite.",
        _ => "Show the chart.",
    }
}

pub(super) fn fixture(
    script: &str,
    stage: Stage,
    dimensions: Size<Pixels>,
    mode: ThemeMode,
) -> Result<Fixture> {
    let speed = match stage {
        Stage::StreamingOpenFence => 1.0,
        Stage::Done { .. } | Stage::DoneBottom => 0.0,
    };
    Fixture::new(script, speed, dimensions, mode)
}

pub(super) fn play(script: &str, stage: Stage, fixture: &mut Fixture) -> Result<()> {
    fixture.prompt(prompt(script))?;
    match stage {
        Stage::StreamingOpenFence => {
            fixture.wait("open chart fence mid-stream", |view| {
                let text = latest_message_text(view);
                !scenes::ended(view) && has_open_chart_fence(&text) && text.len() >= 600
            })?;
            fixture.frame()?;
            Ok(())
        }
        Stage::Done { scroll_y } => {
            fixture.wait("chart turn to finish", |view| {
                scenes::ended(view) && scenes::answer_len(view) > 0
            })?;
            fixture.frame()?;
            scroll_answer(fixture, scroll_y)
        }
        Stage::DoneBottom => {
            fixture.wait("chart turn to finish", |view| {
                scenes::ended(view) && scenes::answer_len(view) > 0
            })?;
            fixture.frame()?;
            fixture.frame()?;
            let state = fixture
                .read(|view| view.active_tab().map(|tab| tab.list.clone()))
                .ok_or("no thread")?;
            state.scroll_to_end();
            fixture.frame()?;
            Ok(())
        }
    }
}

fn scroll_answer(fixture: &mut Fixture, offset_y: f32) -> Result<()> {
    let state = fixture
        .read(|view| view.active_tab().map(|tab| tab.list.clone()))
        .ok_or("no thread")?;
    let item_ix = fixture.read(|view| {
        view.active_tab().map_or(0, |tab| {
            let thread = tab.copy.borrow();
            thread
                .timeline
                .rows()
                .iter()
                .position(|&idx| matches!(thread.items().get(idx), Some(Item::Message { .. })))
                .unwrap_or(0)
        })
    });
    state.scroll_to(ListOffset {
        item_ix,
        offset_in_item: px(offset_y),
    });
    fixture.frame()?;
    fixture.frame()?;
    Ok(())
}

fn latest_message_text(view: &crate::view::WorkspaceView) -> String {
    view.active_tab()
        .and_then(|tab| {
            tab.copy
                .borrow()
                .items()
                .iter()
                .rev()
                .find_map(|item| match item {
                    Item::Message { text } => Some(text.clone()),
                    _ => None,
                })
        })
        .unwrap_or_default()
}

fn has_open_chart_fence(markdown: &str) -> bool {
    let opens = markdown.matches("```chart").count();
    let total_fences = markdown.matches("```").count();
    opens > 0 && !total_fences.is_multiple_of(2)
}

/// Verify that a thread with 20 settled charts scrolls without re-parsing any chart.
pub(super) fn check_scroll_cache() -> Result<()> {
    let mut script = Script::new();
    for i in 1..=20 {
        let body = format!(
            "### Chart {i}\n\n```chart\n{{\"kind\":\"bar\",\"title\":\"Series {i}\",\"unit\":\"ms\",\"labels\":[\"A\",\"B\",\"C\",\"D\"],\"series\":[{{\"name\":\"Run {i}\",\"values\":[{},{},{},{}]}}]}}\n```\n",
            i * 2,
            i * 3,
            i + 4,
            i * 5
        );
        script = script.emit(Duration::ZERO, ThreadEvent::MessageChunk { text: body });
        if i < 20 {
            script = script.emit(
                Duration::ZERO,
                ThreadEvent::ToolCall(avcode_events::ToolCall::new(
                    avcode_events::ToolCallId::new(format!("sep-{i}")),
                    format!("Step {i}"),
                    avcode_events::ToolKind::Read,
                )),
            );
        }
    }
    let config = EngineConfig::default()
        .script_delay_factor(0.0)
        .script("twenty-charts", script);
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(760.)), ThemeMode::Light)?;
    fixture.start("twenty-charts", None)?;
    fixture.prompt("Render twenty charts")?;
    fixture.wait("twenty charts to finish", scenes::ended)?;

    // Warm up every row once by stepping from top to bottom so all 20 charts settle.
    let state = fixture
        .read(|view| view.active_tab().map(|tab| tab.list.clone()))
        .ok_or("no thread")?;
    let rows = state.item_count();
    for row in 0..rows {
        state.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
        fixture.frame()?;
    }

    let parses_before_scroll = chart::cache::parse_count();
    let mut frames = Vec::new();
    for _ in 0..40 {
        let started = Instant::now();
        fixture.window(|window, cx| {
            window.scroll(
                "conversation",
                ScrollDelta::Pixels(point(px(0.), px(280.))),
                cx,
            );
        })?;
        frames.push(started.elapsed());
    }
    for _ in 0..40 {
        let started = Instant::now();
        fixture.window(|window, cx| {
            window.scroll(
                "conversation",
                ScrollDelta::Pixels(point(px(0.), px(-280.))),
                cx,
            );
        })?;
        frames.push(started.elapsed());
    }
    let parses_after_scroll = chart::cache::parse_count();
    if parses_after_scroll != parses_before_scroll {
        return Err(format!(
            "scrolling 20 settled charts triggered {} re-parses",
            parses_after_scroll - parses_before_scroll
        )
        .into());
    }
    frames.sort_unstable();
    let p95 = frames[(frames.len() - 1) * 95 / 100].as_secs_f64() * 1_000.0;
    let max = frames[frames.len() - 1].as_secs_f64() * 1_000.0;
    log::info!(
        "20-chart scroll verified: 0 re-parses across 80 scroll steps (p95 {p95:.2} ms, max {max:.2} ms)"
    );
    Ok(())
}
