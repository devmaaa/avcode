use avcode_events::{NativeSubagentItem, ToolKind};

use super::*;

fn log(events: impl IntoIterator<Item = ThreadEvent>) -> Vec<ThreadLogEntry> {
    events
        .into_iter()
        .enumerate()
        .map(|(index, event)| ThreadLogEntry {
            seq: Seq(index as u64 + 1),
            time_ms: index as u64,
            event,
        })
        .collect()
}

fn prompt() -> ThreadEvent {
    ThreadEvent::UserMessage {
        text: "Review".into(),
    }
}

fn announce(id: &str) -> ThreadEvent {
    ThreadEvent::MessageItem { id: id.into() }
}

fn chunk(text: &str) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

fn correction(id: &str, text: &str) -> ThreadEvent {
    ThreadEvent::MessageCorrected {
        id: id.into(),
        text: text.into(),
        continued: false,
    }
}

fn end() -> ThreadEvent {
    ThreadEvent::TurnEnd {
        failure: None,
        stop_origin: None,
        reason: StopReason::Completed,
        detail: None,
    }
}

fn tool(id: &str) -> ThreadEvent {
    ThreadEvent::ToolCall(ToolCall::new(
        ToolCallId::new(id),
        "Inspect",
        ToolKind::Read,
    ))
}

fn new_thread() -> Thread {
    Thread::new(ThreadId::new("projection"))
}

fn apply(entries: &[ThreadLogEntry]) -> Thread {
    let mut thread = new_thread();
    for entry in entries {
        thread.apply(entry);
    }
    thread.take_changed_text();
    thread
}

fn native(event: NativeSubagentItem) -> ThreadEvent {
    ThreadEvent::NativeSubagentEntry {
        id: "native".into(),
        item: event,
        owning_turn_start: Some(Seq::FIRST),
    }
}

fn native_status(status: SubagentStatus) -> ThreadEvent {
    ThreadEvent::Subagent {
        id: "native".into(),
        status,
        title: None,
        parent: None,
        tool_call: None,
    }
}

#[test]
fn projection_reflow_stops_at_an_unreadable_notice() {
    let events = log([
        prompt(),
        announce("first"),
        chunk("```rust\nbefore\n"),
        ThreadEvent::LogEntryUnreadable,
        announce("second"),
        chunk("**after**"),
        correction("first", "```rust\ncorrected\n"),
    ]);
    let mut thread = apply(&events[..6]);
    assert!(!thread.answers.is_continuation(3));
    thread.apply(&events[6]);
    thread.take_changed_text();
    assert!(!thread.answers.is_continuation(3));
}

#[test]
fn projection_empty_segment_preserves_carried_line_state() {
    let entries = log([
        prompt(),
        announce("first"),
        chunk("```text\nopening\n"),
        announce("empty"),
        chunk(""),
        announce("last"),
        chunk("\nnext line"),
    ]);
    let mut thread = apply(&entries);
    let Item::Message { text } = &thread.items()[3] else {
        panic!("missing continuation");
    };
    assert_eq!(
        thread.answers.display_parts(3, text),
        ("```text\n", "\nnext line")
    );
    let mut entries = entries;
    let mut corrected = log([correction("first", "```text\nopening\n")]).remove(0);
    corrected.seq = entries.last().unwrap().seq.next();
    thread.apply(&corrected);
    thread.take_changed_text();
    entries.push(corrected);
    compare_prefixes(&entries, 1);
}

#[test]
fn projection_changed_context_restarts_the_drawn_row() {
    let entries = log([
        prompt(),
        announce("first"),
        chunk("```text\nBefore\n"),
        tool("between"),
        announce("tail"),
        chunk("**tail**"),
        correction("first", "```text\nAfter\n```\n"),
    ]);
    let mut thread = apply(&entries[..6]);
    let revision = thread.text_revision(3);
    assert!(thread.answers.is_continuation(3));
    thread.apply(&entries[6]);
    thread.take_changed_text();
    assert!(!thread.answers.is_continuation(3));
    assert!(thread.text_revision(3) > revision);
}

#[test]
fn projection_copy_and_live_reset_at_retry() {
    let rows = apply(&log([
        prompt(),
        announce("first"),
        chunk("```rust\nbefore\n"),
        ThreadEvent::ModelRefusalRetried {
            retracted: vec!["absent".into()],
            continued: false,
        },
        announce("second"),
        chunk("**after**"),
    ]));
    let copy = crate::thread_markdown::thread("Retry", &rows);
    assert_eq!(
        copy,
        "# Retry\n\n## You\n\nReview\n\n## Harness\n\n```rust\nbefore\n\n\n## Thread history\n\nThe harness withdrew its first answer and tried again.\n\n## Harness\n\n**after**\n\n"
    );
    assert!(!rows.answers.is_continuation(3));
}

#[test]
fn projection_quiet_end_starts_an_implicit_root_scope() {
    let thread = apply(&log([
        prompt(),
        announce("shared"),
        chunk("```rust\nfirst\n"),
        end(),
        correction("shared", "second"),
        chunk(" fragment"),
        ThreadEvent::LogEntryUnreadable,
        correction("shared", "third"),
    ]));
    assert_eq!(
        thread.items(),
        [
            Item::User {
                text: "Review".into()
            },
            Item::Message {
                text: "```rust\nfirst\n".into()
            },
            Item::Message {
                text: "second fragment".into()
            },
            Item::HistoryNotice(replay::HistoryNotice::Unreadable),
            Item::Message {
                text: "third".into()
            },
        ]
    );
    assert!(!thread.answers.is_continuation(2));
}

#[test]
fn projection_native_correction_keeps_its_identity_and_lifecycle_boundary() {
    let thread = apply(&log([
        prompt(),
        announce("shared"),
        chunk("root"),
        native(NativeSubagentItem::MessageItem {
            id: "shared".into(),
        }),
        native(NativeSubagentItem::MessageChunk {
            text: "```rust\nfirst\n".into(),
        }),
        native_status(SubagentStatus::Completed),
        end(),
        prompt(),
        native(NativeSubagentItem::MessageItem { id: "next".into() }),
        native(NativeSubagentItem::MessageChunk {
            text: "**next**".into(),
        }),
        native(NativeSubagentItem::MessageCorrected {
            id: "shared".into(),
            text: "```rust\ncorrected\n".into(),
            continued: false,
        }),
    ]));
    let timeline = &thread.native.get("native").unwrap().timeline;
    assert_eq!(
        thread.items()[1],
        Item::Message {
            text: "root".into()
        }
    );
    assert_eq!(
        timeline.items(),
        [
            Item::Message {
                text: "```rust\ncorrected\n".into()
            },
            Item::Message {
                text: "**next**".into()
            },
        ]
    );
    assert!(!timeline.answers.is_continuation(1));
}

#[test]
fn projection_native_openings_survive_replacements() {
    let thread = apply(&log([
        prompt(),
        native(NativeSubagentItem::MessageItem {
            id: "answer".into(),
        }),
        native(NativeSubagentItem::MessageChunk {
            text: "first".into(),
        }),
        native(NativeSubagentItem::MessageChunk {
            text: " more".into(),
        }),
        native(NativeSubagentItem::MessageCorrected {
            id: "answer".into(),
            text: "second".into(),
            continued: false,
        }),
        native(NativeSubagentItem::ThoughtChunk {
            text: "checking".into(),
        }),
    ]));
    let timeline = &thread.native.get("native").unwrap().timeline;
    assert_eq!(timeline.item_seq(0), Some(Seq(3)));
    assert_eq!(timeline.item_seq(1), Some(Seq(6)));
    assert_eq!(timeline.item_openings, [(Seq(3), 0), (Seq(6), 0)]);
}

#[test]
fn projection_live_matches_replay_at_sampled_prefixes() {
    for seed in [1_u64, 17, 91] {
        let entries = generated_log(seed, 6);
        compare_prefixes(&entries, 1);
    }
    compare_prefixes(&generated_log(17, 224), 101);
}

fn generated_log(mut seed: u64, turns: usize) -> Vec<ThreadLogEntry> {
    let mut events = Vec::new();
    for turn in 0..turns {
        let fence = ["```text", "~~~text"][(seed & 1) as usize];
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let title = format!("Turn {turn} needle");
        events.extend([
            prompt(),
            announce("shared"),
            chunk(&format!("{fence}\n{title}\n")),
            tool(&title),
            announce("middle"),
            chunk("middle\n"),
            native(NativeSubagentItem::MessageItem {
                id: "native-answer".into(),
            }),
            native(NativeSubagentItem::MessageChunk {
                text: format!("{fence}\n{title}\n"),
            }),
            ThreadEvent::NativeWorkContinues {
                ids: vec!["native".into()],
            },
            ThreadEvent::Unknown,
        ]);
        if seed >> 62 == 0 {
            events.push(correction("middle", ""));
        }
        events.extend([
            announce("tail"),
            chunk("**tail**"),
            ThreadEvent::LogEntryUnreadable,
            correction("shared", &format!("{fence}\ncorrected\n")),
            ThreadEvent::ModelRefusalRetried {
                retracted: vec!["middle".into()],
                continued: false,
            },
            announce("retry"),
            chunk("**retried**"),
            ThreadEvent::LogEntryTooLarge {
                original_bytes: 100,
            },
            end(),
            chunk("unframed"),
            native(NativeSubagentItem::MessageCorrected {
                id: "native-answer".into(),
                text: format!("{title} corrected"),
                continued: false,
            }),
        ]);
        if seed >> 62 == 1 {
            events.push(native_status(SubagentStatus::Completed));
        }
    }
    log(events)
}

/// Compares the live thread with the whole replay and with Copy as the app
/// reads it: the open turn and the missing ranges come from saved pages.
fn compare_prefixes(entries: &[ThreadLogEntry], sample: usize) {
    use avcode_engine::ThreadLog;
    use avcode_events::ReplayGap;

    let mut live = new_thread();
    let mut saved = saved_pages::SavedLog::default();
    let mut seen = Vec::new();
    let mut gaps = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let gap = matches!(entry.event, ThreadEvent::Unknown) && index % 3 == 0;
        if gap {
            let gap = ReplayGap {
                first: entry.seq,
                last: entry.seq,
            };
            assert!(live.apply_gap(gap));
            gaps.push(gap);
        } else {
            live.apply(entry);
            saved.append(entry).unwrap();
            seen.push(entry);
        }
        live.take_changed_text();
        if index % sample == 0 || index + 1 == entries.len() {
            let mut replayed = new_thread();
            replay::replay_records(
                &mut replayed,
                replay::records(seen.iter().copied(), gaps.iter().copied()),
                None,
                saved.open_turn(),
            );
            assert_projection(&live, &replayed, entry.seq);
            let copy = crate::thread_markdown::thread("Projection", &live);
            assert_eq!(
                copy,
                crate::thread_markdown::thread("Projection", &replayed),
                "replay at {}",
                entry.seq,
            );
            // A missing range after the newest saved entry is not a page.
            if !gap {
                assert_eq!(
                    copy,
                    crate::thread_markdown::thread("Projection", &saved.copied(7)),
                    "Copy at {}",
                    entry.seq,
                );
            }
        }
    }
}

fn assert_projection(live: &Thread, replayed: &Thread, seq: Seq) {
    assert_eq!(live.items(), replayed.items(), "items at {seq}");
    assert_eq!(
        live.item_openings, replayed.item_openings,
        "openings at {seq}"
    );
    assert_eq!(
        live.timeline.rows(),
        replayed.timeline.rows(),
        "order at {seq}"
    );
    for (index, item) in live.items().iter().enumerate() {
        if let Item::Message { text } = item {
            let (live_opening, live_text) = live.answers.display_parts(index, text);
            let (replay_opening, replay_text) = replayed.answers.display_parts(index, text);
            assert_eq!(
                (live_opening, live_text),
                (replay_opening, replay_text),
                "row {index} at {seq}",
            );
        }
    }
    assert_eq!(
        live.native.order(),
        replayed.native.order(),
        "native order at {seq}"
    );
    for id in live.native.order() {
        assert_projection(
            &live.native.get(id).unwrap().timeline,
            &replayed.native.get(id).unwrap().timeline,
            seq,
        );
    }
}

#[test]
#[ignore = "times an early correction on a prepared long turn"]
#[allow(
    clippy::print_stdout,
    reason = "reports the measurement with --nocapture"
)]
fn projection_measure_early_correction() {
    use std::hint::black_box;
    use std::time::Instant;

    let line = "0123456789abcdef ".repeat(128);
    let entries = log([prompt(), announce("first"), chunk("```text\nfirst\n")]
        .into_iter()
        .chain((0..1000).flat_map(|index| [tool(&index.to_string()), chunk(&line), chunk("\n")])));
    let mut times = (0..21)
        .map(|_| {
            let mut thread = apply(&entries);
            let entry = ThreadLogEntry {
                seq: entries.last().unwrap().seq.next(),
                time_ms: 0,
                event: correction("first", "```text\ncorrected\n"),
            };
            let started = Instant::now();
            thread.apply(black_box(&entry));
            black_box(thread.take_changed_text());
            started.elapsed()
        })
        .collect::<Vec<_>>();
    times.sort_unstable();
    println!(
        "early correction (21 runs): median {:?}; p95 {:?}; max {:?}",
        times[10], times[19], times[20]
    );
}
