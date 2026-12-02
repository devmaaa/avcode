//! Pure delegation admission, cohort selection and error messages.

use avcode_events::{
    Delegate, DelegationError, DelegationErrorCode as Code, DelegationId, DelegationLimits,
    DelegationOverview, DelegationRefusal as Refusal, DelegationState, Harness, PermissionMode,
    TurnId, WakeDeferral,
};
use avcode_storage::{DelegationAssignment, DelegationCohort, DelegationLedger, DelegationReceipt};

pub(crate) const MODEL_ID_BYTES: usize = 200;
pub(crate) const TITLE_CHARS: usize = avcode_events::MAX_THREAD_TITLE_CHARS;

pub(crate) const LIMITS: DelegationLimits = DelegationLimits {
    depth: 1,
    per_root: 3,
    app_wide: 4,
    per_harness: 2,
    per_cohort: 6,
    wakes_per_cohort: 6,
};

pub(crate) fn error(code: Code) -> DelegationError {
    let message = match code {
        Code::InvalidArgument => {
            "Supply a nonempty request ID and task within the tool's size limits."
        }
        Code::NoActiveTurn => "Delegation tools require an active root turn.",
        Code::NotFound => "No such delegation belongs to this thread.",
        Code::RequestConflict => "This request ID was already used with different arguments.",
        Code::HarnessUnavailable => "The selected harness is unavailable for delegation.",
        Code::ModelUnsupported => "The selected harness does not offer this model.",
        Code::PermissionCeiling => "The current permission ceiling does not allow this delegation.",
        Code::PersonRefused => "The person declined this assignment for the rest of this turn.",
        Code::LimitReached => "The engine reached a delegation limit and did not queue a child.",
        Code::StorageUnavailable => "The engine could not save or read the delegation.",
        Code::Unknown => "The engine could not process the delegation.",
    };
    DelegationError {
        code,
        message: message.to_owned(),
        refusal: match code {
            Code::HarnessUnavailable => Some(Refusal::HarnessUnavailable),
            Code::ModelUnsupported => Some(Refusal::ModelUnsupported),
            Code::PermissionCeiling => Some(Refusal::PermissionCeiling),
            Code::PersonRefused => Some(Refusal::Person),
            Code::StorageUnavailable => Some(Refusal::StorageUnavailable),
            _ => None,
        },
    }
}

pub(crate) fn title_limit_error() -> DelegationError {
    DelegationError {
        message: format!("Use a nonempty title of at most {TITLE_CHARS} characters."),
        ..error(Code::InvalidArgument)
    }
}

pub(crate) fn validate(args: &Delegate) -> Result<(), DelegationError> {
    if args
        .title
        .as_ref()
        .is_some_and(|title| title.chars().count() > TITLE_CHARS)
    {
        return Err(title_limit_error());
    }
    if args.client_request_id.trim().is_empty()
        || args.client_request_id.len() > 64
        || args.task.trim().is_empty()
        || args.task.len() > 16 * 1024
        || args
            .model
            .as_ref()
            .is_some_and(|model| model.len() > MODEL_ID_BYTES)
        || args.permission_mode == Some(PermissionMode::Unknown)
        || args.harness == Some(Harness::Unknown)
    {
        return Err(error(Code::InvalidArgument));
    }
    Ok(())
}

pub(crate) fn visible_text(text: &str) -> String {
    text.chars()
        .filter(|&character| visible(character))
        .collect()
}

fn visible(character: char) -> bool {
    (matches!(character, '\n' | '\t') || !character.is_control())
        && !matches!(character, '\u{061c}' | '\u{200e}' | '\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub(crate) fn canonical_task(task: &str) -> String {
    task.chars()
        .filter(|&character| visible(character) && !format_character(character))
        .collect::<String>()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(['.', '!', '?'])
        .trim_end()
        .to_owned()
}

// Unicode format controls, including the reserved member of the U+2060 block.
fn format_character(character: char) -> bool {
    matches!(
        character,
        '\u{ad}'
            | '\u{600}'..='\u{605}'
            | '\u{61c}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{890}'..='\u{891}'
            | '\u{8e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

pub(crate) fn refused_task(receipt: &DelegationReceipt, canonical: &str) -> bool {
    matches!(&receipt.reply, Some(Err(failure)) if failure.refusal == Some(Refusal::Person))
        && canonical_task(&receipt.args.task) == canonical
}

pub(crate) fn child_mode(
    parent: PermissionMode,
    requested: Option<PermissionMode>,
    resolve: impl FnOnce(PermissionMode) -> Option<PermissionMode>,
) -> Result<PermissionMode, DelegationError> {
    let requested = requested.unwrap_or(parent);
    if requested > parent {
        return Err(error(Code::PermissionCeiling));
    }
    resolve(requested)
        .filter(|mode| *mode <= requested)
        .ok_or_else(|| error(Code::PermissionCeiling))
}

#[derive(Default)]
pub(crate) struct Capacity {
    pub root: u8,
    pub app: u8,
    pub harness: u8,
    pub cohort: u8,
}

impl Capacity {
    pub(crate) fn remaining(&self) -> u8 {
        self.root.min(self.app).min(self.harness).min(self.cohort)
    }

    pub(crate) fn check(&self) -> Result<(), DelegationError> {
        for (remaining, cause) in [
            (self.root, Refusal::PerRoot),
            (self.app, Refusal::AppWide),
            (self.harness, Refusal::PerHarness),
            (self.cohort, Refusal::PerCohort),
        ] {
            if remaining == 0 {
                return Err(refused(Code::LimitReached, cause));
            }
        }
        Ok(())
    }
}

pub(crate) fn refused(code: Code, cause: Refusal) -> DelegationError {
    DelegationError {
        refusal: Some(cause),
        ..error(code)
    }
}

pub(crate) fn capacity<'a>(
    root: &DelegationLedger,
    ledgers: impl Iterator<Item = &'a DelegationLedger>,
    cohort: TurnId,
    harness: Harness,
) -> Capacity {
    let mut slots = Capacity {
        root: LIMITS.per_root,
        app: LIMITS.app_wide,
        harness: LIMITS.per_harness,
        cohort: LIMITS.per_cohort,
    };
    for assignment in ledgers
        .flat_map(assignments)
        .filter(|item| is_running(&item.status.state))
    {
        slots.app = slots.app.saturating_sub(1);
        if assignment.status.selection.harness == harness {
            slots.harness = slots.harness.saturating_sub(1);
        }
    }
    for assignment in assignments(root) {
        if is_running(&assignment.status.state) {
            slots.root = slots.root.saturating_sub(1);
        }
        if assignment.request.cohort == cohort && assignment.status.child.is_some() {
            slots.cohort = slots.cohort.saturating_sub(1);
        }
    }
    slots
}

pub(crate) fn is_running(state: &DelegationState) -> bool {
    matches!(state, DelegationState::Running | DelegationState::Stopping)
}

pub(crate) fn assignments(
    ledger: &DelegationLedger,
) -> impl Iterator<Item = &DelegationAssignment> {
    ledger
        .requests
        .iter()
        .filter_map(|receipt| receipt.assignment.as_ref())
}

pub(crate) fn overview(ledger: &DelegationLedger) -> DelegationOverview {
    let mut summary = DelegationOverview::default();
    for assignment in assignments(ledger) {
        summary.unfinished += usize::from(is_running(&assignment.status.state));
        summary.results_waiting += usize::from(
            !assignment.reported
                && matches!(assignment.status.state, DelegationState::Settled { .. }),
        );
    }
    summary.resend_may_repeat = ready_cohort(ledger, true).is_some_and(|cohort| {
        ledger.wakes.iter().any(|wake| {
            wake.cohort == cohort
                && wake.state == avcode_events::WakeState::Unconfirmed
                && assignments(ledger).any(|assignment| {
                    !assignment.reported && wake.delegations.contains(&assignment.status.id)
                })
        })
    });
    summary
}

pub(crate) fn cohort_mut(ledger: &mut DelegationLedger, turn: TurnId) -> &mut DelegationCohort {
    let index = ledger
        .cohorts
        .iter()
        .position(|cohort| cohort.turn == turn)
        .unwrap_or_else(|| {
            let index = ledger.cohorts.len();
            ledger.cohorts.push(DelegationCohort {
                turn,
                automatic_wakes: 0,
                manual_delivery: false,
                manual_reason: None,
            });
            index
        });
    &mut ledger.cohorts[index]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResultDelivery {
    Delivered,
    Pending,
    Held,
}

pub(crate) fn result_delivery(
    ledger: &DelegationLedger,
    id: &DelegationId,
) -> Option<ResultDelivery> {
    let item = assignments(ledger).find(|item| {
        &item.status.id == id && matches!(item.status.state, DelegationState::Settled { .. })
    })?;
    if item.reported {
        return Some(ResultDelivery::Delivered);
    }
    let in_flight = ledger
        .wakes
        .iter()
        .any(|wake| wake.state.in_flight() && wake.delegations.contains(id));
    let held = ledger
        .cohorts
        .iter()
        .any(|cohort| cohort.turn == item.request.cohort && requires_manual_delivery(cohort));
    Some(if held && !in_flight {
        ResultDelivery::Held
    } else {
        ResultDelivery::Pending
    })
}

fn requires_manual_delivery(cohort: &DelegationCohort) -> bool {
    cohort.manual_delivery || cohort.automatic_wakes >= LIMITS.wakes_per_cohort
}

pub(crate) fn ready_cohort(ledger: &DelegationLedger, manual: bool) -> Option<TurnId> {
    ledger
        .cohorts
        .iter()
        .find(|cohort| {
            (manual || !requires_manual_delivery(cohort))
                && !ledger.wakes.iter().any(|wake| wake.state.in_flight())
                && cohort_ready(ledger, cohort.turn)
        })
        .map(|cohort| cohort.turn)
}

pub(crate) fn blocked_cohorts(
    ledger: &DelegationLedger,
) -> impl Iterator<Item = (TurnId, WakeDeferral)> {
    ledger.cohorts.iter().filter_map(|cohort| {
        let reason = if cohort.manual_delivery {
            cohort.manual_reason?
        } else if cohort.automatic_wakes >= LIMITS.wakes_per_cohort {
            WakeDeferral::AutomaticWakeLimit
        } else {
            return None;
        };
        (!ledger.wakes.iter().any(|wake| wake.state.in_flight())
            && cohort_ready(ledger, cohort.turn))
        .then_some((cohort.turn, reason))
    })
}

fn cohort_ready(ledger: &DelegationLedger, cohort: TurnId) -> bool {
    let members = assignments(ledger).filter(|item| item.request.cohort == cohort);
    let mut any_results = false;
    for item in members {
        match item.status.state {
            DelegationState::AwaitingPermission
            | DelegationState::Running
            | DelegationState::Stopping => return false,
            DelegationState::Settled { .. } => any_results |= !item.reported,
            _ => {}
        }
    }
    any_results
}

#[cfg(test)]
mod tests;
