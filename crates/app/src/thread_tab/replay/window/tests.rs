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
