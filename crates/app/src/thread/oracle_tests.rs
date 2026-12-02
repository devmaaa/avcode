//! The single oracle: a thread applied entry by entry (as the live view
//! does), the same thread settled in random batches, and the thread Copy
//! reads back from saved pages must agree at every settle point, in what
//! they hold, how each answer row is drawn and what Copy writes.

mod generator;

use avcode_engine::ThreadLog;
use avcode_events::{NativeSubagentItem, ReplayGap, ToolKind};

use super::saved_pages::SavedLog;
use super::*;
use generator::{Rng, generated, permission_options};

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

/// The first difference in what two copies of a thread hold or draw.
fn difference(live: &Thread, replayed: &Thread) -> Option<String> {
    if live.items() != replayed.items() {
        return Some(format!(
            "items\n live {:?}\n replay {:?}",
            live.items(),
            replayed.items()
        ));
    }
    if live.item_openings != replayed.item_openings {
        return Some("openings".into());
    }
    if live.timeline.rows() != replayed.timeline.rows() {
        return Some(format!(
            "order live {:?} replay {:?}",
            live.timeline.rows(),
            replayed.timeline.rows()
        ));
    }
    for (index, item) in live.items().iter().enumerate() {
        if let Item::Message { text } = item {
            let drawn = live.answers.display_parts(index, text);
            let replay = replayed.answers.display_parts(index, text);
            if drawn != replay {
                return Some(format!("row {index}: live {drawn:?} replay {replay:?}"));
            }
            if live.answers.is_continuation(index) != replayed.answers.is_continuation(index) {
                return Some(format!("continuation {index}"));
            }
        }
    }
    if live.native.order() != replayed.native.order() {
        return Some("native order".into());
    }
    live.native.order().iter().find_map(|id| {
        let (Some(live), Some(replayed)) = (live.native.get(id), replayed.native.get(id)) else {
            return Some(format!("native {id} is missing"));
        };
        difference(&live.timeline, &replayed.timeline)
            .map(|problem| format!("native {id}: {problem}"))
    })
}

/// The thread read back from the saved log. A missing range after the
/// newest saved entry cannot be read as a page, so that one prefix is
/// replayed directly, with the open turn still taken from the newest page.
fn read_back(saved: &SavedLog, seen: &[&ThreadLogEntry], gaps: &[ReplayGap]) -> Thread {
    let ends_in_gap = gaps
        .last()
        .is_some_and(|gap| seen.last().is_none_or(|entry| entry.seq < gap.first));
    if !ends_in_gap {
        return saved.copied(64);
    }
    let mut replayed = Thread::new(ThreadId::new("saved"));
    replay::replay_records(
        &mut replayed,
        replay::records(seen.iter().copied(), gaps.iter().copied()),
        None,
        saved.open_turn(),
    );
    replayed
}

/// Returns the first disagreement as (prefix length, detail).
fn check(entries: &[ThreadLogEntry], batches: u64) -> Option<(usize, String)> {
    let mut rng = Rng(batches);
    let mut batched = Thread::new(ThreadId::new("oracle"));
    let mut per_entry = Thread::new(ThreadId::new("oracle"));
    let mut saved = SavedLog::default();
    let mut seen = Vec::new();
    let mut gaps = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if matches!(entry.event, ThreadEvent::Unknown) && index % 3 == 0 {
            let gap = ReplayGap {
                first: entry.seq,
                last: entry.seq,
            };
            assert!(batched.apply_gap(gap));
            assert!(per_entry.apply_gap(gap));
            gaps.push(gap);
        } else {
            batched.apply(entry);
            per_entry.apply(entry);
            saved.append(entry).expect("an in-memory log appends");
            seen.push(entry);
        }
        per_entry.take_changed_text();
        // Settle the batched copy at random points, and always at the end.
        if rng.below(4) != 0 && index + 1 != entries.len() {
            continue;
        }
        batched.take_changed_text();
        let replayed = read_back(&saved, &seen, &gaps);
        let found = difference(&per_entry, &replayed)
            .map(|problem| format!("per-entry vs replay: {problem}"))
            .or_else(|| {
                difference(&batched, &replayed)
                    .map(|problem| format!("batched vs replay: {problem}"))
            })
            .or_else(|| {
                let live = crate::thread_markdown::thread("P", &per_entry);
                let copied = crate::thread_markdown::thread("P", &replayed);
                (live != copied).then(|| format!("copy\n live {live:?}\n copied {copied:?}"))
            });
        if let Some(problem) = found {
            return Some((index + 1, problem));
        }
    }
    None
}

fn length(seed: u64) -> usize {
    12 + (seed as usize * 7919) % 160
}

fn wide_oracle(logs: u64) {
    let failures: Vec<_> = (0..logs)
        .filter_map(|seed| {
            check(&generated(seed, length(seed)), seed ^ 0x55)
                .map(|(prefix, problem)| (seed, prefix, problem))
        })
        .collect();
    if let Some((seed, prefix, problem)) = failures.iter().min_by_key(|(_, prefix, _)| *prefix) {
        let shown: Vec<_> = generated(*seed, length(*seed))[..*prefix]
            .iter()
            .map(|entry| format!("{} {:?}", entry.seq, entry.event))
            .collect();
        panic!(
            "{} of {logs} logs disagree; shortest: seed {seed} at {prefix}: {problem}\n{}",
            failures.len(),
            shown.join("\n")
        );
    }
}

#[test]
fn oracle_live_batched_and_saved_pages_agree_on_generated_logs() {
    wide_oracle(4_000);
}

#[test]
#[ignore = "the full generated set; run with --ignored"]
fn oracle_live_batched_and_saved_pages_agree_on_the_full_set() {
    wide_oracle(40_000);
}

/// Copy as the app makes it, while the turn is still running: a waiting
/// request stays waiting and a prompt without a reply stays running.
#[test]
fn oracle_copy_of_a_running_turn_states_no_outcome() {
    let entries = log([
        ThreadEvent::UserMessage {
            text: "Review".into(),
        },
        ThreadEvent::ToolCall(ToolCall::new(
            ToolCallId::new("t"),
            "Edit file",
            ToolKind::Edit,
        )),
        ThreadEvent::PermissionRequest {
            id: PermissionId::new("p"),
            tool_call: ToolCallId::new("t"),
            options: permission_options(),
            grant: None,
            subagent: None,
            target: None,
        },
    ]);
    for end in [1, entries.len()] {
        let mut live = Thread::new(ThreadId::new("saved"));
        let mut saved = SavedLog::default();
        for entry in &entries[..end] {
            live.apply(entry);
            saved.append(entry).expect("an in-memory log appends");
        }
        live.take_changed_text();
        let copied = saved.copied(512);
        assert!(copied.turn_running(), "the copy ended a running turn");
        let copy = crate::thread_markdown::thread("P", &copied);
        assert_eq!(crate::thread_markdown::thread("P", &live), copy);
        assert!(!copy.contains("Turn completed"), "{copy}");
        assert!(!copy.contains("Request cancelled"), "{copy}");
    }
}

/// A native answer row created empty before the root turn ends and filled
/// after the timeline settled is drawn one way, live and in replay, with or
/// without an earlier correction pending in the replayed batch.
#[test]
fn oracle_native_late_chunk_after_settle_is_drawn_one_way() {
    let native = |item| ThreadEvent::NativeSubagentEntry {
        id: "n".into(),
        item,
        owning_turn_start: None,
    };
    let fence = || NativeSubagentItem::MessageChunk {
        text: "```js\n".into(),
    };
    let mut events = vec![
        ThreadEvent::UserMessage { text: "Go".into() },
        native(NativeSubagentItem::MessageItem { id: "a".into() }),
        native(fence()),
        native(NativeSubagentItem::ToolCall(ToolCall::new(
            ToolCallId::new("nt"),
            "Native tool",
            ToolKind::Read,
        ))),
        native(NativeSubagentItem::MessageChunk {
            text: String::new(),
        }),
        ThreadEvent::TurnEnd {
            reason: StopReason::Completed,
            failure: None,
            detail: None,
            stop_origin: None,
        },
        native(NativeSubagentItem::MessageChunk {
            text: "code line\n".into(),
        }),
    ];
    for corrected in [false, true] {
        if corrected {
            events.insert(
                3,
                native(NativeSubagentItem::MessageCorrected {
                    id: "a".into(),
                    text: "```js\n".into(),
                    continued: false,
                }),
            );
        }
        let entries = log(events.clone());
        let mut live = Thread::new(ThreadId::new("oracle"));
        for entry in &entries {
            live.apply(entry);
            live.take_changed_text();
        }
        let mut replayed = Thread::new(ThreadId::new("oracle"));
        replay::replay_records(
            &mut replayed,
            replay::records(entries.iter(), std::iter::empty()),
            None,
            None,
        );
        assert_eq!(difference(&live, &replayed), None, "corrected: {corrected}");
        assert_eq!(check(&entries, 1), None, "corrected: {corrected}");
    }
}

/// The generated logs reach the seams the oracle is meant to cover: valid
/// question requests and resolutions, sparse root tool updates, and native
/// entries owned by a turn that already ended.
#[test]
fn oracle_generator_reaches_every_seam() {
    let (mut asked, mut resolved, mut updated, mut earlier_owner) = (0, 0, 0, 0);
    for seed in 0..200 {
        let mut latest_turn = Seq::FIRST;
        for entry in generated(seed, length(seed)) {
            match &entry.event {
                event if event.opens_turn() => latest_turn = entry.seq,
                ThreadEvent::QuestionRequested { .. } => asked += 1,
                ThreadEvent::QuestionResolved { .. } => resolved += 1,
                ThreadEvent::ToolCallUpdate(_) => updated += 1,
                ThreadEvent::NativeSubagentEntry {
                    owning_turn_start: Some(owner),
                    ..
                } if *owner < latest_turn => earlier_owner += 1,
                _ => {}
            }
        }
    }
    assert!(
        asked > 100 && resolved > 50 && updated > 100 && earlier_owner > 100,
        "asked {asked}, resolved {resolved}, updated {updated}, earlier owner {earlier_owner}"
    );
}
