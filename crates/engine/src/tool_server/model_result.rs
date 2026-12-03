//! Model-facing delegation replies. Durable events keep their own encoding.

use avcode_events::{
    DelegationAnswer, DelegationCapabilities, DelegationError, DelegationErrorCode as Code,
    DelegationOutcome, DelegationRefusal as Refusal, DelegationReply, DelegationState,
    DelegationStatus, PermissionMode,
};
use avcode_mcp_bridge::wire;
use serde_json::{Value, json};

use crate::delegation::policy::ResultDelivery;

const MODELS_PER_HARNESS: usize = 8;

pub(super) fn result(reply: &DelegationReply) -> Value {
    result_with_delivery(reply, None)
}

pub(super) fn result_with_delivery(
    reply: &DelegationReply,
    delivery: Option<ResultDelivery>,
) -> Value {
    match reply {
        Ok(DelegationAnswer::Capabilities(targets)) => {
            wire::tool_result(&capabilities(targets), false)
        }
        Ok(DelegationAnswer::Delegated { delegation }) => {
            wire::tool_result(&json!({"delegation_id":delegation.id}), false)
        }
        Ok(
            DelegationAnswer::Status { delegation } | DelegationAnswer::Cancelled { delegation },
        ) => wire::tool_result(&status(delegation, delivery), false),
        Ok(DelegationAnswer::Unknown) => {
            wire::tool_result(&error(&DelegationError::default()), true)
        }
        Err(failure) => wire::tool_result(&error(failure), true),
    }
}

fn capabilities(capabilities: &DelegationCapabilities) -> Value {
    let ceiling = capabilities.permission_ceiling;
    let mut value = json!({"permission_ceiling":ceiling});
    if ceiling <= PermissionMode::ReadOnly {
        return value;
    }
    if !capabilities.targets.is_empty() {
        let targets: Vec<_> = capabilities
            .targets
            .iter()
            .map(|target| {
                let models: Vec<_> = std::iter::once(&target.default_model)
                    .chain(
                        target
                            .models
                            .iter()
                            .filter(|id| **id != target.default_model),
                    )
                    .take(MODELS_PER_HARNESS)
                    .collect();
                let mut option = json!({
                    "harness":target.harness,
                    "models":models,
                    "remaining":target.remaining,
                });
                let omitted = target.models.len().saturating_sub(models.len());
                if omitted > 0 {
                    option["models_omitted"] = json!(omitted);
                }
                option
            })
            .collect();
        value["targets"] = json!(targets);
    }
    value
}

fn status(delegation: &DelegationStatus, delivery: Option<ResultDelivery>) -> Value {
    match &delegation.state {
        DelegationState::Settled { result } => settled(result.outcome, delivery),
        DelegationState::AwaitingPermission => json!({"state":"awaiting_permission"}),
        DelegationState::Rejected { .. } => json!({"state":"rejected"}),
        DelegationState::Running if !delegation.pending_permissions.is_empty() => {
            json!({"state":"running","waiting_for_permission":true})
        }
        DelegationState::Running => json!({"state":"running"}),
        DelegationState::Stopping => json!({"state":"stopping"}),
        DelegationState::Unknown => json!({"state":"unknown"}),
    }
}

fn settled(outcome: DelegationOutcome, delivery: Option<ResultDelivery>) -> Value {
    let mut value = if outcome == DelegationOutcome::Unknown {
        json!({"state":"settled"})
    } else {
        json!({"outcome":outcome})
    };
    match delivery {
        Some(ResultDelivery::Pending) => value["delivery"] = json!("pending"),
        Some(ResultDelivery::Held) => {
            value["delivery"] = json!("held");
            value["message"] =
                json!("Ask the person to press \"Deliver results now\" after this turn.");
        }
        Some(ResultDelivery::Delivered) | None => {}
    }
    value
}

fn error(failure: &DelegationError) -> Value {
    let message = match (failure.code, failure.refusal) {
        (Code::InvalidArgument, _) => &failure.message,
        (Code::NoActiveTurn, Some(Refusal::Depth)) => {
            "Continue the assignment in this thread because only roots can delegate."
        }
        (Code::NoActiveTurn, _) => "Call delegation tools during an active root turn.",
        (Code::NotFound, _) => "Use a delegation ID returned by avcode_delegate in this thread.",
        (Code::RequestConflict, _) => {
            "Retry with the original arguments or use a new request_id for different work."
        }
        (Code::HarnessUnavailable, _) => "Use avcode_capabilities to choose an available harness.",
        (Code::ModelUnsupported, _) => {
            "Omit model for the default or choose an ID from avcode_capabilities."
        }
        (Code::PermissionCeiling, Some(Refusal::ReadOnly)) => {
            "Continue in this thread because Read only blocks delegation."
        }
        (Code::PermissionCeiling, _) => {
            "Omit permission_mode or retry within the ceiling from avcode_capabilities."
        }
        (Code::PersonRefused, _) => {
            "Continue yourself because the person declined this assignment for the rest of the turn."
        }
        (Code::LimitReached, Some(Refusal::PerCohort)) => {
            "Finish the remaining work yourself because this cohort has reached its delegation limit."
        }
        (Code::LimitReached, _) => {
            "Continue yourself or let outstanding work finish before delegating again."
        }
        (Code::StorageUnavailable, _) => {
            "Continue without delegation and tell the person if a requested stop could not be confirmed."
        }
        (Code::Unknown, _) => {
            "Continue without delegation because avcode could not process the call."
        }
    };
    let mut value = json!({"code":failure.code,"message":message});
    if let Some(refusal) = failure.refusal
        && (failure.code == Code::LimitReached
            || matches!(refusal, Refusal::ReadOnly | Refusal::Depth))
    {
        value["refusal"] = json!(refusal);
    }
    value
}
