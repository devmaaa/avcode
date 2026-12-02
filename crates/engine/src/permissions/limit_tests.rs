//! At most [`MAX_WAITING_PERMISSIONS`] requests wait in one thread; one
//! more is refused at once with the harness's refusal and recorded.

use std::sync::Arc;

use avcode_events::{
    DriverSpec, EngineEvent, PermissionOptionId, ThreadId, ThreadInfo, ThreadLogEntry,
};
use avcode_storage::ThreadRecord;
use tokio::sync::watch;

use super::*;
use crate::EngineEvents;
use crate::thread_log::MemoryStore;
use crate::thread_store::{StorageConfig, ThreadStore};

#[tokio::test]
async fn the_request_past_the_limit_is_refused_at_once_and_the_rest_stay_answerable() {
    let (mut log, mut events, _storage) = recorder().await;
    let mode = ask_mode();
    let mut pending = PendingPermissions::default();
    let mut replies = Vec::new();
    for index in 0..MAX_WAITING_PERMISSIONS {
        replies.push(ask(&mut pending, &mut log, &mode, index, true).await);
    }
    drain(&mut events);
    let mut over = ask(&mut pending, &mut log, &mode, 64, true).await;
    assert_eq!(over.try_recv(), Ok(selected("deny")), "its own refusal");
    let mut unrefusable = ask(&mut pending, &mut log, &mode, 65, false).await;
    assert_eq!(unrefusable.try_recv(), Ok(PermissionOutcome::Cancelled));
    assert_eq!(
        drain(&mut events),
        [
            ThreadEvent::PermissionDeclinedAtLimit {
                tool_call: ToolCallId::new("t64"),
                subagent: None,
            },
            ThreadEvent::PermissionDeclinedAtLimit {
                tool_call: ToolCallId::new("t65"),
                subagent: None,
            },
        ]
    );
    assert_eq!(pending.0.len(), MAX_WAITING_PERMISSIONS);
    for reply in &mut replies {
        assert!(reply.try_recv().is_err(), "nothing else was answered");
    }

    // Answering one frees a place: the next request waits.
    let mut mode = mode;
    answer(&mut pending, &mut log, &mut mode, 0).await;
    assert_eq!(replies[0].try_recv(), Ok(selected("allow")));
    let mut next = ask(&mut pending, &mut log, &mode, 66, true).await;
    assert!(next.try_recv().is_err(), "it waits");
    assert_eq!(pending.0.len(), MAX_WAITING_PERMISSIONS);

    // The first 64 stay answerable in their order.
    for (index, reply) in replies.iter_mut().enumerate().skip(1) {
        answer(&mut pending, &mut log, &mut mode, index).await;
        assert_eq!(reply.try_recv(), Ok(selected("allow")), "{index}");
    }
    assert_eq!(pending.0.len(), 1);
}

async fn ask(
    pending: &mut PendingPermissions,
    log: &mut ThreadLogRecorder,
    mode: &ThreadMode,
    index: usize,
    refusal_offered: bool,
) -> oneshot::Receiver<PermissionOutcome> {
    let (reply, received) = oneshot::channel();
    let mut options = vec![option("allow", PermissionOptionKind::AllowOnce)];
    if refusal_offered {
        options.push(option("deny", PermissionOptionKind::RejectOnce));
    }
    let request = PermissionRequest {
        tool_call: ToolCallId::new(format!("t{index}")),
        options,
        reply,
        key: None,
        details: PermissionDetails::default().prepared(),
    };
    pending.ask(log, request, mode, false).await.unwrap();
    received
}

/// Allows the request asked as `index`: the log's sequence numbers its id.
async fn answer(
    pending: &mut PendingPermissions,
    log: &mut ThreadLogRecorder,
    mode: &mut ThreadMode,
    index: usize,
) {
    let id = PermissionId::new(format!("p{}", index + 1));
    assert!(pending.0.iter().any(|waiting| waiting.id == id), "{id:?}");
    let version = log.fixture_permission_version(&id, None, true);
    pending
        .answer(log, &id, selected("allow"), version, mode)
        .await
        .unwrap();
}

fn selected(option: &str) -> PermissionOutcome {
    PermissionOutcome::Selected {
        option: PermissionOptionId::new(option),
    }
}

fn option(id: &str, kind: PermissionOptionKind) -> PermissionOption {
    PermissionOption {
        id: PermissionOptionId::new(id),
        label: id.into(),
        kind,
    }
}

/// The thread events published so far.
fn drain(events: &mut EngineEvents) -> Vec<ThreadEvent> {
    let mut drained = Vec::new();
    while let Some(event) = events.try_recv() {
        if let EngineEvent::Thread {
            entry: ThreadLogEntry { event, .. },
            ..
        } = event
        {
            drained.push(event);
        }
    }
    drained
}

fn ask_mode() -> ThreadMode {
    let session = crate::scripted::ScriptedSession::new(crate::Script::new(), 1.);
    ThreadMode::new(
        watch::Sender::new(PermissionMode::Ask),
        Vec::new(),
        watch::Sender::new(()),
        crate::thread_folder::ThreadFolder::Scripted,
        None,
        crate::thread_mode::SessionModes::read(&session),
    )
}

async fn recorder() -> (ThreadLogRecorder, EngineEvents, impl Sized) {
    let (sender, events) = crate::event_delivery::channel();
    let (store, _, storage) =
        ThreadStore::start(StorageConfig::Memory(Arc::new(MemoryStore)), sender.clone()).unwrap();
    let thread = ThreadId::new("t");
    store
        .create(
            ThreadRecord {
                info: ThreadInfo {
                    id: thread.clone(),
                    driver: DriverSpec::Unknown,
                    parent: None,
                },
                harness_session_id: None,
                title: "Test thread".into(),
                model: None,
                working_directory: None,
                permission_mode: PermissionMode::Ask,
                created_at_ms: 0,
                updated_at_ms: 0,
                projection: Default::default(),
            },
            Vec::new(),
            None,
        )
        .await
        .unwrap();
    (
        ThreadLogRecorder::new(thread, store, None, sender),
        events,
        storage,
    )
}
