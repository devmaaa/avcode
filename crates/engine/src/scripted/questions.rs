//! Prepared questions for the app and tests.

use std::time::Duration;

use avcode_events::{
    Delegate, DelegationCall, Harness, Question, QuestionOption, QuestionRequest, SubagentStatus,
    ThreadEvent,
};

use crate::driver::Turn;
use crate::question_notice::QuestionProblem;

use super::{Script, ScriptDelegation, ScriptStep, ScriptTool};

#[cfg(test)]
pub(crate) mod testing;

pub(crate) const CHILD: &str = "question-assignment";
pub(crate) const MODEL: &str = "prepared-question";

const BEAT: Duration = Duration::from_millis(130);

impl Script {
    pub fn ask_question(mut self, after: Duration, question: QuestionRequest) -> Self {
        self.steps.push(ScriptStep::Question {
            after,
            question,
            withdraw_after: None,
        });
        self
    }
}

pub(super) fn script(name: &str) -> Script {
    match name {
        "question-options" => Script::new().ask_question(BEAT, request(vec![database()])),
        "question-group" => Script::new().ask_question(
            BEAT,
            request(vec![
                database(),
                Question {
                    key: "project".into(),
                    text: "What should we call the project?".into(),
                    free_text: true,
                    required: true,
                    ..Question::default()
                },
            ]),
        ),
        "question-multi-select" => Script::new().ask_question(
            BEAT,
            request(vec![Question {
                key: "checks".into(),
                text: "Which checks should run?".into(),
                options: options(["Tests", "Formatting", "Lint"]),
                multi_select: true,
                free_text: true,
                required: true,
                ..Question::default()
            }]),
        ),
        "question-withdrawn" => Script {
            steps: vec![ScriptStep::Question {
                after: BEAT,
                question: request(vec![database()]),
                withdraw_after: Some(Duration::from_secs(3)),
            }],
            ..Script::default()
        },
        "question-secret" => {
            Script::new().emit(BEAT, QuestionProblem::Secret.notice("Codex", None))
        }
        "question-native" => native(),
        "question-delegated" => delegated(),
        CHILD => Script::new().ask_question(BEAT, request(vec![database()])),
        _ => Script::new(),
    }
}

fn request(questions: Vec<Question>) -> QuestionRequest {
    QuestionRequest {
        questions,
        ..QuestionRequest::default()
    }
}

fn database() -> Question {
    Question {
        key: "database".into(),
        header: Some("Database".into()),
        text: "Which database should the project use?".into(),
        options: options(["Postgres", "SQLite"]),
        required: true,
        ..Question::default()
    }
}

fn options<const N: usize>(labels: [&str; N]) -> Vec<QuestionOption> {
    labels
        .into_iter()
        .map(|label| QuestionOption {
            label: label.into(),
            description: None,
        })
        .collect()
}

fn native() -> Script {
    let question = QuestionRequest {
        subagent: Some("schema-review".into()),
        ..request(vec![database()])
    };
    Script::new()
        .emit(BEAT, native_status(SubagentStatus::Running))
        .ask_question(BEAT, question)
        .emit(BEAT, native_status(SubagentStatus::Completed))
}

fn native_status(status: SubagentStatus) -> ThreadEvent {
    ThreadEvent::Subagent {
        id: "schema-review".into(),
        title: Some("Review the schema".into()),
        status,
        parent: None,
        tool_call: None,
    }
}

fn delegated() -> Script {
    Script::new()
        .delegation(ScriptDelegation::Submit {
            bind: "schema-review".into(),
            tool: ScriptTool::Call(DelegationCall::Delegate(Delegate {
                client_request_id: "schema-review".into(),
                task: "Confirm which database to use for the schema.".into(),
                title: Some("Review the schema".into()),
                harness: Some(Harness::Codex),
                model: Some(MODEL.into()),
                permission_mode: None,
            })),
        })
        .delegation(ScriptDelegation::Report {
            bind: "schema-review".into(),
        })
        .on_wake(Script::new())
}

pub(super) async fn play(
    turn: &Turn,
    question: &QuestionRequest,
    withdraw_after: Option<Duration>,
) -> bool {
    let key = "scripted-question";
    let reply = turn.request_question(key.into(), question.clone());
    tokio::pin!(reply);
    if let Some(delay) = withdraw_after {
        tokio::select! {
            biased;
            () = turn.cancelled() => return false,
            _ = &mut reply => return true,
            () = tokio::time::sleep(delay) => turn.withdraw_question(key.into()),
        }
    }
    tokio::select! {
        biased;
        () = turn.cancelled() => false,
        _ = reply => true,
    }
}
