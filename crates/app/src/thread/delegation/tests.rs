use avcode_events::{
    DelegationError, DelegationErrorCode, DelegationOutcome, DelegationOverview, DelegationResult,
    DelegationSelection, DriverSpec, Harness, Seq, ThreadActivity, ThreadInfo, ThreadLogEntry,
    ThreadSummary, TurnId, WakeState,
};

use super::*;

fn request(id: &str) -> DelegationRequest {
    DelegationRequest {
        assignment: None,
        effective_mode: None,
        mode_narrowing: None,
        id: DelegationId(id.into()),
        turn: TurnId(Seq::FIRST),
        cohort: TurnId(Seq::FIRST),
        client_request_id: id.into(),
        tool_call: ToolCallId::new(id),
        title: "Review".into(),
        selection: DelegationSelection {
            harness: Harness::Codex,
            model: "Review model".into(),
        },
        requested_mode: PermissionMode::Ask,
        working_directory: None,
    }
}

fn apply(thread: &mut Thread, event: ThreadEvent, time_ms: u64) {
    let seq = thread.last_seq().map_or(Seq::FIRST, Seq::next);
    thread.apply(&ThreadLogEntry {
        seq,
        time_ms,
        event,
    });
}

fn summary(id: &str) -> ThreadSummary {
    ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new(id),
            parent: None,
            driver: DriverSpec::Scripted {
                script: "test".into(),
            },
        },
        id.into(),
        0,
    )
}

fn state(request: &DelegationRequest, state: DelegationState) -> ThreadEvent {
    ThreadEvent::DelegationChanged {
        delegation: request.id.clone(),
        state,
    }
}

fn completed() -> DelegationState {
    DelegationState::Settled {
        result: DelegationResult {
            outcome: DelegationOutcome::Completed,
            excerpt: "Done".into(),
            truncated: false,
            child_end: Some(Seq::FIRST),
        },
    }
}

#[test]
fn repeated_states_and_a_link_before_the_request_preserve_the_terminal_slot() {
    let mut parent = Thread::new(ThreadId::new("parent"));
    let request = request("review");
    let child = ThreadId::new("child");
    apply(
        &mut parent,
        ThreadEvent::DelegatedThreadLinked(DelegationLink {
            delegation: request.id.clone(),
            child: child.clone(),
            turn: TurnId(Seq::FIRST),
            effective_mode: PermissionMode::Ask,
        }),
        5,
    );
    apply(
        &mut parent,
        ThreadEvent::DelegationRequested(request.clone()),
        10,
    );
    apply(&mut parent, state(&request, completed()), 100);
    apply(&mut parent, state(&request, DelegationState::Running), 105);
    apply(
        &mut parent,
        ThreadEvent::DelegationRequested(request.clone()),
        110,
    );
    assert_eq!(parent.items(), &[Item::Delegation(request.id)]);
    let card = parent.delegations.for_child(&child).unwrap();
    assert_eq!(card.card_state(None), CardState::Done);
    assert_eq!(card.elapsed(1000), 90);
}

#[test]
fn child_attention_retains_card_and_cancel_control() {
    let record = Delegation {
        state: Some(DelegationState::Running),
        ..Delegation::default()
    };
    let mut child = summary("child");
    child.activity = ThreadActivity::WaitingForPermission;
    let state = record.card_state(Some(&child));
    assert_eq!(state.label(), "Waiting for you");
    assert!(state.stays_visible() && state.can_cancel());
    assert!(!CardState::Failed.can_cancel());
    assert!(CardState::Failed.stays_visible());
    assert!(!CardState::Done.stays_visible());
}

#[test]
fn delivery_requires_a_ready_cohort_and_no_claimed_wake() {
    let mut parent = Thread::new(ThreadId::new("parent"));
    let request = request("review");
    let mut owner = summary("parent");
    owner.delegations = Some(DelegationOverview {
        unfinished: 0,
        results_waiting: 1,
        resend_may_repeat: false,
    });
    apply(
        &mut parent,
        ThreadEvent::DelegationRequested(request.clone()),
        1,
    );
    apply(&mut parent, state(&request, completed()), 2);
    assert!(parent.delegations.ready_to_deliver(&owner, false));
    assert!(!parent.delegations.ready_to_deliver(&owner, true));
    let wake = DelegationWake {
        deferral: None,
        failure: None,
        id: WakeId("wake".into()),
        turn: None,
        cohort: request.cohort,
        delegations: vec![request.id],
        state: WakeState::Claimed,
    };
    apply(
        &mut parent,
        ThreadEvent::DelegationWakeChanged(wake.clone()),
        3,
    );
    assert!(!parent.delegations.ready_to_deliver(&owner, false));
    apply(
        &mut parent,
        ThreadEvent::DelegationWakeChanged(DelegationWake {
            state: WakeState::Deferred,
            ..wake.clone()
        }),
        4,
    );
    assert!(parent.delegations.ready_to_deliver(&owner, false));
    assert!(parent.delegations.has_deferred_wake());
    apply(&mut parent, ThreadEvent::DelegationWakeChanged(wake), 5);
    assert!(parent.delegations.ready_to_deliver(&owner, false));
    owner.archived = true;
    assert!(!parent.delegations.ready_to_deliver(&owner, false));
}

#[test]
fn refusals_describe_each_known_launch_problem() {
    use DelegationErrorCode as Code;
    for (code, expected) in [
        (
            Code::PermissionCeiling,
            "Read only mode does not allow delegation.",
        ),
        (
            Code::HarnessUnavailable,
            "The selected harness is unavailable.",
        ),
        (
            Code::ModelUnsupported,
            "The selected harness does not support this model.",
        ),
        (
            Code::StorageUnavailable,
            "avcode could not save the delegation.",
        ),
    ] {
        let error = DelegationError {
            refusal: None,
            code,
            message: String::new(),
        };
        assert_eq!(refusal(&error, PermissionMode::ReadOnly), expected);
    }
    let at_limit = DelegationError {
        refusal: Some(avcode_events::DelegationRefusal::WaitingLimit),
        code: Code::LimitReached,
        message: String::new(),
    };
    assert_eq!(
        refusal(&at_limit, PermissionMode::Ask),
        "64 requests were already waiting for you, so this launch was not asked."
    );
    assert_eq!(
        Delegations::waiting_line(2).as_deref(),
        Some("Waiting for 2 delegated threads")
    );
}

#[test]
fn an_engine_message_opens_a_turn_without_becoming_a_person_prompt() {
    let mut thread = Thread::new(ThreadId::new("child"));
    let parent = ThreadId::new("parent");
    let request = request("review");
    apply(
        &mut thread,
        ThreadEvent::EngineMessage {
            text: "Review the replay".into(),
            source: EngineMessageSource::DelegatedAssignment {
                parent: parent.clone(),
                delegation: request.id,
                selection: request.selection,
            },
        },
        14,
    );
    assert!(thread.turn_running());
    assert!(thread.timeline.prompts().is_empty());
    assert_eq!(thread.delegations.assignment_parent, Some(parent));
    apply(
        &mut thread,
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: avcode_events::StopReason::Completed,
            detail: None,
        },
        31,
    );
    assert_eq!(thread.timeline.elapsed, Some(17));
    assert!(!thread.turn_running());
}

#[test]
fn a_cohort_reads_its_own_delegations_in_request_order() {
    let mut thread = Thread::new(ThreadId::new("parent"));
    let later = TurnId(Seq(9));
    let mut other = request("other");
    other.cohort = later;
    for (index, request) in [request("b"), other, request("a"), request("b")]
        .into_iter()
        .enumerate()
    {
        apply(
            &mut thread,
            ThreadEvent::DelegationRequested(request),
            index as u64,
        );
    }
    let ids = |cohort| {
        thread
            .delegations
            .well((cohort, TurnId(Seq::FIRST)))
            .map(|well| {
                well.members
                    .iter()
                    .map(|id| id.0.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    // A repeated request is one member; another cohort is not one.
    assert_eq!(ids(TurnId(Seq::FIRST)), ["b", "a"]);
    assert_eq!(ids(later), ["other"]);
    assert!(ids(TurnId(Seq(4))).is_empty());
}

/// The child's summary says a stop was requested: the sidebar and the
/// Agents shelf (the summary alone, parent not loaded) and the Recessed Well
/// (parent loaded, whatever its record says) read the same "Stopping".
#[test]
fn one_stop_fact_reads_stopping_in_the_sidebar_the_shelf_and_the_well() {
    let mut child = summary("child");
    child.info.parent = Some(ThreadId::new("parent"));
    child.delegated_harness = Some(Harness::Codex);
    let link = DelegationLink {
        delegation: DelegationId("review".into()),
        child: child.info.id.clone(),
        turn: TurnId(Seq::FIRST),
        effective_mode: PermissionMode::Ask,
    };
    let record = |state| Delegation {
        state: Some(state),
        link: Some(link.clone()),
        ..Delegation::default()
    };
    for activity in [ThreadActivity::Running, ThreadActivity::Stalled] {
        child.activity = activity;
        child.stop_requested = true;
        assert_eq!(CardState::of_summary(&child), CardState::Stopping);
        assert_eq!(
            crate::sidebar_status::Status::of(&child).label(),
            "Stopping"
        );
        for recorded in [DelegationState::Running, DelegationState::Stopping] {
            let well = record(recorded);
            assert_eq!(well.card_state(Some(&child)), CardState::Stopping);
            assert!(!well.cancellable(Some(&child)), "no Cancel beside Stopping");
        }
        // A decision the stop made unanswerable does not hold the three on
        // "Waiting for you".
        child
            .pending_questions
            .push(avcode_events::PendingQuestionSummary {
                id: avcode_events::QuestionId::default(),
                title: "Which file?".into(),
                seq: Seq(2),
                subagent: None,
            });
        assert_eq!(CardState::of_summary(&child), CardState::Stopping);
        assert_eq!(
            record(DelegationState::Running).card_state(Some(&child)),
            CardState::Stopping
        );
        child.pending_questions.clear();
        // Without the fact the three agree it works, whatever the parent's
        // record says.
        child.stop_requested = false;
        assert_eq!(CardState::of_summary(&child), CardState::Working);
        assert_eq!(
            record(DelegationState::Stopping).card_state(Some(&child)),
            CardState::Working
        );
    }
}
