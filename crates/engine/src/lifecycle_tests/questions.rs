//! Exercise questions through the public engine handle on the scripted driver.

use std::sync::Arc;

use avcode_events::{
    Question, QuestionAnswer, QuestionId, QuestionOption, QuestionOutcome, QuestionRequest,
    QuestionResponse, ThreadActivity,
};
use tokio::sync::Notify;

use crate::scripted::questions::testing::{Action, Boundary};

use super::*;

const FIRST_REQUEST: u64 = 50;
const LATE_REQUEST: u64 = 51;

fn request() -> QuestionRequest {
    QuestionRequest {
        title: Some(format!("{}\nSecond line", "選".repeat(161))),
        subagent: Some("reviewer".into()),
        questions: vec![Question {
            key: "format".into(),
            text: "Which format?".into(),
            options: vec![QuestionOption {
                label: "Plain text".into(),
                description: None,
            }],
            required: true,
            ..Question::default()
        }],
        ..QuestionRequest::default()
    }
}

fn give_answer(engine: &Engine, thread: &ThreadId, id: &QuestionId, request: u64) {
    engine
        .send(Command::AnswerQuestion {
            thread: thread.clone(),
            id: id.clone(),
            request: Some(RequestId(request)),
            answer: QuestionAnswer::Answered {
                answers: vec![QuestionResponse {
                    key: "format".into(),
                    selected: vec!["Plain text".into()],
                    text: None,
                }],
            },
        })
        .unwrap();
}

struct Scenario {
    engine: Engine,
    events: EngineEvents,
    thread: ThreadId,
    id: QuestionId,
    release: Arc<Notify>,
}

impl Scenario {
    async fn start(config: EngineConfig, action: Action, mode: PermissionMode) -> Self {
        let (script, release) = Boundary::script(request(), action);
        let (engine, mut events) = start(config.script("lifecycle-test", script)).unwrap();
        engine
            .send(Command::StartThread {
                choice: Default::default(),
                request: RequestId(1),
                driver: DriverSpec::Scripted {
                    script: "lifecycle-test".into(),
                },
                parent: None,
                working_directory: None,
                permission_mode: mode,
                initial_prompt: Some("Start.".into()),
            })
            .unwrap();
        let thread = started(&mut events, 1).await;
        let id = within(async {
            loop {
                if let EngineEvent::Thread { entry, .. } = events.recv().await.unwrap()
                    && let ThreadEvent::QuestionRequested { id, question } = entry.event
                {
                    assert_eq!(question, request());
                    break id;
                }
            }
        })
        .await;
        Self {
            engine,
            events,
            thread,
            id,
            release,
        }
    }

    async fn collect(&mut self, wait_for_rejection: bool) -> (QuestionOutcome, StopReason, bool) {
        within(async {
            let (mut outcome, mut end, mut rejected) = (None, None, false);
            while end.is_none() || (wait_for_rejection && !rejected) {
                match self.events.recv().await.unwrap() {
                    EngineEvent::Thread { thread, entry } if thread == self.thread => {
                        match entry.event {
                            ThreadEvent::QuestionResolved {
                                id,
                                outcome: resolution,
                            } => {
                                assert_eq!(id, self.id);
                                assert!(outcome.replace(resolution).is_none());
                            }
                            ThreadEvent::TurnEnd { reason, .. } => end = Some(reason),
                            _ => {}
                        }
                    }
                    EngineEvent::CommandRejected {
                        request: Some(RequestId(FIRST_REQUEST | LATE_REQUEST)),
                        kind,
                        ..
                    } => {
                        assert_eq!(kind, RejectionKind::QuestionNotWaiting);
                        rejected = true;
                    }
                    _ => {}
                }
            }
            (outcome.unwrap(), end.unwrap(), rejected)
        })
        .await
    }

    fn answer(&self, request: u64) {
        give_answer(&self.engine, &self.thread, &self.id, request);
    }

    async fn verify_log(&mut self, expected: &QuestionOutcome) {
        let log = saved(&self.engine, &mut self.events, &self.thread).await;
        let outcomes: Vec<_> = log
            .iter()
            .filter_map(|entry| match &entry.event {
                ThreadEvent::QuestionResolved { id, outcome } if *id == self.id => Some(outcome),
                _ => None,
            })
            .collect();
        assert_eq!(outcomes, [expected]);
    }
}

#[tokio::test]
async fn stop_and_two_answers_each_produce_one_resolution() {
    let mut stopped = Scenario::start(
        EngineConfig::default(),
        Action::End,
        PermissionMode::ReadOnly,
    )
    .await;
    stopped
        .engine
        .send(Command::CancelTurn {
            thread: stopped.thread.clone(),
            request: None,
        })
        .unwrap();
    stopped.answer(FIRST_REQUEST);
    let (outcome, reason, _) = stopped.collect(true).await;
    assert_eq!(
        (outcome, reason),
        (QuestionOutcome::TurnEnded, StopReason::Cancelled)
    );
    stopped.verify_log(&QuestionOutcome::TurnEnded).await;

    let mut answered = Scenario::start(
        EngineConfig::default(),
        Action::End,
        PermissionMode::FullAccess,
    )
    .await;
    answered.answer(FIRST_REQUEST);
    answered.answer(LATE_REQUEST);
    let outcome = wait_for_outcome(&mut answered.events, &answered.id).await;
    assert!(matches!(outcome, QuestionOutcome::Answered { .. }));
    answered.release.notify_one();
    within(async {
        let (mut rejected, mut ended) = (false, false);
        while !rejected || !ended {
            match answered.events.recv().await.unwrap() {
                EngineEvent::CommandRejected {
                    request: Some(RequestId(LATE_REQUEST)),
                    kind: RejectionKind::QuestionNotWaiting,
                    ..
                } => rejected = true,
                EngineEvent::Thread { entry, .. }
                    if matches!(entry.event, ThreadEvent::TurnEnd { .. }) =>
                {
                    ended = true;
                }
                _ => {}
            }
        }
    })
    .await;
    answered.verify_log(&outcome).await;
}

#[tokio::test]
async fn an_answer_can_race_both_harness_withdrawal_and_turn_end() {
    for (action, losing_outcome, stop_reason) in [
        (
            Action::Withdraw,
            QuestionOutcome::Withdrawn,
            StopReason::Completed,
        ),
        (
            Action::End,
            QuestionOutcome::TurnEnded,
            StopReason::Completed,
        ),
        (Action::Fail, QuestionOutcome::TurnEnded, StopReason::Failed),
    ] {
        let mut scenario =
            Scenario::start(EngineConfig::default(), action, PermissionMode::AutoReview).await;
        scenario.release.notify_one();
        scenario.answer(FIRST_REQUEST);
        let (outcome, reason, rejected) = scenario.collect(false).await;
        assert_eq!(reason, stop_reason);
        if outcome == losing_outcome && !rejected {
            rejected_answer(&mut scenario.events, FIRST_REQUEST).await;
        } else if outcome != losing_outcome {
            assert!(matches!(outcome, QuestionOutcome::Answered { .. }));
            assert!(!rejected);
        }
        scenario.answer(LATE_REQUEST);
        rejected_answer(&mut scenario.events, LATE_REQUEST).await;
        scenario.verify_log(&outcome).await;
    }
}

#[tokio::test]
async fn summary_changes_once_for_request_and_once_for_resolution() {
    let mut scenario = Scenario::start(
        EngineConfig::default(),
        Action::Receive,
        PermissionMode::Ask,
    )
    .await;
    scenario
        .engine
        .send(Command::AnswerQuestion {
            thread: scenario.thread.clone(),
            id: scenario.id.clone(),
            request: Some(RequestId(FIRST_REQUEST)),
            answer: QuestionAnswer::Declined,
        })
        .unwrap();
    let states = within(async {
        let mut states = Vec::new();
        loop {
            if let EngineEvent::ThreadSummaryChanged { summary } =
                scenario.events.recv().await.unwrap()
                && summary.info.id == scenario.thread
            {
                if summary.activity == ThreadActivity::WaitingForQuestion {
                    assert_eq!(summary.pending_questions.len(), 1);
                    let pending = &summary.pending_questions[0];
                    assert_eq!(pending.id, scenario.id);
                    assert_eq!(pending.title, "選".repeat(160));
                    assert_eq!(pending.subagent.as_deref(), Some("reviewer"));
                } else {
                    assert!(summary.pending_questions.is_empty());
                }
                let idle = summary.activity == ThreadActivity::Idle;
                states.push(summary.activity);
                if idle {
                    break states;
                }
                if states.len() == 2 {
                    scenario.release.notify_one();
                }
            }
        }
    })
    .await;
    assert_eq!(
        states,
        [
            ThreadActivity::WaitingForQuestion,
            ThreadActivity::Running,
            ThreadActivity::Idle
        ]
    );
    scenario.verify_log(&QuestionOutcome::Declined).await;
}

#[tokio::test]
async fn restart_repairs_pending_questions_and_rejects_a_stale_answer() {
    let directory = tempfile::tempdir().unwrap();
    let config = || EngineConfig::default().database_path(directory.path().join("threads.sqlite"));
    let mut scenario = Scenario::start(config(), Action::End, PermissionMode::Ask).await;
    scenario.engine.shutdown();
    let (engine, mut events) = start(config()).unwrap();
    let log = saved(&engine, &mut events, &scenario.thread).await;
    let tail: Vec<_> = log.iter().rev().take(2).map(|entry| &entry.event).collect();
    assert!(matches!(tail.as_slice(), [
        ThreadEvent::TurnEnd { reason: StopReason::Interrupted, .. },
        ThreadEvent::QuestionResolved { id, outcome: QuestionOutcome::Interrupted },
    ] if id == &scenario.id));
    give_answer(&engine, &scenario.thread, &scenario.id, LATE_REQUEST);
    rejected_answer(&mut events, LATE_REQUEST).await;
    assert_eq!(saved(&engine, &mut events, &scenario.thread).await, log);
}

#[tokio::test]
async fn the_delegated_script_asks_in_the_child_thread() {
    let directory = tempfile::tempdir().unwrap();
    let (engine, mut events) = start(EngineConfig::default().script_delay_factor(0.0)).unwrap();
    engine
        .send(Command::StartThread {
            choice: Default::default(),
            request: RequestId(1),
            driver: DriverSpec::Scripted {
                script: "question-delegated".into(),
            },
            parent: None,
            working_directory: Some(directory.path().to_str().unwrap().into()),
            permission_mode: PermissionMode::FullAccess,
            initial_prompt: Some("Review the schema.".into()),
        })
        .unwrap();
    let root = started(&mut events, 1).await;
    let (child, id) = within(async {
        loop {
            if let EngineEvent::ThreadSummaryChanged { summary } = events.recv().await.unwrap()
                && let Some(pending) = summary.pending_questions.first()
            {
                assert_eq!(summary.info.parent.as_ref(), Some(&root));
                assert_eq!(summary.activity, ThreadActivity::WaitingForQuestion);
                break (summary.info.id, pending.id.clone());
            }
        }
    })
    .await;
    engine
        .send(Command::AnswerQuestion {
            thread: child.clone(),
            id: id.clone(),
            answer: QuestionAnswer::Declined,
            request: None,
        })
        .unwrap();
    assert_eq!(
        wait_for_outcome(&mut events, &id).await,
        QuestionOutcome::Declined
    );
    let child_log = saved(&engine, &mut events, &child).await;
    assert!(child_log.iter().any(|entry| matches!(&entry.event, ThreadEvent::QuestionRequested { id: requested, .. } if requested == &id)));
    let parent_log = saved(&engine, &mut events, &root).await;
    assert!(!parent_log.iter().any(|entry| matches!(
        entry.event,
        ThreadEvent::QuestionRequested { .. } | ThreadEvent::QuestionResolved { .. }
    )));
}

async fn wait_for_outcome(events: &mut EngineEvents, id: &QuestionId) -> QuestionOutcome {
    within(async {
        loop {
            if let EngineEvent::Thread { entry, .. } = events.recv().await.unwrap()
                && let ThreadEvent::QuestionResolved {
                    id: resolved,
                    outcome,
                } = entry.event
                && resolved == *id
            {
                return outcome;
            }
        }
    })
    .await
}

async fn rejected_answer(events: &mut EngineEvents, request: u64) {
    within(async {
        loop {
            if let EngineEvent::CommandRejected {
                request: Some(id),
                kind,
                ..
            } = events.recv().await.unwrap()
                && id == RequestId(request)
            {
                assert_eq!(kind, RejectionKind::QuestionNotWaiting);
                return;
            }
        }
    })
    .await;
}

async fn saved(
    engine: &Engine,
    events: &mut EngineEvents,
    thread: &ThreadId,
) -> Vec<ThreadLogEntry> {
    engine
        .send(Command::ReplayThread {
            thread: thread.clone(),
            after: None,
            page: None,
            request: None,
        })
        .unwrap();
    within(async {
        loop {
            if let EngineEvent::ThreadReplay {
                thread: source,
                entries,
                ..
            } = events.recv().await.unwrap()
                && source == *thread
            {
                return entries;
            }
        }
    })
    .await
}

#[tokio::test]
async fn a_saved_question_answer_reports_a_closed_driver_reply() {
    let (blocked, gate) = gate(|event| {
        matches!(
            event,
            ThreadEvent::QuestionResolved {
                outcome: QuestionOutcome::Answered { .. },
                ..
            }
        )
    });
    let mut scenario = Scenario::start(
        EngineConfig::default().log_store(Arc::new(gate)),
        Action::Fail,
        PermissionMode::Ask,
    )
    .await;
    scenario.answer(FIRST_REQUEST);
    let release = blocked.entered().await;
    scenario.release.notify_one();
    within(async {
        while !scenario.engine.stops.driver_has_returned(&scenario.thread) {
            tokio::task::yield_now().await;
        }
    })
    .await;
    drop(release);
    let (outcome, _, _) = scenario.collect(false).await;
    scenario.verify_log(&outcome).await;
    let entries = saved(&scenario.engine, &mut scenario.events, &scenario.thread).await;
    let notice = format!(
        "Question answer {} was saved but could not reach the harness.",
        scenario.id.0
    );
    assert!(entries.iter().any(|entry| matches!(
        &entry.event, ThreadEvent::EngineNotice { text } if text == &notice
    )));
}
