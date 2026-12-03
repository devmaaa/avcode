//! Words for each stage recorded by the engine.

use avcode_events::{DelegationWake, WakeDeferral, WakeFailure, WakeState};

pub(crate) fn label(wake: &DelegationWake) -> Option<&'static str> {
    Some(match wake.state {
        WakeState::Claimed => "Results queued for delivery",
        WakeState::Dispatched => "Waiting for the harness to confirm receipt.",
        WakeState::Unconfirmed => {
            "The harness may already have received these results. Resending may give it the results twice."
        }
        WakeState::Delivered => "Results delivered",
        WakeState::Deferred => match wake.deferral {
            Some(WakeDeferral::Restart) => "Results are waiting because avcode restarted.",
            Some(WakeDeferral::Stop) => "Results are waiting because the turn was stopped.",
            Some(WakeDeferral::HarnessUnavailable) => {
                "Results are waiting because the harness is unavailable."
            }
            Some(WakeDeferral::AutomaticWakeLimit) => {
                "Results are waiting because this turn reached its automatic delivery limit."
            }
            _ => "Results are waiting for manual delivery.",
        },
        WakeState::Failed => match wake.failure {
            Some(WakeFailure::DriverFailed) => {
                "Delivery failed because the harness could not start the results turn."
            }
            Some(WakeFailure::MissingAcknowledgement) => {
                "Delivery failed because the harness did not confirm receipt."
            }
            Some(WakeFailure::PermissionMode) => {
                "Delivery failed because the permission mode could not be applied."
            }
            _ => "Delivery failed. The results are still available.",
        },
        WakeState::Unknown => return None,
    })
}
