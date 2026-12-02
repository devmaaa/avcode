use super::*;

#[test]
fn retry_after_a_save_failure_during_a_turn_allows_a_new_prompt() {
    let mut tab = demo_tab();
    tab.apply_live(&user(1, "First"), |_| {});
    assert!(tab.running());
    tab.save_failed("The turn could not be saved".into());
    assert!(!tab.ready());
    assert!(tab.clear_save_failure());
    assert!(
        tab.prepare_prompt("Try again".into(), Some(RequestId(1)))
            .is_some()
    );
}
use avcode_events::{ReplayGap, RequestId, Seq, ThreadId, ThreadLogPage};

#[test]
fn unrelated_commands_leave_the_pending_send_and_replay_alone() {
    for kind in [
        RejectionKind::PermissionNotWaiting,
        RejectionKind::PermissionModeUnsupported,
        RejectionKind::Storage,
    ] {
        let mut tab = demo_tab();
        tab.notice = Some("Earlier notice".into());
        tab.prepare_page(RequestId(2), PageKind::Newest);
        tab.prepare_prompt("Still sending".into(), Some(RequestId(3)));
        tab.command_rejected(kind);
        assert_eq!(tab.replay, Replay::Waiting);
        assert!(tab.sending());
    }
}

#[test]
fn pending_send_survives_log_publication_and_rejects_a_second_click() {
    let mut tab = demo_tab();
    tab.draft = "  Start  \n".into();
    assert!(
        tab.prepare_prompt(" \n".into(), Some(RequestId(1)))
            .is_none()
    );
    assert!(matches!(
        tab.prepare_prompt(tab.draft.to_string(), Some(RequestId(2))),
        Some(Command::SendPrompt { text, .. }) if text == "  Start  \n"
    ));
    assert!(
        tab.prepare_prompt("Second".into(), Some(RequestId(3)))
            .is_none()
    );
    assert!(tab.apply_live(&user(1, "  Start  \n"), |_| panic!("unexpected command")));
    assert!(tab.sending());
    assert_eq!(tab.draft.as_ref(), "  Start  \n");
    assert!(tab.submission.accept(RequestId(3)).is_none());
    assert_eq!(
        tab.submission.accept(RequestId(2)),
        Some(("  Start  \n".into(), false))
    );
}

#[test]
fn first_prompt_stop_uses_the_thread_when_known_and_keeps_the_draft() {
    let mut tab = demo_tab();
    tab.opening = true;
    tab.submission.start("Opening".into(), Some(RequestId(1)));
    assert!(matches!(
        tab.prepare_stop(RequestId(2)),
        Some(Command::CancelTurn { thread, request: Some(RequestId(2)) }) if thread == tab.info.id
    ));
    assert!(tab.prepare_stop(RequestId(3)).is_none());
    assert_eq!(
        tab.submission.accept(RequestId(1)),
        Some(("Opening".into(), true))
    );
    assert!(tab.stop.accept(RequestId(2)));
    assert!(tab.stopping());
    tab.apply_live(&user(1, "Opening"), |_| {});
    assert!(tab.stopping());
    tab.apply_live(&end(2), |_| {});
    assert!(!tab.stopping());
    assert!(!tab.running());
}

#[test]
fn save_failure_releases_stop_and_waits_for_the_prompt_receipt() {
    let mut tab = demo_tab();
    tab.prepare_prompt("Keep this".into(), Some(RequestId(1)));
    tab.prepare_stop(RequestId(2));
    tab.save_failed("Could not save the turn".into());
    assert!(!tab.stopping());
    assert!(tab.sending());
    assert_eq!(
        tab.submission.reject(RequestId(1)).as_deref(),
        Some("Keep this")
    );
    assert!(tab.ready());
}

#[test]
fn losing_the_engine_releases_work_and_preserves_the_draft() {
    let mut tab = demo_tab();
    tab.draft = "Unsent".into();
    tab.prepare_prompt("Unsent".into(), Some(RequestId(1)));
    tab.prepare_stop(RequestId(2));
    tab.prepare_page(RequestId(3), PageKind::Newest);
    tab.connection_lost();
    assert!(!tab.sending());
    assert!(!tab.can_stop());
    assert_eq!(tab.draft.as_ref(), "Unsent");
    assert_eq!(tab.replay, Replay::Failed);
    assert!(
        tab.prepare_prompt("Unsent".into(), Some(RequestId(4)))
            .is_none()
    );
    assert!(tab.prepare_page(RequestId(5), PageKind::Newest).is_none());
}

#[test]
fn a_page_rejection_only_releases_its_own_request() {
    let mut tab = demo_tab();
    tab.draft = "Keep editing".into();
    assert!(tab.prepare_page(RequestId(1), PageKind::Newest).is_some());
    assert!(tab.prepare_page(RequestId(2), PageKind::Newest).is_none());
    assert!(!tab.reject_page(RequestId(2)));
    assert!(tab.reject_page(RequestId(1)));
    assert_eq!(tab.replay, Replay::Failed);
    assert_eq!(tab.draft.as_ref(), "Keep editing");
    assert!(tab.prepare_page(RequestId(3), PageKind::Newest).is_some());
    assert!(!tab.receive_page(Some(RequestId(1)), page(Vec::new()), |_| {}));
    assert!(tab.receive_page(Some(RequestId(3)), page(Vec::new()), |_| {}));
    assert_eq!(tab.replay, Replay::Ready);
}

#[test]
fn catch_up_starts_at_the_contiguous_prefix_and_matches_cold_replay() {
    let entries = [
        user(1, "Review"),
        entry(
            2,
            ThreadEvent::MessageChunk {
                text: "First".into(),
            },
        ),
        entry(
            3,
            ThreadEvent::MessageChunk {
                text: " and second".into(),
            },
        ),
        entry(
            4,
            ThreadEvent::ThreadModelReported {
                model: "sample-model".into(),
            },
        ),
        end(5),
    ];
    let mut tab = demo_tab();
    tab.draft = "Keep this draft".into();
    tab.apply_live(&entries[0], |_| {});
    tab.history.lagged();
    assert!(!tab.apply_live(&entries[2], |_| {}));
    assert_catch_up(&mut tab, RequestId(1), None);
    tab.receive_page(
        Some(RequestId(1)),
        ThreadLogPage {
            older_before: Some(Seq(4)),
            ..page(entries[3..].to_vec())
        },
        |_| {},
    );
    assert!(tab.history.recover(Some(Seq(1))));
    assert_catch_up(&mut tab, RequestId(2), Some(Seq(4)));
    tab.apply_live(&entries[1], |_| {});
    tab.receive_page(Some(RequestId(2)), page(entries[1..3].to_vec()), |_| {});
    assert!(!tab.apply_live(&entries[4], |_| {}));
    assert_eq!(tab.draft.as_ref(), "Keep this draft");

    let mut cold = Thread::new(tab.info.id.clone());
    for entry in &entries {
        cold.apply(entry);
    }
    let copy = tab.copy.borrow();
    assert_eq!(copy.items(), cold.items());
    assert_eq!(copy.timeline.rows(), cold.timeline.rows());
    assert_eq!(copy.timeline.elapsed, cold.timeline.elapsed);
    assert_eq!(copy.model(), cold.model());
    assert_eq!(copy.turn_running(), cold.turn_running());
    assert_eq!(copy.last_seq(), cold.last_seq());
    assert!(!tab.history.recover(copy.last_seq()));
}

fn assert_catch_up(tab: &mut ThreadTab, id: RequestId, cursor: Option<Seq>) {
    assert!(matches!(
        tab.prepare_page(id, PageKind::CatchUp),
        Some(Command::ReplayThread {
            after: Some(Seq(1)),
            page: Some(after),
            ..
        }) if after.before == cursor
    ));
}

#[test]
fn newest_page_marks_a_cut_turn_and_older_pages_restore_the_opening() {
    use crate::thread::{Item, replay::HistoryNotice};

    let mut tab = demo_tab();
    tab.prepare_page(RequestId(1), PageKind::Newest);
    let last = entry(4, ThreadEvent::LogEntryUnreadable);
    tab.receive_page(
        Some(RequestId(1)),
        ThreadLogPage {
            older_before: Some(Seq(4)),
            turn_started_before: Some(Seq(1)),
            turn_open_after: Some(Seq(1)),
            ..page(vec![last])
        },
        |_| {},
    );
    assert!(tab.running());
    assert!(matches!(
        tab.copy.borrow().items(),
        [
            Item::HistoryNotice(HistoryNotice::Continued),
            Item::HistoryNotice(HistoryNotice::Unreadable)
        ]
    ));
    assert_eq!(tab.copy.borrow().last_seq(), Some(Seq(4)));
    assert!(matches!(
        tab.prepare_page(RequestId(2), PageKind::Older),
        Some(Command::ReplayThread { page: Some(page), after: None, .. }) if page.before == Some(Seq(4))
    ));
    tab.receive_page(
        Some(RequestId(2)),
        ThreadLogPage {
            gaps: vec![ReplayGap {
                first: Seq(2),
                last: Seq(2),
            }],
            turn_open_after: Some(Seq(1)),
            ..page(vec![
                user(1, "Beginning"),
                entry(
                    3,
                    ThreadEvent::LogEntryTooLarge {
                        original_bytes: 400_000,
                    },
                ),
            ])
        },
        |_| {},
    );
    assert!(!tab.history.has_older());
    assert!(tab.running());
    assert!(matches!(
        tab.copy.borrow().items(),
        [
            Item::User { .. },
            Item::HistoryNotice(HistoryNotice::Unreadable),
            Item::HistoryNotice(HistoryNotice::Oversized(400_000)),
            Item::HistoryNotice(HistoryNotice::Unreadable)
        ]
    ));
    tab.apply_live(&end(5), |_| {});
    assert!(!tab.running());
}

#[test]
fn a_model_report_replaces_the_last_model_without_adding_a_row() {
    let mut tab = demo_tab();
    assert!(tab.copy.borrow().model().is_none());
    for (seq, name) in [(1, "first-model"), (2, "new-model")] {
        tab.apply_live(
            &entry(seq, ThreadEvent::ThreadModelReported { model: name.into() }),
            |_| {},
        );
        assert_eq!(tab.copy.borrow().model(), Some(name));
        assert!(tab.copy.borrow().items().is_empty());
    }
}

fn page(entries: Vec<ThreadLogEntry>) -> ThreadLogPage {
    ThreadLogPage {
        entries,
        older_before: None,
        turn_started_before: None,
        turn_open_after: None,
        gaps: Vec::new(),
    }
}

fn end(seq: u64) -> ThreadLogEntry {
    entry(
        seq,
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Completed,
            detail: None,
        },
    )
}

fn user(seq: u64, text: &str) -> ThreadLogEntry {
    entry(seq, ThreadEvent::UserMessage { text: text.into() })
}

fn entry(seq: u64, event: ThreadEvent) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(seq),
        time_ms: seq * 10,
        event,
    }
}

fn demo_tab() -> ThreadTab {
    ThreadTab::new(
        ThreadInfo {
            id: ThreadId::new("demo"),
            parent: None,
            driver: DriverSpec::Scripted {
                script: "reply".into(),
            },
        },
        false,
    )
}
