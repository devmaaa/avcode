use super::*;

#[test]
fn large_openings_drop_the_far_page_before_the_entry_limit() {
    let opening = |seq| ThreadLogPage {
        entries: vec![ThreadLogEntry {
            seq: Seq(seq),
            time_ms: seq,
            event: ThreadEvent::UserMessage {
                // Control characters expand to six bytes in the log encoding.
                text: "\u{1}".repeat(avcode_events::MAX_PROMPT_BYTES),
            },
        }],
        ..ThreadLogPage::default()
    };
    let mut window = HistoryWindow::default();
    window.add(opening(2), false);
    window.add(opening(3), false);
    assert!(!window.over_budget());
    let two_pages = window.size();
    window.add(opening(1), true);
    assert!(window.over_budget());
    window.trim(true);
    assert_eq!(window.size(), two_pages);
    assert_eq!(
        (window.first(), window.last()),
        (Some(Seq(1)), Some(Seq(2)))
    );
    window.add(opening(3), false);
    window.trim(false);
    assert_eq!(window.size(), two_pages);
    assert_eq!(
        (window.first(), window.last()),
        (Some(Seq(2)), Some(Seq(3)))
    );
}

#[test]
fn an_older_page_can_still_draw_a_retracted_answer() {
    use crate::thread::Item;
    use avcode_events::ThreadId;
    let mut all = HistoryWindow::default();
    let entries: Vec<ThreadLogEntry> = (1..=385)
        .map(|seq| {
            let event = match seq {
                1 => ThreadEvent::UserMessage {
                    text: "Prepared prompt".into(),
                },
                2 => ThreadEvent::MessageItem { id: "a".into() },
                3 => ThreadEvent::MessageChunk {
                    text: "retracted prepared answer".into(),
                },
                385 => ThreadEvent::AnswerRetracted { id: "a".into() },
                _ => ThreadEvent::MessageItem {
                    id: format!("filler-{seq}"),
                },
            };
            ThreadLogEntry {
                seq: Seq(seq),
                time_ms: seq,
                event,
            }
        })
        .collect();
    let make = |entries: &[ThreadLogEntry]| ThreadLogPage {
        entries: entries.to_vec(),
        turn_started_before: (entries[0].seq != Seq(1)).then_some(Seq(1)),
        turn_open_after: Some(Seq(1)),
        ..ThreadLogPage::default()
    };
    let full = |window: &HistoryWindow| {
        let mut thread = Thread::new(ThreadId::new("history-recheck"));
        window.project(&mut thread);
        thread.items().iter().any(|item| matches!(item, Item::Message { text } if text.contains("retracted prepared answer")))
    };
    for page in entries.chunks(128) {
        all.add(make(page), false);
    }
    assert!(!full(&all), "full replay excludes the retracted answer");
    let mut newer = all.clone();
    newer.trim(false);
    assert!(!full(&newer));
    all.trim(true);
    // ADR 0017 step 5 replaces this reduction with the committed projected item.
    assert!(
        full(&all),
        "today the older page still draws the retracted answer"
    );
}
