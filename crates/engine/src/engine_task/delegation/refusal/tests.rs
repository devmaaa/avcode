use avcode_events::{PermissionId, PermissionOutcome, Seq};

use super::*;
use crate::delegation::policy::refused_task;

fn at(seq: u64, event: ThreadEvent) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(seq),
        time_ms: seq,
        event,
    }
}

fn asked(id: &str, call: &str) -> ThreadEvent {
    ThreadEvent::PermissionRequest {
        id: PermissionId::new(id),
        tool_call: ToolCallId::new(call),
        options: Vec::new(),
        grant: None,
        subagent: None,
        target: None,
    }
}

fn resolved(id: &str, by: PermissionResolver) -> ThreadEvent {
    ThreadEvent::PermissionResolved {
        id: PermissionId::new(id),
        outcome: PermissionOutcome::Cancelled,
        by,
    }
}

/// A launch refused because 64 requests were waiting is a capacity error
/// the model may retry, never the person's refusal for the rest of the turn.
#[test]
fn a_launch_refused_at_the_waiting_limit_is_capacity_not_the_person() {
    let launch = ToolCallId::new("launch");
    let entries = [
        at(2, asked("p2", "other")),
        at(
            3,
            ThreadEvent::PermissionDeclinedAtLimit {
                tool_call: launch.clone(),
                subagent: None,
            },
        ),
        at(4, resolved("p2", PermissionResolver::Person)),
    ];
    let cause = refusal_cause(&entries, &launch);
    assert_eq!(cause, Refusal::WaitingLimit);
    let failure = refusal_error(cause);
    assert_eq!(failure.code, Code::LimitReached);
    assert_eq!(failure.refusal, Some(Refusal::WaitingLimit));
    let receipt = DelegationReceipt {
        reply: Some(Err(failure)),
        ..Default::default()
    };
    assert!(
        !refused_task(&receipt, ""),
        "no same-turn refusal of the task"
    );
}

#[test]
fn the_person_and_the_mode_keep_their_causes() {
    let launch = ToolCallId::new("launch");
    let by_person = [
        at(2, asked("p2", "launch")),
        at(3, resolved("p2", PermissionResolver::Person)),
    ];
    assert_eq!(refusal_cause(&by_person, &launch), Refusal::Person);
    assert_eq!(refusal_error(Refusal::Person).code, Code::PersonRefused);
    let by_mode = [
        at(2, asked("p2", "launch")),
        at(3, resolved("p2", PermissionResolver::Mode)),
    ];
    assert_eq!(refusal_cause(&by_mode, &launch), Refusal::ReadOnly);
    assert_eq!(
        refusal_error(Refusal::ReadOnly).code,
        Code::PermissionCeiling
    );
    // A later request for the same call, after an earlier decline, is what
    // the refusal answers.
    let asked_again = [
        at(
            2,
            ThreadEvent::PermissionDeclinedAtLimit {
                tool_call: launch.clone(),
                subagent: None,
            },
        ),
        at(3, asked("p3", "launch")),
        at(4, resolved("p3", PermissionResolver::Person)),
    ];
    assert_eq!(refusal_cause(&asked_again, &launch), Refusal::Person);
}
