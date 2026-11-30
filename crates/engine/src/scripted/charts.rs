//! Built-in scripted conversations exercising native GPUI charts:
//! "Compare build times", "Benchmark tour" and "Chart edge cases".

use std::time::Duration;

use avcode_events::{
    ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind, ToolStatus,
};

use super::Script;

pub(super) const COMPARE_BUILD_TIMES: &str = "compare-build-times";
pub(super) const BENCHMARK_TOUR: &str = "benchmark-tour";
pub(super) const CHART_EDGE_CASES: &str = "chart-edge-cases";

const CHUNK_EVERY: Duration = Duration::from_millis(12);
const STREAM_SIZES: &[usize] = &[7, 11, 5, 9, 13, 6];

const BUILD_TIMES_REPLY: &str = "Splitting the parser crate cut cold compile time by more than half while keeping cached rebuilds under a quarter second.\n\n\
```chart\n\
{\"kind\":\"bar\",\"title\":\"Workspace build times\",\"subtitle\":\"Clean vs. cached cargo check\",\"unit\":\"s\",\"horizontal\":true,\"labels\":[\"Cold\",\"Incremental\",\"Cached\"],\"series\":[{\"name\":\"Before\",\"values\":[8.4,1.2,0.4]},{\"name\":\"After\",\"values\":[3.1,0.6,0.2]}]}\n\
```\n\n\
The biggest win comes from keeping GPUI and its macros out of the engine crate, so parser edits no longer recompile the window layer.\n";

const BENCHMARK_TOUR_REPLY: &str = "## Render benchmark summary\n\n\
Off-screen headless measurements on an M4 Pro across streaming, scrolling and chart layout:\n\n\
```chart\n\
{\"kind\":\"stats\",\"title\":\"Headline numbers\",\"tiles\":[{\"label\":\"Cold build\",\"value\":\"3.1 s\",\"change\":\"-63%\",\"direction\":\"down\",\"good\":true},{\"label\":\"Stream p95\",\"value\":\"9.8 ms\",\"change\":\"-16%\",\"direction\":\"down\",\"good\":true},{\"label\":\"Scroll p95\",\"value\":\"3.4 ms\",\"change\":\"-8%\",\"direction\":\"down\",\"good\":true},{\"label\":\"Cache hit\",\"value\":\"99.4%\",\"change\":\"+4.2%\",\"direction\":\"up\",\"good\":true}]}\n\
```\n\n\
Frame times stayed well under the 16.6 ms budget over twenty consecutive streaming bursts across all three workloads:\n\n\
```chart\n\
{\"kind\":\"line\",\"title\":\"Frame time over twenty runs\",\"subtitle\":\"95th percentile per run\",\"unit\":\"ms\",\"x_title\":\"Run\",\"y_title\":\"Frame time\",\"labels\":[\"R1\",\"R2\",\"R3\",\"R4\",\"R5\",\"R6\",\"R7\",\"R8\",\"R9\",\"R10\",\"R11\",\"R12\",\"R13\",\"R14\",\"R15\",\"R16\",\"R17\",\"R18\",\"R19\",\"R20\"],\"series\":[{\"name\":\"Streamed prose\",\"values\":[11.8,11.4,11.1,10.9,10.7,10.5,10.3,10.1,9.9,9.8,9.7,9.6,9.5,9.4,9.6,9.5,9.3,9.2,9.1,9.0]},{\"name\":\"Mixed charts\",\"values\":[13.2,12.8,12.5,12.1,11.9,11.6,11.4,11.2,10.9,10.8,10.6,10.5,10.4,10.2,10.3,10.1,10.0,9.9,9.8,9.7]},{\"name\":\"Virtual scroll\",\"values\":[4.3,4.2,4.1,4.0,3.9,3.9,3.8,3.8,3.7,3.7,3.6,3.6,3.6,3.5,3.5,3.5,3.4,3.4,3.4,3.4]}]}\n\
```\n\n\
Breaking down each frame shows syntax highlighting and text shaping dominate, while chart painting stays small:\n\n\
```chart\n\
{\"kind\":\"bar\",\"title\":\"Frame time breakdown\",\"subtitle\":\"Average milliseconds per stage\",\"unit\":\"ms\",\"stacked\":true,\"labels\":[\"Prose\",\"Code\",\"Charts\",\"Mixed\"],\"series\":[{\"name\":\"Layout\",\"values\":[1.4,1.8,1.2,1.9]},{\"name\":\"Text & highlight\",\"values\":[2.8,6.4,1.6,5.1]},{\"name\":\"Paint\",\"values\":[0.9,1.2,1.1,1.6]}]}\n\
```\n\n\
Across a typical session, most rendered blocks are plain prose and tool cards:\n\n\
```chart\n\
{\"kind\":\"donut\",\"title\":\"Rendered block share\",\"subtitle\":\"1,000-row sample thread\",\"unit\":\"blocks\",\"labels\":[\"Prose\",\"Tool cards\",\"Code blocks\",\"Charts\",\"Tables\"],\"series\":[{\"name\":\"Blocks\",\"values\":[540,210,145,65,40]}]}\n\
```\n\n\
All four visual types render directly on the thread background without a web view.\n";

const EDGE_CASES_REPLY: &str = "## Chart edge cases\n\n\
### Negative values\n\n\
```chart\n\
{\"kind\":\"bar\",\"title\":\"Memory delta by crate\",\"subtitle\":\"Change after cache tuning\",\"unit\":\"MB\",\"labels\":[\"events\",\"storage\",\"engine\",\"highlight\",\"app\"],\"series\":[{\"name\":\"Delta\",\"values\":[-1.2,0.8,-14.6,-6.4,3.5]}]}\n\
```\n\n\
### Single point\n\n\
```chart\n\
{\"kind\":\"line\",\"title\":\"Single measurement\",\"unit\":\"ms\",\"labels\":[\"Run 1\"],\"series\":[{\"name\":\"Latency\",\"values\":[4.2]}]}\n\
```\n\n\
### All zeros\n\n\
```chart\n\
{\"kind\":\"bar\",\"title\":\"Dropped frames\",\"unit\":\"frames\",\"labels\":[\"Light\",\"Dark\",\"Narrow\",\"Wide\"],\"series\":[{\"name\":\"Drops\",\"values\":[0,0,0,0]}]}\n\
```\n\n\
### One huge outlier\n\n\
```chart\n\
{\"kind\":\"bar\",\"title\":\"Fixture sizes\",\"unit\":\"bytes\",\"labels\":[\"Ping\",\"Small\",\"Medium\",\"Full log\"],\"series\":[{\"name\":\"Size\",\"values\":[12,18,24,48500]}]}\n\
```\n\n\
### Very long labels\n\n\
```chart\n\
{\"kind\":\"bar\",\"title\":\"Longest module paths\",\"unit\":\"ms\",\"labels\":[\"crates/engine/src/claude/translate/subagents.rs\",\"crates/app/src/conversation/timeline_virtual_list.rs\",\"crates/storage/src/migrations/v0004_thread_log_wal.rs\"],\"series\":[{\"name\":\"Parse\",\"values\":[14.2,9.8,6.1]}]}\n\
```\n\n\
### Right-to-left and emoji labels\n\n\
```chart\n\
{\"kind\":\"bar\",\"title\":\"Locale & emoji labels\",\"horizontal\":true,\"unit\":\"ms\",\"labels\":[\"🚀 Fast path\",\"مرحبا بالعالم\",\"שלום עולם\",\"🎨 Theme swap\"],\"series\":[{\"name\":\"Time\",\"values\":[2.4,5.1,4.8,1.9]}]}\n\
```\n\n\
### Twelve series\n\n\
```chart\n\
{\"kind\":\"area\",\"title\":\"Twelve workers over six ticks\",\"unit\":\"ops\",\"labels\":[\"T1\",\"T2\",\"T3\",\"T4\",\"T5\",\"T6\"],\"series\":[{\"name\":\"W1\",\"values\":[12,15,14,18,20,19]},{\"name\":\"W2\",\"values\":[10,12,13,15,17,16]},{\"name\":\"W3\",\"values\":[9,11,10,13,14,15]},{\"name\":\"W4\",\"values\":[8,9,11,12,13,12]},{\"name\":\"W5\",\"values\":[7,8,9,10,11,10]},{\"name\":\"W6\",\"values\":[6,7,8,9,9,11]},{\"name\":\"W7\",\"values\":[5,6,7,8,8,9]},{\"name\":\"W8\",\"values\":[4,5,6,7,7,8]},{\"name\":\"W9\",\"values\":[4,4,5,6,6,7]},{\"name\":\"W10\",\"values\":[3,4,4,5,5,6]},{\"name\":\"W11\",\"values\":[2,3,3,4,4,5]},{\"name\":\"W12\",\"values\":[1,2,2,3,3,4]}]}\n\
```\n\n\
### Invalid descriptions (fallback to code block)\n\n\
```chart\n\
{\"kind\":\"treemap\",\"title\":\"Unknown kind\",\"labels\":[\"A\"],\"series\":[{\"values\":[10]}]}\n\
```\n\n\
```chart\n\
{\"kind\":\"bar\",\"labels\":[\"Broken JSON\"\n\
```\n\n\
```chart\n\
{\"kind\":\"pie\",\"title\":\"Negative slice\",\"labels\":[\"A\",\"B\"],\"series\":[{\"values\":[10,-5]}]}\n\
```\n";

pub(super) fn compare_build_times() -> Script {
    let before_id = ToolCallId::new("bench-before");
    let after_id = ToolCallId::new("bench-after");
    let before = ToolCall::new(
        before_id.clone(),
        "Measure baseline build times",
        ToolKind::Execute,
    );
    let after = ToolCall::new(
        after_id.clone(),
        "Measure post-refactor build times",
        ToolKind::Execute,
    );

    Script::new()
        .emit(Duration::from_millis(80), ThreadEvent::ToolCall(before))
        .emit(
            Duration::from_millis(120),
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(before_id.clone()).status(ToolStatus::InProgress),
            ),
        )
        .emit(
            Duration::from_millis(180),
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(before_id)
                    .status(ToolStatus::Completed)
                    .content(vec![ToolCallContent::Terminal {
                        exit_code: None,
                        output: "cold: 8.4s  incremental: 1.2s  cached: 0.4s".into(),
                    }]),
            ),
        )
        .emit(Duration::from_millis(80), ThreadEvent::ToolCall(after))
        .emit(
            Duration::from_millis(120),
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(after_id.clone()).status(ToolStatus::InProgress),
            ),
        )
        .emit(
            Duration::from_millis(180),
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(after_id)
                    .status(ToolStatus::Completed)
                    .content(vec![ToolCallContent::Terminal {
                        exit_code: None,
                        output: "cold: 3.1s  incremental: 0.6s  cached: 0.2s".into(),
                    }]),
            ),
        )
        .stream_message(CHUNK_EVERY, BUILD_TIMES_REPLY, STREAM_SIZES)
}

pub(super) fn benchmark_tour() -> Script {
    Script::new().stream_message(CHUNK_EVERY, BENCHMARK_TOUR_REPLY, STREAM_SIZES)
}

pub(super) fn edge_cases() -> Script {
    Script::new().stream_message(Duration::ZERO, EDGE_CASES_REPLY, &[64])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripted::ScriptStep;

    fn full_text(script: &Script) -> String {
        script
            .steps()
            .iter()
            .filter_map(|step| match step {
                ScriptStep::Emit {
                    event: ThreadEvent::MessageChunk { text },
                    ..
                } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn compare_build_times_runs_two_tools_and_emits_chart() {
        let script = compare_build_times();
        let tools = script
            .steps()
            .iter()
            .filter(|step| {
                matches!(
                    step,
                    ScriptStep::Emit {
                        event: ThreadEvent::ToolCall(_),
                        ..
                    }
                )
            })
            .count();
        assert_eq!(tools, 2);
        let text = full_text(&script);
        assert!(text.contains("```chart"));
        assert!(text.contains("8.4"));
        assert!(text.contains("1.2"));
        assert!(text.contains("0.4"));
    }

    #[test]
    fn benchmark_tour_includes_all_four_charts_and_streams_in_small_chunks() {
        let script = benchmark_tour();
        let chunks = script
            .steps()
            .iter()
            .filter(|step| {
                matches!(
                    step,
                    ScriptStep::Emit {
                        event: ThreadEvent::MessageChunk { .. },
                        ..
                    }
                )
            })
            .count();
        assert!(chunks > 100);
        let text = full_text(&script);
        assert_eq!(text.matches("```chart").count(), 4);
        assert!(text.contains("\"stats\""));
        assert!(text.contains("\"line\""));
        assert!(text.contains("\"stacked\":true"));
        assert!(text.contains("\"donut\""));
    }

    #[test]
    fn edge_cases_includes_seven_hard_charts_and_three_invalid_blocks() {
        let text = full_text(&edge_cases());
        assert_eq!(text.matches("```chart").count(), 10);
        assert!(text.contains("48500"));
        assert!(text.contains("مرحبا بالعالم"));
        assert!(text.contains("🚀"));
        assert!(text.contains("\"treemap\""));
    }
}
