//! Cancels saved-thread work before deleting or archiving its subtree.

use avcode_events::{PermissionId, PermissionOutcome, QuestionAnswer, QuestionId, RejectionKind};
use avcode_storage::read_counts::CountReads;

use super::*;

const LEN: usize = 769;
const DRIVER_MARKER: &str = "The scripted driver received a prompt";

#[tokio::test]
async fn s2_delete_during_first_slice() {
    delete_at(1, false).await;
}

#[tokio::test]
async fn s2_delete_during_middle_slice_then_quit() {
    delete_at(257, true).await;
}

#[tokio::test]
async fn s2_delete_at_the_last_slice() {
    delete_at(LEN - 256, false).await;
}

async fn delete_at(cursor: usize, reopen: bool) {
    let data = legacy_data(LEN);
    let path = data.path();
    let _pace = CountSlices::start_paced(&path, Duration::from_millis(250));
    let reads = CountReads::start(&path);
    let thread = Data::id(0);
    let (mut engine, mut events) = waiting_prompt(&data);
    let cursor = wait_for_cursor(&path, &thread, cursor).await;
    assert_deleted(&engine, &mut events, &thread, &thread).await;
    engine.shutdown();
    assert_eq!(reads.take().rows, cursor, "more slices ran after deletion");
    let store = Store::open_read_only(&path).unwrap();
    assert!(store.thread(&thread).unwrap().is_none());
    drop(store);
    if reopen {
        assert_thread_list(&data, &thread, false).await;
    }
}

#[tokio::test]
async fn s2_parent_delete_cancels_child_and_preserves_reply_order() {
    let data = legacy_data(LEN);
    let path = data.path();
    let child = Data::id(0);
    let parent = Data::id(1);
    Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE threads SET parent_id = ?2 WHERE id = ?1",
            [child.as_str(), parent.as_str()],
        )
        .unwrap();
    let _pace = CountSlices::start_paced(&path, Duration::from_millis(250));
    let (mut engine, mut events) = waiting_prompt(&data);
    wait_for_cursor(&path, &child, 1).await;
    queue_metadata_and_answers(&engine, &child);
    assert_deleted(&engine, &mut events, &parent, &child).await;
    engine.shutdown();
    assert_thread_list(&data, &child, false).await;
}

#[tokio::test]
async fn s2_archive_cancels_work_and_leaves_history() {
    let data = legacy_data(LEN);
    let path = data.path();
    let _pace = CountSlices::start_paced(&path, Duration::from_millis(250));
    let reads = CountReads::start(&path);
    let thread = Data::id(0);
    let (mut engine, mut events) = waiting_prompt(&data);
    let cursor = wait_for_cursor(&path, &thread, 1).await;
    engine
        .send(Command::SetThreadArchived {
            thread: thread.clone(),
            archived: true,
            request: Some(RequestId(2)),
        })
        .unwrap();
    let seen = until_completed(&mut events, &thread).await;
    engine.shutdown();
    assert_eq!(
        seen.receipts,
        [(1, RejectionKind::PromptStopped)],
        "{seen:?}"
    );
    seen.assert_no_turn();
    assert_eq!(reads.take().rows, cursor);
    let store = Store::open_read_only(&path).unwrap();
    assert!(store.thread(&thread).unwrap().unwrap().projection.archived);
    assert_eq!(store.last_seq(&thread).unwrap(), Some(Seq(LEN as u64)));
}

fn waiting_prompt(data: &Data) -> (crate::Engine, crate::EngineEvents) {
    let script = crate::Script::new()
        .emit(
            Duration::ZERO,
            ThreadEvent::MessageChunk {
                text: DRIVER_MARKER.into(),
            },
        )
        .flush_output();
    let (engine, events) = prepared_engine(data, script);
    engine
        .send(Command::SendPrompt {
            thread: Data::id(0),
            text: "Recover these exact words.".into(),
            request: Some(RequestId(1)),
        })
        .unwrap();
    (engine, events)
}

async fn wait_for_cursor(path: &Path, thread: &ThreadId, through: usize) -> usize {
    let connection = Connection::open(path).unwrap();
    let through = i64::try_from(through).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let cursor: Option<i64> = connection
                .query_row(
                    "SELECT control_last_seq FROM threads WHERE id = ?1",
                    [thread.as_str()],
                    |row| row.get(0),
                )
                .unwrap();
            if let Some(cursor) = cursor.filter(|cursor| *cursor >= through) {
                let cursor = usize::try_from(cursor).unwrap();
                assert!(cursor < LEN);
                break cursor;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap()
}

fn queue_metadata_and_answers(engine: &crate::Engine, thread: &ThreadId) {
    for command in [
        Command::RenameThread {
            thread: thread.clone(),
            title: "queued rename".into(),
            request: Some(RequestId(3)),
        },
        Command::MarkThreadUnread {
            thread: thread.clone(),
            request: Some(RequestId(4)),
        },
        Command::AnswerPermission {
            thread: thread.clone(),
            id: PermissionId::new("expired"),
            outcome: PermissionOutcome::Cancelled,
            reviewed_through: None,
            request: Some(RequestId(5)),
        },
        Command::AnswerQuestion {
            thread: thread.clone(),
            id: QuestionId("expired".into()),
            answer: QuestionAnswer::Declined,
            request: Some(RequestId(6)),
        },
    ] {
        engine.send(command).unwrap();
    }
}

async fn assert_deleted(
    engine: &crate::Engine,
    events: &mut crate::EngineEvents,
    root: &ThreadId,
    prompt_thread: &ThreadId,
) {
    engine
        .send(Command::DeleteThread {
            thread: root.clone(),
            request: Some(RequestId(2)),
        })
        .unwrap();
    let seen = until_completed(events, prompt_thread).await;
    let expected = if root == prompt_thread {
        vec![(1, RejectionKind::PromptStopped)]
    } else {
        vec![
            (5, RejectionKind::PermissionNotWaiting),
            (6, RejectionKind::QuestionNotWaiting),
            (1, RejectionKind::PromptStopped),
            (3, RejectionKind::Other),
            (4, RejectionKind::Other),
        ]
    };
    assert_eq!(seen.receipts, expected, "{seen:?}");
    seen.assert_no_turn();
    assert!(seen.deleted.contains(root));
    assert!(seen.deleted.contains(prompt_thread));
}

#[derive(Debug, Default)]
struct Outcome {
    receipts: Vec<(u64, RejectionKind)>,
    deleted: Vec<ThreadId>,
    appended: Vec<Seq>,
    prompt_accepted: bool,
    driver_started: bool,
}

impl Outcome {
    fn assert_no_turn(&self) {
        assert!(self.appended.is_empty(), "{self:?}");
        assert!(!self.prompt_accepted, "{self:?}");
        assert!(!self.driver_started, "{self:?}");
    }
}

async fn until_completed(events: &mut crate::EngineEvents, thread: &ThreadId) -> Outcome {
    let mut seen = Outcome::default();
    receive(events, |event| {
        match event {
            EngineEvent::PromptAccepted {
                request: RequestId(1),
                ..
            } => seen.prompt_accepted = true,
            EngineEvent::Thread {
                thread: actual,
                entry,
            } if &actual == thread && entry.seq.0 > LEN as u64 => {
                seen.appended.push(entry.seq);
                if matches!(entry.event, ThreadEvent::MessageChunk { text } if text == DRIVER_MARKER) {
                    seen.driver_started = true;
                }
            }
            EngineEvent::ThreadDeleted { thread } => seen.deleted.push(thread),
            EngineEvent::CommandRejected {
                request: Some(RequestId(2)),
                reason,
                ..
            } => panic!("the thread change failed: {reason}, {seen:?}"),
            EngineEvent::CommandRejected {
                request: Some(request),
                kind,
                ..
            } => seen.receipts.push((request.0, kind)),
            EngineEvent::CommandCompleted {
                request: RequestId(2),
            } => return true,
            _ => {}
        }
        false
    })
    .await;
    seen
}

async fn assert_thread_list(data: &Data, target: &ThreadId, present: bool) {
    let (mut engine, mut events) = prepared_engine(data, Default::default());
    engine
        .send(Command::ListThreads {
            request: RequestId(7),
            include_archived: true,
        })
        .unwrap();
    receive(&mut events, |event| {
        if let EngineEvent::ThreadList {
            request: RequestId(7),
            threads,
        } = event
        {
            assert_eq!(threads.iter().any(|row| &row.info.id == target), present);
            true
        } else {
            false
        }
    })
    .await;
    engine.shutdown();
}
