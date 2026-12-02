//! What Copy writes for each state the conversation shows.

use avcode_events::{
    NativeSubagentItem, PermissionId, PermissionOption, PermissionOptionId, PermissionOptionKind,
    PermissionTarget, Question, QuestionId, QuestionOption, QuestionOutcome, QuestionRequest,
    QuestionResponse, Seq, StopReason, SubagentStatus, ThreadEvent, ThreadId, ThreadLogEntry,
    ToolCall, ToolCallContent, ToolCallId, ToolKind, ToolStatus,
};

use super::*;

fn copied(events: Vec<ThreadEvent>) -> String {
    let mut copy = Thread::new(ThreadId::new("copy"));
    for (index, event) in events.into_iter().enumerate() {
        copy.apply(&ThreadLogEntry {
            seq: Seq(index as u64 + 1),
            time_ms: index as u64,
            event,
        });
    }
    copy.take_changed_text();
    thread("Copy", &copy)
}

fn prompt() -> ThreadEvent {
    ThreadEvent::UserMessage {
        text: "Opening marker".into(),
    }
}

fn end() -> ThreadEvent {
    ThreadEvent::TurnEnd {
        reason: StopReason::Completed,
        failure: None,
        detail: None,
        stop_origin: None,
    }
}

fn tool(status: ToolStatus) -> ThreadEvent {
    let mut call = ToolCall::new(ToolCallId::new("t"), "Prepared tool", ToolKind::Read);
    call.status = status;
    call.content.push(ToolCallContent::Text {
        text: "Output received so far".into(),
    });
    ThreadEvent::ToolCall(call)
}

fn permission() -> ThreadEvent {
    ThreadEvent::PermissionRequest {
        id: PermissionId::new("p"),
        tool_call: ToolCallId::new("t"),
        options: vec![PermissionOption {
            id: PermissionOptionId::new("no"),
            label: "Decline".into(),
            kind: PermissionOptionKind::RejectOnce,
        }],
        grant: None,
        subagent: None,
        target: None,
    }
}

fn question() -> ThreadEvent {
    ThreadEvent::QuestionRequested {
        id: QuestionId("q".into()),
        question: QuestionRequest {
            questions: vec![Question {
                key: "name".into(),
                text: "What should the project be named?".into(),
                free_text: true,
                required: true,
                ..Default::default()
            }],
            ..Default::default()
        },
    }
}

#[test]
fn a_waiting_permission_is_copied_as_waiting_and_an_abandoned_one_as_such() {
    let waiting = copied(vec![prompt(), tool(ToolStatus::Pending), permission()]);
    assert!(waiting.contains(PERMISSION_WAITING), "{waiting}");
    assert!(!waiting.contains("No decision recorded"), "{waiting}");
    let ended = copied(vec![
        prompt(),
        tool(ToolStatus::Pending),
        permission(),
        end(),
    ]);
    assert!(!ended.contains(PERMISSION_WAITING), "{ended}");
}

#[test]
fn a_question_is_copied_waiting_and_then_with_its_answer() {
    let waiting = copied(vec![prompt(), question()]);
    assert!(
        waiting.contains("What should the project be named?"),
        "{waiting}"
    );
    assert!(waiting.contains(QUESTION_WAITING), "{waiting}");
    let answered = copied(vec![
        prompt(),
        question(),
        ThreadEvent::QuestionResolved {
            id: QuestionId("q".into()),
            outcome: QuestionOutcome::Answered {
                answers: vec![QuestionResponse {
                    key: "name".into(),
                    text: Some("avcode".into()),
                    ..Default::default()
                }],
            },
        },
    ]);
    assert!(answered.contains("Answered"), "{answered}");
    assert!(answered.contains("> avcode"), "{answered}");
    assert!(!answered.contains(QUESTION_WAITING), "{answered}");
}

#[test]
fn a_running_tool_is_copied_with_the_status_its_card_states() {
    let running = copied(vec![prompt(), tool(ToolStatus::InProgress)]);
    assert!(
        running.contains(
            "Prepared tool

Running
"
        ),
        "{running}"
    );
    let ended = copied(vec![prompt(), tool(ToolStatus::InProgress), end()]);
    assert!(ended.contains("Result not reported"), "{ended}");
    let done = copied(vec![prompt(), tool(ToolStatus::Completed), end()]);
    assert!(
        !done.contains("Running") && !done.contains("not reported"),
        "{done}"
    );
}

#[test]
fn an_open_native_timeline_is_copied_with_its_text_and_marked_running() {
    let native = |item| ThreadEvent::NativeSubagentEntry {
        id: "n".into(),
        item,
        owning_turn_start: None,
    };
    let running = copied(vec![
        prompt(),
        ThreadEvent::Subagent {
            id: "n".into(),
            status: SubagentStatus::Running,
            title: Some("Prepared native".into()),
            parent: None,
            tool_call: None,
        },
        native(NativeSubagentItem::MessageChunk {
            text: "Native-only reply".into(),
        }),
    ]);
    assert!(running.contains("Prepared native"), "{running}");
    assert!(
        running.contains(
            "### Harness

Native-only reply"
        ),
        "{running}"
    );
    assert!(running.contains(STILL_RUNNING), "{running}");
    let announced = copied(vec![
        prompt(),
        ThreadEvent::Subagent {
            id: "n".into(),
            status: SubagentStatus::Completed,
            title: Some("Prepared native".into()),
            parent: None,
            tool_call: None,
        },
    ]);
    assert!(announced.contains(NOT_INCLUDED), "{announced}");
    assert!(!announced.contains(STILL_RUNNING), "{announced}");
}

#[test]
fn binary_change_paths_are_code_spans() {
    let mut call = ToolCall::new(ToolCallId::new("write"), "Write file", ToolKind::Edit);
    call.content.push(ToolCallContent::BinaryDiff {
        path: "[docs](https://example.test)/`asset`.png".into(),
        operation: None,
        old_size_bytes: None,
        new_size_bytes: Some(1000),
    });
    let mut markdown = String::new();
    tool::tool(&mut markdown, &call, ("##", false));
    assert!(markdown.contains("``[docs](https://example.test)/`asset`.png`` · Binary file"));
}

#[test]
fn typed_exit_and_omitted_bytes_win_over_legacy_output() {
    let mut call = ToolCall::new(ToolCallId::new("checks"), "Run checks", ToolKind::Execute);
    call.content = vec![
        ToolCallContent::Terminal {
            output: "first\n".into(),
            exit_code: Some(3),
        },
        ToolCallContent::Text {
            text: "Exit status 3".into(),
        },
        ToolCallContent::Truncated {
            original_bytes: 49000,
            omitted_bytes: Some(32),
        },
    ];
    let mut markdown = String::new();
    tool::tool(&mut markdown, &call, ("##", false));
    assert_eq!(markdown.matches("Exit code 3").count(), 1);
    assert!(!markdown.contains("Exit status 3"));
    assert!(markdown.contains("shortened by 32 bytes"));
    if let Some(ToolCallContent::Terminal { exit_code, .. }) = call.content.first_mut() {
        *exit_code = None;
    }
    markdown.clear();
    tool::tool(&mut markdown, &call, ("##", false));
    assert!(markdown.contains("Exit status 3"));
}

/// An asynchronous question: asked, still waiting after its turn ended.
fn asynchronous_question() -> Vec<ThreadEvent> {
    vec![
        prompt(),
        ThreadEvent::QuestionRequested {
            id: QuestionId("async-question".into()),
            question: QuestionRequest {
                title: Some("Prepared setup".into()),
                questions: vec![Question {
                    key: "where".into(),
                    header: Some("Folder".into()),
                    text: "Which folder?".into(),
                    options: vec![
                        QuestionOption {
                            label: "Local folder".into(),
                            description: Some("Prepared local explanation".into()),
                        },
                        QuestionOption {
                            label: "Other folder".into(),
                            description: None,
                        },
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            },
        },
        end(),
    ]
}

#[test]
fn a_question_waiting_after_its_turn_ended_is_copied_as_waiting_with_its_choices() {
    let waiting = copied(asynchronous_question());
    assert!(waiting.contains(QUESTION_WAITING), "{waiting}");
    assert!(!waiting.contains("Turn ended before"), "{waiting}");
    for shown in [
        "Prepared setup",
        "Folder",
        "Which folder?",
        "Local folder",
        "Prepared local explanation",
        "Other folder",
    ] {
        assert!(waiting.contains(shown), "{shown} missing:\n{waiting}");
    }
    let mut events = asynchronous_question();
    events.push(ThreadEvent::QuestionResolved {
        id: QuestionId("async-question".into()),
        outcome: QuestionOutcome::Answered {
            answers: vec![QuestionResponse {
                key: "where".into(),
                selected: vec!["Local folder".into()],
                text: None,
            }],
        },
    });
    let answered = copied(events);
    assert!(answered.contains("Answered"), "{answered}");
    assert!(answered.contains("> Local folder"), "{answered}");
    assert!(!answered.contains(QUESTION_WAITING), "{answered}");
}

#[test]
fn a_permission_is_copied_with_its_typed_target_and_offered_choices() {
    let mut request = permission();
    if let ThreadEvent::PermissionRequest {
        target, options, ..
    } = &mut request
    {
        *target = Some(PermissionTarget::CommandLine {
            command: "rm -rf prepared/build".into(),
        });
        options.insert(
            0,
            PermissionOption {
                id: PermissionOptionId::new("yes"),
                label: "Run".into(),
                kind: PermissionOptionKind::AllowOnce,
            },
        );
    }
    let text = copied(vec![prompt(), tool(ToolStatus::Pending), request]);
    for shown in [
        "Prepared tool",
        "rm -rf prepared/build",
        "Allow once",
        "Deny once",
    ] {
        assert!(text.contains(shown), "{shown} missing:\n{text}");
    }
    assert!(text.contains(PERMISSION_WAITING), "{text}");
}

#[test]
fn tool_server_notices_are_copied_as_the_view_words_them() {
    let text = copied(vec![
        prompt(),
        ThreadEvent::ToolServerUnavailable,
        ThreadEvent::ToolServerPermissionAllowed {
            tool: "avcode_delegate".into(),
        },
    ]);
    assert!(text.contains(TOOL_SERVER_UNAVAILABLE), "{text}");
    assert!(
        text.contains(&tool_server_allowed("avcode_delegate")),
        "{text}"
    );
}
