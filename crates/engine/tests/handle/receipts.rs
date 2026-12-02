//! Every command with a request id gets one receipt and releases its reserved slot.

use avcode_events::{DelegationId, PermissionId, QuestionAnswer, QuestionId};

use super::*;

fn control_and_read_commands(thread: &ThreadId, first: u64) -> [Command; 11] {
    let r = |n: u64| Some(RequestId(first + n));
    [
        Command::SetModelChoice {
            thread: thread.clone(),
            choice: Default::default(),
            request: r(0),
        },
        Command::ListHarnessCatalogues {
            request: RequestId(first + 1),
        },
        Command::SetPermissionMode {
            thread: thread.clone(),
            mode: PermissionMode::ReadOnly,
            request: r(2),
        },
        Command::CancelTurn {
            thread: thread.clone(),
            request: r(3),
        },
        Command::CancelStartThread {
            start: RequestId(999_999),
            request: RequestId(first + 4),
        },
        Command::AnswerPermission {
            thread: thread.clone(),
            id: PermissionId::new("none"),
            outcome: PermissionOutcome::Selected {
                option: PermissionOptionId::new("allow"),
            },
            reviewed_through: Some(Seq(1)),
            request: r(5),
        },
        Command::AnswerPermission {
            thread: thread.clone(),
            id: PermissionId::new("none"),
            outcome: PermissionOutcome::Cancelled,
            reviewed_through: None,
            request: r(6),
        },
        Command::ReplayThread {
            thread: thread.clone(),
            after: None,
            page: None,
            request: r(7),
        },
        Command::ReadPermissionReview {
            thread: thread.clone(),
            id: PermissionId::new("none"),
            seq: Seq(1),
            request: RequestId(first + 8),
        },
        Command::ReadToolContent {
            thread: thread.clone(),
            seq: Seq(1),
            request: RequestId(first + 9),
        },
        Command::ListThreads {
            request: RequestId(first + 10),
            include_archived: true,
        },
    ]
}

fn thread_management_commands(thread: &ThreadId, first: u64) -> [Command; 12] {
    let r = |n: u64| Some(RequestId(first + n));
    [
        Command::RenameThread {
            thread: thread.clone(),
            title: "Renamed".into(),
            request: r(11),
        },
        Command::SetThreadPinned {
            thread: thread.clone(),
            pinned: true,
            request: r(12),
        },
        Command::MarkThreadRead {
            thread: thread.clone(),
            through: Seq(1),
            request: r(13),
        },
        Command::MarkThreadUnread {
            thread: thread.clone(),
            request: r(14),
        },
        Command::CancelDelegation {
            parent: thread.clone(),
            delegation: DelegationId("none".into()),
            request: r(15),
        },
        Command::StopSubtree {
            root: thread.clone(),
            request: r(16),
        },
        Command::DeliverDelegationResults {
            parent: thread.clone(),
            request: r(17),
        },
        Command::RebindWorkingFolder {
            thread: thread.clone(),
            working_directory: "/nonexistent/avcode-probe".into(),
            request: r(18),
        },
        Command::AnswerQuestion {
            thread: thread.clone(),
            id: QuestionId("none".into()),
            answer: QuestionAnswer::Declined,
            request: r(19),
        },
        Command::SetThreadArchived {
            thread: thread.clone(),
            archived: true,
            request: r(20),
        },
        Command::SendPrompt {
            thread: thread.clone(),
            text: "hello".into(),
            request: r(21),
        },
        Command::DeleteThread {
            thread: thread.clone(),
            request: r(22),
        },
    ]
}

#[tokio::test]
async fn every_command_gets_exactly_one_receipt() {
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.0)).unwrap();
    let start = RequestId(1);
    engine
        .send(Command::StartThread {
            request: start,
            driver: scripted(MARKDOWN_TOUR),
            parent: None,
            working_directory: None,
            permission_mode: PermissionMode::default(),
            initial_prompt: None,
            choice: Default::default(),
        })
        .unwrap();
    let mut receipts = HashMap::new();
    let EngineEvent::ThreadStarted { thread, .. } =
        wait_for_receipt(&mut events, &mut receipts, start).await
    else {
        panic!("expected a started thread");
    };
    for (thread, first) in [(&ThreadId::new("missing-thread"), 100), (&thread.id, 200)] {
        for command in control_and_read_commands(thread, first)
            .into_iter()
            .chain(thread_management_commands(thread, first))
        {
            let request = command.request_id().unwrap();
            engine.send(command).unwrap();
            wait_for_receipt(&mut events, &mut receipts, request).await;
        }
    }
    while let Ok(Some(event)) =
        tokio::time::timeout(Duration::from_millis(100), events.recv()).await
    {
        count(&mut receipts, &event);
    }
    for request in [1].into_iter().chain(100..123).chain(200..223) {
        assert_eq!(receipts.get(&RequestId(request)), Some(&1), "{receipts:?}");
    }
    assert_eq!(receipts.len(), 47);
}

async fn wait_for_receipt(
    events: &mut EngineEvents,
    receipts: &mut HashMap<RequestId, usize>,
    expected: RequestId,
) -> EngineEvent {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let event = events.recv().await.unwrap();
            count(receipts, &event);
            if event.request_id() == Some(expected) {
                break event;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no receipt for {expected:?}"))
}

fn count(receipts: &mut HashMap<RequestId, usize>, event: &EngineEvent) {
    if let Some(request) = event.request_id() {
        *receipts.entry(request).or_default() += 1;
    }
}
