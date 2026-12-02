use super::*;
use avcode_events::{
    DelegationId, DelegationOutcome, DelegationRequest, DelegationResult, DelegationSelection,
    DelegationStatus, DelegationWake, Seq, ThreadId, ToolCallId, WakeState,
};

#[test]
fn refusal_matching_canonicalizes_only_equivalent_assignments() {
    for (input, expected) in [
        ("Check wide", "check wide"),
        ("  check   wide  ", "check wide"),
        ("CHECK Wide", "check wide"),
        ("Check wide.", "check wide"),
        ("Check wide?!", "check wide"),
        ("Ch\u{200b}eck wi\u{2060}de\u{feff}", "check wide"),
        ("Check\n\twide", "check wide"),
        ("Check\u{0007} wide", "check wide"),
        ("Check narrow", "check narrow"),
    ] {
        assert_eq!(canonical_task(input), expected, "{input:?}");
    }
}

#[test]
fn a_child_mode_resolves_only_at_or_below_the_requested_ceiling() {
    use PermissionMode::*;
    for (parent, requested, supported, expected) in [
        (Ask, None, Some(Ask), Ok(Ask)),
        (FullAccess, Some(AcceptEdits), Some(Ask), Ok(Ask)),
        (
            Ask,
            Some(AutoReview),
            Some(Ask),
            Err(Code::PermissionCeiling),
        ),
        (ReadOnly, None, Some(Ask), Err(Code::PermissionCeiling)),
        (Ask, None, None, Err(Code::PermissionCeiling)),
    ] {
        assert_eq!(
            child_mode(parent, requested, |_| supported).map_err(|error| error.code),
            expected
        );
    }
}

#[test]
fn admission_counts_the_correct_resources_and_releases_settled_slots() {
    let turn = TurnId(Seq(2));
    let first = ledger(
        turn,
        &[
            DelegationState::Running,
            DelegationState::Stopping,
            settled(),
        ],
    );
    let second = ledger(
        turn,
        &[
            DelegationState::Running,
            DelegationState::AwaitingPermission,
        ],
    );
    let slots = capacity(&first, [&first, &second].into_iter(), turn, Harness::Codex);
    assert_eq!(
        (slots.root, slots.app, slots.harness, slots.cohort),
        (1, 1, 0, 3)
    );
    assert_eq!(
        slots.check().unwrap_err().refusal,
        Some(Refusal::PerHarness)
    );
    let slots = capacity(
        &first,
        [&first, &second].into_iter(),
        turn,
        Harness::ClaudeCode,
    );
    assert!(slots.check().is_ok());
}

#[test]
fn ready_cohorts_require_all_children_and_keep_the_wake_limit_after_restart() {
    let turn = TurnId(Seq(2));
    let mut ledger = ledger(turn, &[settled(), DelegationState::Running]);
    assert_eq!(ready_cohort(&ledger, false), None);
    let item = ledger.requests[1].assignment.as_mut().unwrap();
    item.status.state = settled();
    assert_eq!(ready_cohort(&ledger, false), Some(turn));
    cohort_mut(&mut ledger, turn).automatic_wakes = LIMITS.wakes_per_cohort;
    assert_eq!(ready_cohort(&ledger, false), None);
    assert_eq!(ready_cohort(&ledger, true), Some(turn));
    for item in ledger
        .requests
        .iter_mut()
        .filter_map(|receipt| receipt.assignment.as_mut())
    {
        item.reported = true;
    }
    assert_eq!(ready_cohort(&ledger, true), None);
}

#[test]
fn in_flight_and_reported_results_take_priority_over_the_manual_wake_limit() {
    let turn = TurnId(Seq(2));
    let mut ledger = ledger(turn, &[settled(), settled()]);
    let id = DelegationId("0".into());
    let other = DelegationId("1".into());
    let delivery = |ledger: &DelegationLedger| result_delivery(ledger, &id);

    assert_eq!(delivery(&ledger), Some(ResultDelivery::Pending));
    cohort_mut(&mut ledger, turn).automatic_wakes = LIMITS.wakes_per_cohort;
    assert_eq!(delivery(&ledger), Some(ResultDelivery::Held));
    ledger.wakes.push(DelegationWake {
        cohort: turn,
        state: WakeState::Claimed,
        delegations: vec![other],
        ..Default::default()
    });
    assert_eq!(delivery(&ledger), Some(ResultDelivery::Held));
    ledger.wakes[0].delegations.push(id.clone());
    assert_eq!(delivery(&ledger), Some(ResultDelivery::Pending));
    ledger.wakes[0].state = WakeState::Dispatched;
    assert_eq!(delivery(&ledger), Some(ResultDelivery::Pending));
    ledger.wakes[0].state = WakeState::Failed;
    let cohort = cohort_mut(&mut ledger, turn);
    cohort.automatic_wakes = 0;
    cohort.manual_delivery = true;
    assert_eq!(delivery(&ledger), Some(ResultDelivery::Held));
    ledger.requests[0].assignment.as_mut().unwrap().reported = true;
    assert_eq!(delivery(&ledger), Some(ResultDelivery::Delivered));
}

fn settled() -> DelegationState {
    DelegationState::Settled {
        result: DelegationResult {
            outcome: DelegationOutcome::Completed,
            excerpt: String::new(),
            truncated: false,
            child_end: Some(Seq(3)),
        },
    }
}

fn ledger(turn: TurnId, states: &[DelegationState]) -> DelegationLedger {
    let requests = states
        .iter()
        .enumerate()
        .map(|(index, state)| {
            let number = index.to_string();
            let id = DelegationId(number.clone());
            let has_child = !matches!(state, DelegationState::AwaitingPermission);
            let selection = DelegationSelection {
                harness: Harness::Codex,
                model: "Prepared".into(),
            };
            DelegationReceipt {
                turn,
                args: Delegate {
                    client_request_id: number.clone(),
                    task: "Check the log".into(),
                    title: None,
                    harness: None,
                    model: None,
                    permission_mode: None,
                },
                reply: None,
                assignment: Some(DelegationAssignment {
                    request: DelegationRequest {
                        assignment: None,
                        effective_mode: None,
                        mode_narrowing: None,
                        id: id.clone(),
                        turn,
                        cohort: turn,
                        client_request_id: number.clone(),
                        tool_call: ToolCallId::new(number.clone()),
                        title: "Review".into(),
                        selection: selection.clone(),
                        requested_mode: PermissionMode::Ask,
                        working_directory: None,
                    },
                    status: DelegationStatus {
                        id,
                        title: "Review".into(),
                        selection,
                        effective_mode: PermissionMode::Ask,
                        state: state.clone(),
                        child: has_child.then(|| ThreadId::new(number)),
                        pending_permissions: Vec::new(),
                    },
                    child_turn: has_child.then_some(turn),
                    permission_at_request: PermissionMode::Ask,
                    reported: false,
                }),
            }
        })
        .collect();
    let mut result = DelegationLedger {
        requests,
        ..DelegationLedger::default()
    };
    cohort_mut(&mut result, turn);
    result
}
