//! The kept indexes against the history scans they replace, through a run
//! of requests, states and wakes; and the records a read touches with a
//! long history behind it.

use avcode_events::{
    DelegationLink, DelegationRequest, DelegationResult, DelegationSelection, DelegationState,
    DelegationWake, Harness, PermissionMode, Seq, ThreadEvent, ThreadId, ThreadLogEntry,
    ToolCallId, TurnId, WakeId, WakeState,
};

use super::*;
use crate::thread::Thread;

fn request(id: &str, cohort: u64) -> DelegationRequest {
    DelegationRequest {
        id: DelegationId(id.into()),
        turn: TurnId(Seq(cohort)),
        cohort: TurnId(Seq(cohort)),
        client_request_id: id.into(),
        tool_call: ToolCallId::new(id),
        title: format!("Check {id}"),
        selection: DelegationSelection {
            harness: Harness::Codex,
            model: String::new(),
        },
        requested_mode: PermissionMode::Ask,
        ..Default::default()
    }
}

fn settled(outcome: Outcome) -> DelegationState {
    DelegationState::Settled {
        result: DelegationResult {
            outcome,
            ..Default::default()
        },
    }
}

fn wake(id: &str, cohort: u64, members: &[&str], state: WakeState) -> ThreadEvent {
    ThreadEvent::DelegationWakeChanged(DelegationWake {
        deferral: None,
        failure: None,
        id: WakeId(id.into()),
        turn: None,
        cohort: TurnId(Seq(cohort)),
        delegations: members
            .iter()
            .map(|id| DelegationId((*id).into()))
            .collect(),
        state,
    })
}

fn change(id: &str, state: DelegationState) -> ThreadEvent {
    ThreadEvent::DelegationChanged {
        delegation: DelegationId(id.into()),
        state,
    }
}

fn apply(thread: &mut Thread, event: ThreadEvent) {
    let seq = thread.last_seq().map_or(Seq::FIRST, Seq::next);
    thread.apply(&ThreadLogEntry {
        seq,
        time_ms: seq.0,
        event,
    });
}

/// The waiting line, recovered results, held wake and ready wells, as the
/// history scans found them.
fn scanned(delegations: &Delegations) -> (Vec<String>, bool, bool) {
    let delivered = |id: &DelegationId| {
        delegations
            .wakes
            .values()
            .any(|wake| wake.state == WakeState::Delivered && wake.delegations.contains(id))
    };
    let titles = delegations
        .ordered()
        .filter(|(_, card)| matches!(card.state, Some(State::Running | State::Stopping)))
        .filter_map(|(_, card)| Some(card.request.as_ref()?.title.clone()))
        .collect();
    let recovered = delegations.ordered().any(|(id, card)| {
        matches!(&card.state, Some(State::Settled { result }) if result.outcome == Outcome::Interrupted)
            && !delivered(id)
    });
    let ready = delegations.ordered().any(|(id, card)| {
        let Some(request) = &card.request else {
            return false;
        };
        matches!(card.state, Some(State::Settled { .. }))
            && !delivered(id)
            && delegations.ordered().all(|(_, other)| {
                other
                    .request
                    .as_ref()
                    .is_none_or(|other| other.cohort != request.cohort)
                    || other.settled()
            })
    });
    (titles, recovered, ready)
}

fn kept(delegations: &Delegations) -> (Vec<String>, bool, bool) {
    (
        delegations.waiting_titles().map(str::to_owned).collect(),
        delegations.has_recovered_results(),
        !delegations.index.ready.is_empty(),
    )
}

#[test]
fn the_kept_indexes_answer_as_the_history_scans_did() {
    let mut thread = Thread::new(ThreadId::new("parent"));
    let events = [
        ThreadEvent::DelegationRequested(request("a", 1)),
        ThreadEvent::DelegationRequested(request("b", 1)),
        change("a", DelegationState::Running),
        change("b", DelegationState::Running),
        ThreadEvent::DelegationRequested(request("c", 2)),
        change("c", DelegationState::Running),
        change("a", settled(Outcome::Completed)),
        change("b", DelegationState::Stopping),
        change("b", settled(Outcome::Interrupted)),
        wake("w1", 1, &["a", "b"], WakeState::Claimed),
        wake("w1", 1, &["a", "b"], WakeState::Deferred),
        change("c", settled(Outcome::Failed)),
        wake("w1", 1, &["a", "b"], WakeState::Delivered),
        wake("w2", 2, &["c"], WakeState::Failed),
        wake("w2", 2, &["c"], WakeState::Delivered),
    ];
    for (step, event) in events.into_iter().enumerate() {
        apply(&mut thread, event);
        assert_eq!(
            kept(&thread.delegations),
            scanned(&thread.delegations),
            "{step}"
        );
    }
}

#[test]
fn a_wells_counts_follow_its_members_outcomes() {
    let mut thread = Thread::new(ThreadId::new("parent"));
    for id in ["a", "b", "c", "d"] {
        apply(
            &mut thread,
            ThreadEvent::DelegationRequested(request(id, 1)),
        );
        apply(&mut thread, change(id, DelegationState::Running));
    }
    apply(&mut thread, change("a", settled(Outcome::Completed)));
    apply(&mut thread, change("b", settled(Outcome::Failed)));
    apply(&mut thread, change("c", settled(Outcome::Cancelled)));
    let well = thread.delegations.well((TurnId(Seq(1)), TurnId(Seq(1))));
    let counts = well.map(|well| (well.done, well.failed, well.quiet, well.unfinished.len()));
    assert_eq!(counts, Some((1, 1, 1, 1)));
}

#[test]
fn the_order_is_by_thread_and_kept_once_every_thread_is_known() {
    let mut thread = Thread::new(ThreadId::new("parent"));
    for (id, child) in [("a", "z"), ("b", "y"), ("c", "x")] {
        apply(
            &mut thread,
            ThreadEvent::DelegationRequested(request(id, 1)),
        );
        apply(
            &mut thread,
            ThreadEvent::DelegatedThreadLinked(DelegationLink {
                delegation: DelegationId(id.into()),
                child: ThreadId::new(child),
                turn: TurnId(Seq(1)),
                effective_mode: Default::default(),
            }),
        );
    }
    let delegations = &thread.delegations;
    let Some(well) = delegations.well((TurnId(Seq(1)), TurnId(Seq(1)))) else {
        panic!("no well");
    };
    let key = |record: &Delegation| {
        let child = record.link.as_ref()?.child.0.clone();
        (child != "x").then_some((0, child))
    };
    // "x" is not known yet: it follows, in request order.
    let ids = |order: &Order| order.ids.iter().map(|id| id.0.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&well.order(delegations, key)), ["b", "a", "c"]);
    let all = |record: &Delegation| Some((0, record.link.as_ref()?.child.0.clone()));
    assert_eq!(ids(&well.order(delegations, all)), ["c", "b", "a"]);
    // Once complete it is kept: a read touches no record.
    let before = delegations.records_read();
    let _ = well.order(delegations, all);
    assert_eq!(delegations.records_read(), before);
}

#[test]
fn reads_do_not_grow_with_the_history() {
    let mut thread = Thread::new(ThreadId::new("parent"));
    // Two hundred finished cohorts, then one running.
    for cohort in 1..=200 {
        let id = format!("old-{cohort}");
        apply(
            &mut thread,
            ThreadEvent::DelegationRequested(request(&id, cohort)),
        );
        apply(&mut thread, change(&id, settled(Outcome::Completed)));
        apply(
            &mut thread,
            wake(
                &format!("w{cohort}"),
                cohort,
                &[id.as_str()],
                WakeState::Delivered,
            ),
        );
    }
    for id in ["new-a", "new-b"] {
        apply(
            &mut thread,
            ThreadEvent::DelegationRequested(request(id, 500)),
        );
        apply(&mut thread, change(id, DelegationState::Running));
    }
    let delegations = &thread.delegations;
    let before = delegations.records_read();
    let titles = delegations.waiting_titles().count();
    let _ = delegations.has_recovered_results();
    let _ = delegations.held_wake_label();
    let well = delegations.well((TurnId(Seq(500)), TurnId(Seq(500))));
    let unfinished = well.map_or(0, |well| well.unfinished.len());
    let read = delegations.records_read() - before;
    assert_eq!((titles, unfinished), (2, 2));
    assert!(read <= 2, "{read} records read for two running delegations");
}

#[test]
fn a_result_waits_while_its_own_well_still_works() {
    use avcode_events::{DelegationOverview, DriverSpec, ThreadInfo, ThreadSummary};
    let mut thread = Thread::new(ThreadId::new("parent"));
    for (id, cohort) in [("a", 1), ("b", 1), ("c", 2)] {
        apply(
            &mut thread,
            ThreadEvent::DelegationRequested(request(id, cohort)),
        );
        apply(&mut thread, change(id, DelegationState::Running));
    }
    apply(&mut thread, change("a", settled(Outcome::Completed)));
    let mut owner = ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new("parent"),
            parent: None,
            driver: DriverSpec::Codex,
        },
        "Parent".into(),
        0,
    );
    owner.delegations = Some(DelegationOverview {
        unfinished: 2,
        results_waiting: 1,
        resend_may_repeat: false,
    });
    // "b" still works in the same well: nothing can be delivered yet.
    assert!(!thread.delegations.ready_to_deliver(&owner, false));
    apply(&mut thread, change("b", settled(Outcome::Failed)));
    owner.delegations = Some(DelegationOverview {
        unfinished: 1,
        results_waiting: 2,
        resend_may_repeat: false,
    });
    // The first well is whole; "c" working in another well does not hold it.
    assert!(thread.delegations.ready_to_deliver(&owner, false));
}
