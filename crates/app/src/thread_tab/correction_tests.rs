//! A correction delivered in many entries is reflowed and counted for Find
//! once per batch, on the real reducer and the tab's settling step.

use avcode_events::{DriverSpec, Seq, ThreadEvent, ThreadId, ThreadInfo, ThreadLogEntry};

use super::ThreadTab;
use crate::thread::Item;

fn entry(seq: u64, event: ThreadEvent) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(seq),
        time_ms: 0,
        event,
    }
}

#[test]
fn a_correction_in_many_entries_reflows_and_reindexes_once() {
    let mut tab = ThreadTab::new(
        ThreadInfo {
            id: ThreadId::new("corrected"),
            parent: None,
            driver: DriverSpec::Scripted {
                script: "reply".into(),
            },
        },
        false,
    );
    tab.conversation
        .search
        .set_query("more".into(), &tab.copy.borrow());
    let opening = [
        ThreadEvent::UserMessage { text: "Go".into() },
        ThreadEvent::MessageItem { id: "a".into() },
        ThreadEvent::MessageChunk {
            text: "```\nfirst draft\n".into(),
        },
        ThreadEvent::MessageItem { id: "b".into() },
        ThreadEvent::MessageChunk {
            text: "still in the fence\n```\n".into(),
        },
    ];
    let mut seq = 0;
    for event in opening {
        seq += 1;
        tab.apply_live(&entry(seq, event), |_| {});
    }
    tab.flush_streamed_search();
    let reflows = tab.copy.borrow().answers.reflows;
    let updates = tab.conversation.search.updates;
    // The corrected head, then twenty continuations of it.
    let correction = std::iter::once(ThreadEvent::MessageCorrected {
        id: "a".into(),
        text: "```\nmore ".into(),
        continued: false,
    })
    .chain((0..20).map(|_| ThreadEvent::MessageCorrected {
        id: "a".into(),
        text: "more ".into(),
        continued: true,
    }));
    for event in correction {
        seq += 1;
        tab.apply_live(&entry(seq, event), |_| {});
    }
    tab.flush_streamed_search();
    let copy = tab.copy.borrow();
    assert!(
        matches!(&copy.items()[1], Item::Message { text } if text.matches("more").count() == 21)
    );
    assert_eq!(copy.answers.reflows - reflows, 1);
    // The head and the continuation it reflowed, each counted once.
    assert_eq!(tab.conversation.search.updates - updates, 2);
    assert!(tab.conversation.search.count().ends_with(" of 21"));
}

/// A native subagent's answer whose head opened a fence continued on a
/// second row; the corrected head removes the fence. The tab's settling
/// step reflows that timeline too: the continuation no longer draws inside
/// the old fence and Copy answer no longer joins it to the head.
#[test]
fn a_corrected_native_head_reflows_its_continuation() {
    use avcode_events::NativeSubagentItem;
    let mut tab = ThreadTab::new(
        ThreadInfo {
            id: ThreadId::new("native-corrected"),
            parent: None,
            driver: DriverSpec::Scripted {
                script: "reply".into(),
            },
        },
        false,
    );
    let native = |item| ThreadEvent::NativeSubagentEntry {
        id: "helper".into(),
        item,
        owning_turn_start: None,
    };
    let events = [
        ThreadEvent::UserMessage { text: "Go".into() },
        native(NativeSubagentItem::MessageItem { id: "a".into() }),
        native(NativeSubagentItem::MessageChunk {
            text: "```\nfirst draft\n".into(),
        }),
        native(NativeSubagentItem::MessageItem { id: "b".into() }),
        native(NativeSubagentItem::MessageChunk {
            text: "still in the fence\n```\n".into(),
        }),
        native(NativeSubagentItem::MessageCorrected {
            id: "a".into(),
            text: "Plain prose.\n".into(),
            continued: false,
        }),
    ];
    for (seq, event) in (1..).zip(events) {
        tab.apply_live(&entry(seq, event), |_| {});
    }
    tab.flush_streamed_search();
    let copy = tab.copy.borrow();
    let timeline = &copy.native.get("helper").expect("native timeline").timeline;
    assert_eq!(
        timeline.items(),
        [
            Item::Message {
                text: "Plain prose.\n".into()
            },
            Item::Message {
                text: "still in the fence\n```\n".into()
            }
        ]
    );
    assert!(!timeline.answers.is_continuation(1));
    assert_eq!(timeline.answers.display_parts(1, "x"), ("", "x"));
    assert_eq!(
        timeline.answers.text(0, timeline.items()).as_deref(),
        Some("Plain prose.\n")
    );
    let slot = copy.native.slot("helper").expect("native slot");
    assert!(tab.dirty.contains(&slot));
}
