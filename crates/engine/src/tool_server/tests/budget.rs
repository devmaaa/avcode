//! Byte budgets for the MCP result bodies and for the engine's added prompt text.

use avcode_events::{
    DelegationAnswer, DelegationCapabilities, DelegationErrorCode as Code, DelegationId,
    DelegationOutcome, DelegationRefusal as Refusal, DelegationResult, DelegationSelection,
    DelegationState, DelegationStatus, DelegationTarget, EngineMessageSource, Harness,
    PendingPermissionSummary, PermissionId, PermissionMode, Seq, StopReason, ThreadEvent, ThreadId,
    ToolCallId, WakeId,
};
use avcode_mcp_bridge::wire;
use serde_json::{Value, json};

use crate::catalogue::MAX_MODELS;
use crate::delegation::{
    policy::{LIMITS, MODEL_ID_BYTES, ResultDelivery, TITLE_CHARS, error, refused},
    result::{AnswerExcerpt, PREFACE, wake_text},
};
use crate::driver::Prompt;

use super::super::{model_result, registration, tools};

const CATALOGUE_BYTES: usize = 1675;
const INITIALIZE_BYTES: usize = 109;
const CAPABILITIES_BYTES: usize = 9931;
const DELEGATED_BYTES: usize = 56;
const STATUS_BYTES: usize = 120;
const CANCELLED_BYTES: usize = 120;
const WAKE_BYTES: usize = 8192;
const WAKE_FRAMING_BYTES: usize = 53;
const WAKE_PREFACE_BYTES: usize = 110;
const ASSIGNMENT_FRAMING_BYTES: usize = 60;
const UNKNOWN_FRAMING_BYTES: usize = 27;

#[test]
fn catalogue_bytes_are_stable() {
    let first = tools::catalog().to_string();
    let second = tools::catalog().to_string();
    assert_eq!(first, second);
    assert_eq!(first, include_str!("catalogue.json"));
}

#[test]
fn context_stays_within_measured_budgets() {
    let (wake, wake_preface, wake_framing) = worst_wake();
    let sizes = [
        (
            "catalogue",
            tools::catalog().to_string().len(),
            CATALOGUE_BYTES,
        ),
        (
            "initialize",
            wire::initialize("2025-11-25").to_string().len(),
            INITIALIZE_BYTES,
        ),
        ("capabilities", capabilities_size(), CAPABILITIES_BYTES),
        (
            "delegated",
            answer_size(DelegationAnswer::Delegated {
                delegation: delegation(DelegationState::Running),
            }),
            DELEGATED_BYTES,
        ),
        (
            "status",
            max_size(statuses().map(|delegation| DelegationAnswer::Status { delegation })),
            STATUS_BYTES,
        ),
        (
            "cancelled",
            max_size(cancelled_states().map(|state| DelegationAnswer::Cancelled {
                delegation: delegation(state),
            })),
            CANCELLED_BYTES,
        ),
        ("wake", wake, WAKE_BYTES),
        ("wake preface", wake_preface, WAKE_PREFACE_BYTES),
        ("wake framing", wake_framing, WAKE_FRAMING_BYTES),
        (
            "assignment framing",
            framed_size(EngineMessageSource::DelegatedAssignment {
                parent: ThreadId::new("parent"),
                delegation: DelegationId("delegation".into()),
                selection: Default::default(),
            }),
            ASSIGNMENT_FRAMING_BYTES,
        ),
        (
            "fallback framing",
            framed_size(EngineMessageSource::Unknown),
            UNKNOWN_FRAMING_BYTES,
        ),
    ];
    within_budget(sizes.into_iter().chain(error_sizes()));
}

fn max_size(answers: impl Iterator<Item = DelegationAnswer>) -> usize {
    answers
        .map(|answer| {
            [
                None,
                Some(ResultDelivery::Delivered),
                Some(ResultDelivery::Pending),
                Some(ResultDelivery::Held),
            ]
            .into_iter()
            .map(|delivery| {
                body_size(&model_result::result_with_delivery(
                    &Ok(answer.clone()),
                    delivery,
                ))
            })
            .max()
            .unwrap()
        })
        .max()
        .unwrap()
}

fn within_budget<'a>(sizes: impl Iterator<Item = (&'a str, usize, usize)>) {
    let failures: Vec<_> = sizes
        .filter(|(_, size, budget)| size > budget)
        .map(|(name, size, budget)| format!("{name}: {size} bytes (budget {budget})"))
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn capabilities_size() -> usize {
    let ceiling = PermissionMode::ALL
        .into_iter()
        .max_by_key(|mode| json!(mode).to_string().len())
        .unwrap();
    let targets = [Harness::Codex, Harness::ClaudeCode, Harness::Antigravity]
        .map(|harness| {
            let models: Vec<_> = (0..MAX_MODELS).map(escaped_model).collect();
            DelegationTarget {
                harness,
                default_model: models.last().unwrap().clone(),
                models,
                permission_modes: PermissionMode::ALL
                    .into_iter()
                    .filter(|mode| *mode <= ceiling)
                    .collect(),
                remaining: LIMITS.per_harness,
            }
        })
        .into();
    let answer = model_result::result(&Ok(DelegationAnswer::Capabilities(
        DelegationCapabilities {
            targets,
            defaults: Some(DelegationSelection {
                harness: Harness::Codex,
                model: escaped_model(MAX_MODELS - 1),
            }),
            permission_ceiling: ceiling,
            limits: LIMITS,
            remaining_root: LIMITS.per_root,
            remaining_app: LIMITS.app_wide,
            remaining_cohort: LIMITS.per_cohort,
            remaining_automatic_wakes: LIMITS.wakes_per_cohort,
        },
    )));
    let payload = super::payload(&answer);
    for target in payload["targets"].as_array().unwrap() {
        let models = target["models"].as_array().unwrap();
        assert_eq!(models.len(), 8);
        assert_eq!(models[0], escaped_model(MAX_MODELS - 1));
        assert_eq!(target["models_omitted"], MAX_MODELS - models.len());
    }
    let size = body_size(&answer);
    assert_eq!(size, CAPABILITIES_BYTES);
    size
}

fn escaped_model(index: usize) -> String {
    // Each byte escapes in JSON. Distinct IDs make the catalogue possible.
    format!("{index:08b}")
        .chars()
        .map(|bit| if bit == '0' { '"' } else { '\\' })
        .chain(std::iter::repeat_n('\\', MODEL_ID_BYTES - 8))
        .collect()
}

fn delegation(state: DelegationState) -> DelegationStatus {
    DelegationStatus {
        id: DelegationId("d".repeat(36)),
        child: Some(ThreadId::new("c".repeat(36))),
        title: "\0".repeat(TITLE_CHARS),
        selection: DelegationSelection {
            harness: Harness::Antigravity,
            model: escaped_model(0),
        },
        effective_mode: PermissionMode::AcceptEdits,
        state,
        pending_permissions: Vec::new(),
    }
}

fn cancelled_states() -> impl Iterator<Item = DelegationState> {
    [
        DelegationState::Stopping,
        DelegationState::Settled {
            result: DelegationResult {
                outcome: DelegationOutcome::Interrupted,
                excerpt: "\0".repeat(2048),
                truncated: false,
                child_end: Some(Seq(u64::MAX)),
            },
        },
        DelegationState::Rejected {
            error: error(Code::PermissionCeiling),
        },
        DelegationState::Unknown,
    ]
    .into_iter()
}

fn statuses() -> impl Iterator<Item = DelegationStatus> {
    let waiting = DelegationStatus {
        pending_permissions: vec![PendingPermissionSummary {
            id: PermissionId::new("permission"),
            tool_call: ToolCallId::new("tool"),
            seq: Seq::FIRST,
            title: "Run tests".into(),
            subagent: None,
            options: Vec::new(),
        }],
        ..delegation(DelegationState::Running)
    };
    cancelled_states()
        .chain([
            DelegationState::Running,
            DelegationState::AwaitingPermission,
        ])
        .map(delegation)
        .chain(std::iter::once(waiting))
}

fn answer_size(answer: DelegationAnswer) -> usize {
    body_size(&model_result::result(&Ok(answer)))
}

fn body_size(result: &Value) -> usize {
    let _ = super::payload(result);
    result["content"][0]["text"].as_str().unwrap().len()
}

fn error_sizes() -> impl Iterator<Item = (&'static str, usize, usize)> {
    let failures = [
        (
            "no_active_turn",
            refused(Code::NoActiveTurn, Refusal::Depth),
            127,
        ),
        (
            "no_active_turn (root inactive)",
            error(Code::NoActiveTurn),
            87,
        ),
        ("not_found", error(Code::NotFound), 96),
        ("request_conflict", error(Code::RequestConflict), 117),
        ("harness_unavailable", error(Code::HarnessUnavailable), 98),
        ("model_unsupported", error(Code::ModelUnsupported), 109),
        ("permission_ceiling", error(Code::PermissionCeiling), 116),
        (
            "permission_ceiling (read only)",
            refused(Code::PermissionCeiling, Refusal::ReadOnly),
            124,
        ),
        ("person_refused", error(Code::PersonRefused), 125),
        (
            "limit_reached",
            refused(Code::LimitReached, Refusal::PerCohort),
            148,
        ),
        (
            "limit_reached (concurrency)",
            refused(Code::LimitReached, Refusal::PerHarness),
            134,
        ),
        (
            "limit_reached (waiting permission queue)",
            refused(Code::LimitReached, Refusal::WaitingLimit),
            136,
        ),
        ("storage_unavailable", error(Code::StorageUnavailable), 134),
        ("unknown", error(Code::Unknown), 101),
    ]
    .into_iter()
    .map(|(name, failure, budget)| {
        (
            name,
            body_size(&model_result::result(&Err(failure))),
            budget,
        )
    });
    failures.chain([
        ("invalid_argument", invalid_argument_size(), 125),
        (
            "unknown answer",
            answer_size(DelegationAnswer::Unknown),
            101,
        ),
        (
            "engine_unavailable",
            body_size(&wire::engine_unavailable(false)),
            100,
        ),
        (
            "engine_unavailable (cancel)",
            body_size(&wire::engine_unavailable(true)),
            112,
        ),
    ])
}

fn invalid_argument_size() -> usize {
    let invalid = [
        (
            registration::DELEGATE,
            json!({"title":"a","assignment":"b","permission_mode":"missing"}),
        ),
        (
            registration::DELEGATE,
            json!({"title":"a","assignment":"b","harness":"missing"}),
        ),
        (
            registration::DELEGATE,
            json!({"title":"a","assignment":"b","model":"x".repeat(MODEL_ID_BYTES + 1)}),
        ),
        (registration::DELEGATE, json!({"title":"a","assignment":""})),
        (
            registration::DELEGATE,
            json!({"title":"字".repeat(TITLE_CHARS + 1),"assignment":"b"}),
        ),
        (
            registration::DELEGATE,
            json!({"title":"a","assignment":"b","request_id":null}),
        ),
        (
            registration::DELEGATE,
            json!({"title":"\0","assignment":"b"}),
        ),
        (registration::STATUS, json!({"delegation_id":null})),
        (registration::CAPABILITIES, json!({"\0":"x"})),
        (registration::CAPABILITIES, json!(null)),
    ]
    .into_iter()
    .map(|(name, arguments)| tools::parse(name, Some(&arguments)).unwrap_err());
    invalid
        .chain(std::iter::once(error(Code::InvalidArgument)))
        .map(|failure| body_size(&model_result::result(&Err(failure))))
        .max()
        .unwrap()
}

fn worst_wake() -> (usize, usize, usize) {
    let mut excerpt = AnswerExcerpt::default();
    excerpt.observe(&ThreadEvent::MessageChunk {
        text: "x".repeat(8192),
    });
    let result = excerpt.finish(StopReason::Interrupted, Some(Seq::FIRST));
    let delegations: Vec<_> = (0..LIMITS.per_cohort)
        .map(|index| DelegationStatus {
            id: DelegationId(format!("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa{index}")),
            child: Some(ThreadId::new(format!(
                "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbb{index}"
            ))),
            ..delegation(DelegationState::Settled {
                result: result.clone(),
            })
        })
        .collect();
    let results: Vec<_> = delegations.iter().map(|row| (row, &result)).collect();
    let text = wake_text(&results);
    assert!(text.starts_with(PREFACE));
    let preface = PREFACE.len();
    let prompt = Prompt {
        text,
        origin: Some(wake_origin()),
    };
    let size = prompt.framed_text().len();
    (size, preface, size - prompt.text.len())
}

fn wake_origin() -> EngineMessageSource {
    EngineMessageSource::DelegationResults {
        wake: WakeId("wake".into()),
        delegations: Vec::new(),
    }
}

fn framed_size(origin: EngineMessageSource) -> usize {
    let prompt = Prompt {
        text: "Body".into(),
        origin: Some(origin),
    };
    prompt
        .framed_text()
        .strip_suffix(&prompt.text)
        .unwrap()
        .len()
}
