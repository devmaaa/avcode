//! Claude's result vocabulary and its distinction between turn token totals
//! and the context consumed by the latest model request.

use avcode_events::{StopReason, ThreadEvent, Usage, UsageLimits, UsageWindow};
use serde_json::Value;

use super::{Notice, Translation, inspect_fields, string};

#[derive(Debug, Default)]
pub(super) struct UsageState {
    model: Option<String>,
    input: Option<u64>,
    output: Option<u64>,
    context_used: Option<u64>,
}

impl UsageState {
    pub(super) fn observe<'a>(&mut self, message: &'a Value) -> Option<&'a str> {
        if synthetic(message) {
            return None;
        }
        let updated_model = string(message, "model")
            .filter(|model| !model.is_empty() && model.len() <= 512)
            .filter(|model| Some(*model) != self.model.as_deref());
        if let Some(model) = updated_model {
            self.model = Some(model.to_owned());
            self.context_used = None;
        }
        let usage = &message["usage"];
        update(&mut self.input, usage["input_tokens"].as_u64());
        update(&mut self.output, usage["output_tokens"].as_u64());
        let context = [
            "input_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        ]
        .into_iter()
        .filter_map(|field| usage[field].as_u64())
        .reduce(u64::saturating_add);
        update(&mut self.context_used, context);
        updated_model
    }

    pub(super) fn observe_delta(&mut self, usage: &Value, out: &mut Translation) {
        inspect_fields(usage, "stream usage", USAGE_FIELDS, out);
        update(&mut self.output, usage["output_tokens"].as_u64());
    }

    pub(super) fn result(&self, frame: &Value, out: &mut Translation) -> Option<Usage> {
        let totals = &frame["usage"];
        inspect_fields(totals, "turn usage", USAGE_FIELDS, out);
        let models = &frame["modelUsage"];
        let current_model = match &self.model {
            Some(model) => models.get(model),
            None => single_model_usage(models),
        };
        let context_size = current_model.and_then(|usage| usage["contextWindow"].as_u64());
        let usage = Usage {
            input_tokens: totals["input_tokens"].as_u64().or(self.input),
            output_tokens: totals["output_tokens"].as_u64().or(self.output),
            total_tokens: None,
            context_used: self.context_used,
            context_size,
        };
        (usage != Usage::default()).then_some(usage)
    }
}

fn single_model_usage(models: &Value) -> Option<&Value> {
    let mut rows = models
        .as_object()?
        .iter()
        .filter(|(id, _)| *id != "<synthetic>");
    let (_, usage) = rows.next()?;
    rows.next().is_none().then_some(usage)
}

fn update(slot: &mut Option<u64>, value: Option<u64>) {
    if value.is_some() {
        *slot = value;
    }
}

const USAGE_FIELDS: &[&str] = &[
    "input_tokens",
    "output_tokens",
    "cache_read_input_tokens",
    "cache_creation_input_tokens",
    "cache_creation",
    "inference_geo",
    "iterations",
    "output_tokens_details",
    "service_tier",
    "speed",
    "server_tool_use",
    "fallback_credit",
];

pub(super) fn synthetic(message: &Value) -> bool {
    message["model"] == "<synthetic>"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ApiFailure {
    Authentication,
    Model,
    Limit,
    Temporary,
    Overloaded,
    Unspecified,
}

impl ApiFailure {
    pub(super) fn from_assistant(frame: &Value) -> Self {
        match string(frame, "error") {
            Some("authentication_failed") => Self::Authentication,
            Some("model_not_found") => Self::Model,
            Some("rate_limit") => Self::Limit,
            _ => Self::from_status(frame).unwrap_or(Self::Unspecified),
        }
    }

    fn from_status(frame: &Value) -> Option<Self> {
        match frame["api_error_status"].as_u64()? {
            401 => Some(Self::Authentication),
            404 => Some(Self::Model),
            429 => Some(Self::Limit),
            529 => Some(Self::Overloaded),
            500..=599 => Some(Self::Temporary),
            400..=499 => Some(Self::Unspecified),
            _ => None,
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Authentication => {
                "Claude Code is not signed in or could not authenticate. Open Claude Code, check your sign-in, then resend your message."
            }
            Self::Model => {
                "Claude Code could not use the requested model. Check the model selected in Claude Code, then resend your message."
            }
            Self::Limit => {
                "Claude Code reached a usage limit. Wait for it to reset or check your usage in Claude Code."
            }
            Self::Temporary => {
                "Claude Code could not reach the model after retrying. Try again in a moment."
            }
            Self::Overloaded => {
                "Claude Code's model is temporarily overloaded. Try again in a moment."
            }
            Self::Unspecified => {
                "Claude Code reported a turn error. Check Claude Code and resend your message."
            }
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct ProviderStatus {
    limit_rejected: bool,
    resets_at: Option<u64>,
    retry_status: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::claude) struct ApiRetry {
    pub attempt: u64,
    pub total: u64,
    pub delay: u64,
    pub status: Option<u64>,
}

impl ProviderStatus {
    pub(super) fn rate_limit(&mut self, frame: &Value) {
        let info = &frame["rate_limit_info"];
        self.limit_rejected = info["status"] == "rejected"
            && (info["overageStatus"] != "allowed" || info["rateLimitType"] == "overage");
        self.resets_at = if self.limit_rejected {
            info["resetsAt"].as_u64()
        } else {
            None
        };
    }

    pub(super) fn retry(&mut self, frame: &Value) -> Option<ApiRetry> {
        self.retry_status = frame["error_status"].as_u64();
        Some(ApiRetry {
            attempt: frame["attempt"].as_u64()?,
            total: frame["max_retries"].as_u64()?,
            delay: frame["retry_delay_ms"].as_u64()?,
            status: self.retry_status,
        })
    }

    fn failure(&self, frame: &Value, assistant_error: Option<ApiFailure>) -> Option<ApiFailure> {
        ApiFailure::from_status(frame)
            .or(assistant_error)
            .or_else(|| {
                let failed = frame["terminal_reason"] == "api_error"
                    || frame["is_error"] == true
                    || frame["subtype"] == "error_during_execution";
                failed.then(|| {
                    if string(frame, "result").is_some_and(signed_out_diagnostic) {
                        return ApiFailure::Authentication;
                    }
                    match self.retry_status {
                        _ if self.limit_rejected => ApiFailure::Limit,
                        Some(429) => ApiFailure::Limit,
                        Some(529) => ApiFailure::Overloaded,
                        Some(500..=599) => ApiFailure::Temporary,
                        _ => ApiFailure::Unspecified,
                    }
                })
            })
    }

    fn limit_window(&self) -> Option<ThreadEvent> {
        Some(ThreadEvent::UsageLimits(UsageLimits {
            primary: Some(UsageWindow {
                reset_at_ms: Some(self.resets_at?.checked_mul(1_000)?),
                ..UsageWindow::default()
            }),
            secondary: None,
        }))
    }
}

pub(super) fn stop(
    frame: &Value,
    assistant_error: Option<ApiFailure>,
    provider: &ProviderStatus,
    out: &mut Translation,
) -> (StopReason, Option<crate::driver::DriverError>) {
    let subtype = string(frame, "subtype");
    let terminal = string(frame, "terminal_reason");
    let failure = provider.failure(frame, assistant_error);
    let reason = match (subtype, string(frame, "stop_reason"), terminal) {
        (
            _,
            _,
            Some("interrupted" | "aborted" | "aborted_streaming" | "aborted_tools" | "cancelled"),
        )
        | (Some("error_interrupted"), _, _) => StopReason::Cancelled,
        (Some("error_max_turns"), _, _) => StopReason::MaxTurnRequests,
        (_, Some("model_context_window_exceeded"), _) => StopReason::ContextWindowExceeded,
        (_, Some("max_tokens"), _) => StopReason::MaxTokens,
        _ if failure == Some(ApiFailure::Limit) => StopReason::UsageLimit,
        _ if failure.is_some() => StopReason::Failed,
        (_, Some("refusal"), _) => StopReason::Refusal,
        (Some("success"), _, _) => StopReason::Completed,
        (
            Some(
                "error_during_execution"
                | "error_max_budget_usd"
                | "error_max_structured_output_retries",
            ),
            _,
            _,
        ) => StopReason::Failed,
        _ => {
            out.notices.push(Notice::UnknownMessage("result subtype"));
            if frame["is_error"] == false && frame["stop_reason"] == "end_turn" {
                StopReason::Completed
            } else {
                StopReason::Failed
            }
        }
    };
    if reason == StopReason::UsageLimit {
        out.events.extend(provider.limit_window());
    }
    let detail = (reason == StopReason::Failed).then(|| {
        out.notices.push(Notice::ProviderFailure);
        let failure = failure.unwrap_or(ApiFailure::Unspecified);
        let kind =
            (failure == ApiFailure::Authentication).then_some(avcode_events::TurnFailure::SignIn);
        crate::driver::DriverError::classified(failure.detail(), kind)
    });
    (reason, detail)
}

pub(in crate::claude) fn signed_out_diagnostic(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("Not logged in · Please run /login")
        || text.starts_with("Unauthorized. Please run /login")
}
