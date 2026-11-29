//! The built-in "markdown-tour" script: an answer worth looking at while the
//! interface is built. It streams markdown with headings, a list, bold text and
//! two fenced code blocks in small chunks that cut the markup at awkward
//! places, and runs one tool call from pending through in progress to
//! completed.

use std::time::Duration;

use avcode_events::{
    Location, ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind,
    ToolStatus, Usage,
};

use super::Script;

const CHUNK_EVERY: Duration = Duration::from_millis(30);

/// Chunk sizes in characters, used in turn. Uneven on purpose.
const SIZES: &[usize] = &[4, 9, 2, 13, 6, 1, 8, 3, 11, 5];

const THOUGHT: &str = "The person wants to see how a streamed answer looks. \
I will read the entry point first, then explain it with a list and two code blocks.";

// `¦` marks a forced cut. They sit inside `**`, inside a code fence's backticks
// and in the middle of a fence's language tag, so the interface always sees
// half-written markup.
const BEFORE_TOOL: &str = "# A tour of the engine boundary\n\n\
Let me look at the entry point before I explain ¦anything.\n";

const AFTER_TOOL: &str = "\n## What happens on a prompt\n\n\
The app never changes a thread itself. It sends a command, and *everything* \
on screen is a replay of thread events:\n\n\
1. The app sends a **Send¦Prompt** command.\n\
2. The engine task routes it by **thread id** to the thread task.\n\
3. The thread task numbers each event, appends it to the **thread ¦log**, \
and only then publishes it.\n\
4. The app applies the event to its own copy of the thread and redraws.\n\n\
## Sending a command\n\n\
`¦``rust\n\
let (engine, mut events) = avcode_engine::start(EngineConfig::default())?;\n\
engine.send(Command::SendPrompt {\n    thread: id.clone(),\n    text: \"hello\".into(),\n});\n\
while let Some(batch) = events.recv_batch().await {\n    \
for event in batch {\n        apply(event);\n    }\n}\n\
`¦`¦`\n\n\
## Watching it from a terminal\n\n\
The same stream can be printed as JSON lines:\n\n\
```s¦h\n\
cargo run -p avcode-engine --example headless\n\
`¦``\n\n\
That is the whole loop. *¦*Commands go down, engine events come ¦up**, \
and nothing that crosses the boundary could not cross a socket.\n";

pub(super) fn script() -> Script {
    let tool = ToolCallId::new("tour-read-1");
    let read = ToolCall {
        locations: vec![Location {
            path: "crates/app/src/main.rs".into(),
            line: Some(1),
        }],
        raw_input: Some(r#"{"path":"crates/app/src/main.rs"}"#.into()),
        ..ToolCall::new(tool.clone(), "Read crates/app/src/main.rs", ToolKind::Read)
    };

    Script::new()
        .stream_thought(CHUNK_EVERY, THOUGHT, SIZES)
        .stream_message(CHUNK_EVERY, BEFORE_TOOL, SIZES)
        .emit(Duration::from_millis(200), ThreadEvent::ToolCall(read))
        .emit(
            Duration::from_millis(500),
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(tool.clone()).status(ToolStatus::InProgress),
            ),
        )
        .emit(
            Duration::from_millis(800),
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(tool)
                    .status(ToolStatus::Completed)
                    .content(vec![ToolCallContent::Text {
                        text: "fn main() {\n    avcode::run();\n}".into(),
                    }]),
            ),
        )
        .stream_message(CHUNK_EVERY, AFTER_TOOL, SIZES)
        .emit(
            CHUNK_EVERY,
            ThreadEvent::Usage(Usage {
                input_tokens: Some(1_204),
                output_tokens: Some(386),
                context_used: Some(1_590),
                context_size: Some(200_000),
            }),
        )
}

#[cfg(test)]
mod tests {
    use super::super::ScriptStep;
    use super::*;

    fn message_chunks(script: &Script) -> Vec<String> {
        script
            .steps()
            .iter()
            .filter_map(|step| match step {
                ScriptStep::Emit {
                    event: ThreadEvent::MessageChunk { text },
                    ..
                } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_message_is_the_whole_text() {
        let text: String = message_chunks(&script()).concat();
        assert_eq!(text, format!("{BEFORE_TOOL}{AFTER_TOOL}").replace('¦', ""));
        assert!(text.starts_with("# "));
        assert!(text.contains("\n## "));
        assert!(text.contains("\n1. "));
        assert!(text.contains("**thread id**"));
        assert_eq!(text.matches("```").count(), 4, "two fenced code blocks");
    }

    #[test]
    fn chunks_cut_the_markup_at_awkward_places() {
        let chunks = message_chunks(&script());
        let text = chunks.concat();
        let boundaries: Vec<usize> = chunks
            .iter()
            .scan(0, |end, chunk| {
                *end += chunk.len();
                Some(*end)
            })
            .collect();
        // Whether a chunk ends exactly `offset` bytes into the first `needle`.
        let cut_at = |needle: &str, offset: usize| {
            let start = text.find(needle).expect("needle is in the text");
            boundaries.contains(&(start + offset))
        };
        assert!(cut_at("*Commands", 0), "a cut between the two `*` of `**`");
        assert!(cut_at("**SendPrompt**", 6), "a cut inside bold text");
        assert!(cut_at("```rust", 1), "a cut inside an opening fence");
        assert!(cut_at("```\n\n## Watching", 1), "a cut inside a closing fence");
        assert!(cut_at("```sh", 4), "a cut inside a fence's language tag");
    }

    #[test]
    fn the_tool_call_goes_from_pending_to_completed() {
        let statuses: Vec<ToolStatus> = script()
            .steps()
            .iter()
            .filter_map(|step| match step {
                ScriptStep::Emit {
                    event: ThreadEvent::ToolCall(call),
                    ..
                } => Some(call.status),
                ScriptStep::Emit {
                    event: ThreadEvent::ToolCallUpdate(update),
                    ..
                } => update.status,
                _ => None,
            })
            .collect();
        assert_eq!(
            statuses,
            [ToolStatus::Pending, ToolStatus::InProgress, ToolStatus::Completed]
        );
    }
}
