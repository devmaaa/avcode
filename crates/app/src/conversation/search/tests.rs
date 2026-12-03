use avcode_events::{Seq, ThreadEvent, ThreadId, ThreadLogEntry};

use super::*;

fn thread(events: impl IntoIterator<Item = ThreadEvent>) -> Thread {
    let mut thread = Thread::new(ThreadId::new("find"));
    for (seq, event) in (1..).zip(events) {
        thread.apply(&ThreadLogEntry {
            seq: Seq(seq),
            time_ms: 0,
            event,
        });
    }
    thread
}

fn prompt(text: &str) -> ThreadEvent {
    ThreadEvent::UserMessage { text: text.into() }
}

fn reply(text: &str) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

fn open() -> Search {
    Search {
        open: true,
        ..Search::default()
    }
}

#[test]
fn tool_find_reads_the_revealable_text() {
    use avcode_events::{Diff, ToolCall, ToolCallId, ToolKind};

    let mut call = ToolCall::new(ToolCallId::new("reader"), "Inspect", ToolKind::Read);
    call.progress = Some("progress-word".into());
    call.raw_input = Some(r#"{"path":"raw-word"}"#.into());
    call.content = vec![
        ToolCallContent::Text {
            text: "[the label](https://example.invalid/hidden-word) and `code-word`".into(),
        },
        ToolCallContent::Terminal {
            output: "retired-word\r\x1b[2Kterminal-word".into(),
            exit_code: Some(0),
        },
        ToolCallContent::Diff(Diff {
            path: "file.txt".into(),
            old_text: Some("old-word".into()),
            new_text: format!("visible-word {} clipped-word", "x".repeat(2048)),
            operation: None,
            unified_patch: None,
        }),
    ];
    let copy = thread([prompt("Go"), ThreadEvent::ToolCall(call)]);
    let mut find = open();
    for term in ["hidden-word", "retired-word", "clipped-word"] {
        find.set_query(term.into(), &copy);
        assert_eq!(find.count(), "No matches", "{term}");
    }
    for term in [
        "the label",
        "code-word",
        "raw-word",
        "progress-word",
        "terminal-word",
        "old-word",
        "visible-word",
    ] {
        find.set_query(term.into(), &copy);
        assert_eq!(find.count(), "1 of 1", "{term}");
        assert_eq!(find.current_item(), Some(1));
    }
}

#[test]
fn search_batches_streamed_chunks_and_finds_a_match_across_chunk_boundaries() {
    let mut search = Search::default();
    let mut copy = thread([prompt("Go"), reply("Log")]);
    search.set_query("replayed".into(), &copy);
    for _ in 0..20 {
        search.defer_streamed(1);
    }
    assert_eq!(search.streamed.len(), 1);
    assert_eq!(search.count(), "No matches");
    copy.apply(&ThreadLogEntry {
        seq: Seq(3),
        time_ms: 0,
        event: reply(" replayed"),
    });
    search.flush_streamed(&copy);
    assert_eq!(search.count(), "1 of 1");
    assert!(search.streamed.is_empty());
}

#[test]
fn stepping_wraps_and_finds_the_result_by_item_part_and_ordinal() {
    let copy = thread([prompt("Replay replay"), reply("Replayer")]);
    let mut find = open();
    find.set_query(" replay ".into(), &copy);
    assert_eq!(find.count(), "3 of 3");
    assert_eq!(find.current_item(), Some(1));
    find.step(false);
    assert_eq!(
        find.current_occurrence(),
        Some(Occurrence {
            item: 0,
            part: 0,
            ordinal: 0,
            query: "replay".into(),
        })
    );
    find.step(false);
    assert_eq!(find.current_occurrence().map(|hit| hit.ordinal), Some(1));
}

/// Find counts what the message draws, from the same parse as the view:
/// a link destination with balanced parentheses is not drawn, and a
/// double-backtick span draws the comment it holds.
#[test]
fn find_counts_only_what_the_message_draws() {
    let copy = thread([
        prompt("Go"),
        reply("[label](https://example.test/(part)needle) and ``<!-- needle -->``"),
    ]);
    let mut find = open();
    find.set_query("needle".into(), &copy);
    assert_eq!(find.count(), "1 of 1");
}

#[test]
fn the_index_keeps_one_entry_per_matching_item_however_many_matches() {
    let text = "a".repeat(1024 * 1024);
    let copy = thread([prompt("Go"), reply(&text), prompt("b")]);
    let mut find = open();
    find.set_query("a".into(), &copy);
    assert_eq!(find.rows.len(), 1);
    let total = 1024 * 1024;
    assert_eq!(find.count(), format!("{total} of {total}"));
}

/// Next on an 8 MiB message reads no text: the result is found from the
/// counts kept per part, and the view looks in one drawn part only.
#[test]
fn next_on_a_long_message_reads_no_text() {
    let line = format!("{}\n", "a".repeat(127));
    let text = line.repeat(8 * 1024 * 1024 / line.len());
    let copy = thread([prompt("Go"), reply(&text)]);
    let mut find = open();
    find.set_query("a".into(), &copy);
    let counted = find.read();
    assert!(counted >= text.len() / 2, "{counted}");
    find.step(false);
    let mut seen = Vec::new();
    for _ in 0..1_000 {
        find.step(true);
        seen.push(find.current_occurrence());
    }
    assert_eq!(find.read(), counted, "a step read text again");
    let last = seen.first().cloned().flatten().expect("a result");
    // Stepping back from the first result wraps to the very last one.
    assert_eq!(last.item, 1);
    let parts = find.rows[0].parts.len();
    assert!(parts > 300, "{parts}");
    assert_eq!(last.part, parts - 1);
    assert_eq!(last.ordinal, find.rows[0].parts[parts - 1] - 1);
}

#[test]
fn a_streaming_message_is_counted_from_its_changed_part() {
    let line = "needle in a line of prose\n";
    let mut copy = thread([prompt("Go"), reply(&line.repeat(4_000))]);
    let mut find = open();
    find.set_query("needle".into(), &copy);
    let read = find.read();
    for seq in 3..23 {
        copy.apply(&ThreadLogEntry {
            seq: Seq(seq),
            time_ms: 0,
            event: reply(line),
        });
        find.defer_streamed(1);
        find.flush_streamed(&copy);
    }
    assert!(find.count().ends_with(" of 4020"), "{}", find.count());
    // Each flush read the last part again, never the whole message.
    assert!(
        find.read() - read < 20 * 30 * 1024,
        "{}",
        find.read() - read
    );
}

/// A new query counts again from what each message draws, kept from the
/// last one: typing reads no message again.
#[test]
fn a_new_query_reads_no_message_again() {
    let copy = thread([
        prompt("A needle in a prompt"),
        reply("And a needle in reply"),
    ]);
    let mut find = open();
    find.set_query("needle".into(), &copy);
    let read = find.read();
    find.set_query("needl".into(), &copy);
    find.set_query("a needle".into(), &copy);
    assert_eq!(find.count(), "2 of 2");
    // Counting a new query reads the kept drawn text, not the messages.
    let parsed: usize = find.drawn.values().map(|drawn| drawn.parsed).sum();
    assert_eq!(parsed, 2, "read {} then {}", read, find.read());
}
