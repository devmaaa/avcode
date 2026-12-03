//! Prepared MCP starts and approval callbacks in both delivery orders.

use avcode_events::{
    NativeSubagentItem, PermissionDescription, PermissionId, PermissionIssue, PermissionOption,
    PermissionTarget, RejectionKind, ToolCallId,
};

use super::*;

const ROOT: &str = "turn-1";

fn item(method: &str, thread: &str, turn: &str, id: &str, arguments: &Value) -> Value {
    let status = if method == "item/started" {
        "inProgress"
    } else {
        "completed"
    };
    frame(
        &json!({"method":method,"params":{"threadId":thread,"turnId":turn,
        "item":{"type":"mcpToolCall","id":id,"server":"docs","tool":"write","status":status,
                "arguments":arguments}}}),
    )
}

fn elicitation(rpc: u64, thread: &str, turn: &str) -> Value {
    json!({"id":rpc,"method":"mcpServer/elicitation/request","params":{
        "threadId":thread,"turnId":turn,"serverName":"docs","environmentId":null,
        "mode":"form","_meta":{"codex_approval_kind":"mcp_tool_call"},
        "message":"Allow this call?","requestedSchema":{"type":"object","properties":{}}
    }})
}

fn user_input(rpc: u64, item: &str, question_call: &str) -> Value {
    json!({"id":rpc,"method":"item/tool/requestUserInput","params":{
        "threadId":SESSION,"turnId":ROOT,"itemId":item,"isBlocking":true,"autoResolutionMs":null,
        "questions":[{"id":format!("mcp_tool_call_approval_{question_call}"),"isOther":false,
            "isSecret":false,"options":[{"label":"Allow"},{"label":"Cancel"}]}]
    }})
}

fn form_reply(id: u64, allow: bool) -> Value {
    let result = if allow {
        json!({"action":"accept","content":{}})
    } else {
        json!({"action":"decline","content":null})
    };
    json!({"expect":{"id":id,"result":result}})
}

fn input_reply(id: u64, call: &str, answer: &str) -> Value {
    let question = format!("mcp_tool_call_approval_{call}");
    json!({"expect":{"id":id,"result":{"answers":{(question):{"answers":[answer]}}}}})
}

struct Review {
    id: PermissionId,
    seq: Seq,
    tool: ToolCallId,
    subagent: Option<String>,
    description: PermissionDescription,
    scope: Option<String>,
    options: Vec<PermissionOption>,
}

async fn review(replay: &mut Replay) -> Review {
    loop {
        match replay.event().await {
            ThreadEvent::PermissionRequest {
                id,
                tool_call,
                subagent,
                options,
                target,
                ..
            } => {
                let Some(PermissionTarget::Review {
                    description, scope, ..
                }) = target
                else {
                    panic!("expected permission evidence");
                };
                return Review {
                    id,
                    seq: Seq(replay.seq.0 - 1),
                    tool: tool_call,
                    subagent,
                    description,
                    scope,
                    options,
                };
            }
            ThreadEvent::TurnEnd { .. } => panic!("ended before the permission request"),
            _ => {}
        }
    }
}

impl Review {
    fn waiting(&self) {
        assert!(matches!(
            self.description,
            PermissionDescription::Undescribed {
                reason: PermissionIssue::MissingToolCall,
                ..
            }
        ));
        assert!(
            self.scope
                .as_deref()
                .is_some_and(|text| text.contains("Waiting for the harness"))
        );
    }

    fn decide(&self, replay: &Replay, allow: bool, version: Option<Seq>, request: u64) {
        let kind = if allow {
            PermissionOptionKind::AllowOnce
        } else {
            PermissionOptionKind::RejectOnce
        };
        let option = self
            .options
            .iter()
            .find(|option| option.kind == kind)
            .unwrap()
            .id
            .clone();
        replay
            .engine
            .send(Command::AnswerPermission {
                thread: replay.thread.clone(),
                id: self.id.clone(),
                request: Some(RequestId(request)),
                reviewed_through: version,
                outcome: PermissionOutcome::Selected { option },
            })
            .unwrap();
    }

    async fn evidence(&self, replay: &mut Replay, item: &str, arguments: &Value) -> Seq {
        assert!(self.tool.0.ends_with(item));
        assert_eq!(
            self.description,
            PermissionDescription::Described {
                tool: r#"["docs","write"]"#.into(),
            }
        );
        let request = RequestId(801);
        replay
            .engine
            .send(Command::ReadPermissionReview {
                thread: replay.thread.clone(),
                id: self.id.clone(),
                seq: self.seq,
                request,
            })
            .unwrap();
        loop {
            match next(&mut replay.events).await {
                EngineEvent::PermissionReview {
                    id,
                    version: Some(version),
                    entries,
                    request: got,
                    ..
                } if got == request => {
                    assert_eq!(id, self.id);
                    let raw = entries
                        .into_iter()
                        .rev()
                        .find_map(|entry| match entry.event {
                            ThreadEvent::ToolCall(call)
                            | ThreadEvent::NativeSubagentEntry {
                                item: NativeSubagentItem::ToolCall(call),
                                ..
                            } if call.id == self.tool => call.raw_input,
                            ThreadEvent::ToolCallUpdate(update)
                            | ThreadEvent::NativeSubagentEntry {
                                item: NativeSubagentItem::ToolCallUpdate(update),
                                ..
                            } if update.id == self.tool => update.raw_input,
                            _ => None,
                        })
                        .unwrap();
                    assert_eq!(serde_json::from_str::<Value>(&raw).unwrap(), *arguments);
                    return version;
                }
                EngineEvent::CommandCompleted { .. } => {}
                other => panic!("expected current permission evidence: {other:?}"),
            }
        }
    }
}

async fn rejected(replay: &mut Replay, request: u64, reason: RejectionKind) {
    loop {
        match next(&mut replay.events).await {
            EngineEvent::CommandRejected {
                request: Some(id),
                kind,
                ..
            } if id == RequestId(request) => {
                assert_eq!(kind, reason);
                return;
            }
            EngineEvent::CommandCompleted { .. } => {}
            other => panic!("expected stale permission rejection: {other:?}"),
        }
    }
}

#[tokio::test]
async fn either_early_callback_gets_new_controls_and_needs_the_new_review() {
    let arguments = json!({"query":"prepared","count":2});
    for addressed in [false, true] {
        let callback = if addressed {
            user_input(90, "early-call", "early-call")
        } else {
            elicitation(90, SESSION, ROOT)
        };
        let reply = if addressed {
            input_reply(90, "early-call", "Allow")
        } else {
            form_reply(90, true)
        };
        let mut replay = Replay::start(&[
            turn(3, PROMPT),
            turn_reply(3, ROOT),
            frame(&callback),
            json!({"wait_file":"announce"}),
            item("item/started", SESSION, ROOT, "early-call", &arguments),
            reply,
            turn_end(ROOT, "completed"),
        ])
        .await;
        replay.prompt(PROMPT);
        let old = review(&mut replay).await;
        old.waiting();
        old.decide(&replay, true, Some(old.seq), 800);
        rejected(&mut replay, 800, RejectionKind::PermissionReviewChanged).await;
        std::fs::write(replay.directory.path().join("announce"), []).unwrap();
        let current = review(&mut replay).await;
        assert_ne!(current.id, old.id);
        assert!(current.seq > old.seq);
        old.decide(&replay, true, Some(old.seq), 802);
        rejected(&mut replay, 802, RejectionKind::PermissionNotWaiting).await;
        current.decide(&replay, true, Some(old.seq), 803);
        rejected(&mut replay, 803, RejectionKind::PermissionReviewChanged).await;
        let version = current
            .evidence(&mut replay, "early-call", &arguments)
            .await;
        assert!(version > old.seq);
        current.decide(&replay, true, Some(version), 804);
        assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    }
}

#[tokio::test]
async fn two_calls_of_one_server_each_get_their_own_approval_in_either_order() {
    let first = json!({"query":"one"});
    let second = json!({"query":"two"});
    for early in [false, true] {
        let later_start = item("item/started", SESSION, ROOT, "second", &second);
        let later_request = frame(&elicitation(92, SESSION, ROOT));
        let mut steps = vec![
            turn(3, PROMPT),
            turn_reply(3, ROOT),
            item("item/started", SESSION, ROOT, "first", &first),
            frame(&elicitation(91, SESSION, ROOT)),
            form_reply(91, true),
            item("item/started", SESSION, ROOT, "first", &first),
        ];
        if early {
            steps.extend([later_request, json!({"wait_file":"second"}), later_start]);
        } else {
            steps.extend([later_start, later_request]);
        }
        steps.extend([
            form_reply(92, true),
            frame(&elicitation(93, SESSION, ROOT)),
            form_reply(93, false),
            turn_end(ROOT, "completed"),
        ]);
        let mut replay = Replay::start(&steps).await;
        replay.prompt(PROMPT);
        let first_review = review(&mut replay).await;
        let version = first_review.evidence(&mut replay, "first", &first).await;
        first_review.decide(&replay, true, Some(version), 805);
        if early {
            review(&mut replay).await.waiting();
            std::fs::write(replay.directory.path().join("second"), []).unwrap();
        }
        let second_review = review(&mut replay).await;
        let version = second_review.evidence(&mut replay, "second", &second).await;
        second_review.decide(&replay, true, Some(version), 806);
        let third = review(&mut replay).await;
        third.waiting();
        third.decide(&replay, false, None, 807);
        assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
    }
}

#[tokio::test]
async fn early_approval_waits_for_its_scope_and_child_approval_uses_child_arguments() {
    const CHILD: &str = "linked-child";
    const CHILD_TURN: &str = "child-turn";
    let root_args = json!({"query":"root"});
    let child_args = json!({"query":"child"});
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, ROOT),
        frame(&elicitation(94, SESSION, ROOT)),
        item(
            "item/started",
            SESSION,
            "other-turn",
            "wrong-turn",
            &json!({"query":"old"}),
        ),
        item(
            "item/started",
            "other-thread",
            ROOT,
            "wrong-thread",
            &json!({"query":"foreign"}),
        ),
        frame(&json!({"method":"thread/started","params":{"thread":{
            "id":CHILD,"parentThreadId":SESSION}}})),
        frame(
            &json!({"method":"turn/started","params":{"threadId":CHILD,"turn":{
            "id":CHILD_TURN,"status":"inProgress"}}}),
        ),
        item("item/started", CHILD, CHILD_TURN, "same-id", &child_args),
        item("item/started", SESSION, ROOT, "same-id", &root_args),
        form_reply(94, true),
        frame(&elicitation(95, CHILD, CHILD_TURN)),
        form_reply(95, true),
        turn_end(ROOT, "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    review(&mut replay).await.waiting();
    let root = review(&mut replay).await;
    assert_eq!(root.subagent, None);
    let version = root.evidence(&mut replay, "same-id", &root_args).await;
    root.decide(&replay, true, Some(version), 808);
    let child = review(&mut replay).await;
    assert_eq!(child.subagent.as_deref(), Some(CHILD));
    assert_ne!(child.tool, root.tool);
    let version = child.evidence(&mut replay, "same-id", &child_args).await;
    child.decide(&replay, true, Some(version), 809);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn ended_calls_and_conflicting_callback_evidence_stay_refuse_only() {
    let first = json!({"query":"one"});
    let mut disagreement = elicitation(96, SESSION, ROOT);
    disagreement["params"]["toolName"] = json!("write");
    disagreement["params"]["arguments"] = json!({"query":"different"});
    let mut wrong_tool = elicitation(97, SESSION, ROOT);
    wrong_tool["params"]["_meta"]["tool_name"] = json!("write");
    wrong_tool["params"]["toolName"] = json!("read");
    let mut missing_server = elicitation(106, SESSION, ROOT);
    missing_server["params"]
        .as_object_mut()
        .unwrap()
        .remove("serverName");
    missing_server["params"]["server"] = json!("docs");
    let mut exact = elicitation(98, SESSION, ROOT);
    exact["params"]["toolName"] = json!("write");
    exact["params"]["arguments"] = first.clone();
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, ROOT),
        item("item/started", SESSION, ROOT, "ended", &first),
        item("item/completed", SESSION, ROOT, "ended", &first),
        frame(&user_input(99, "ended", "ended")),
        input_reply(99, "ended", "Cancel"),
        item("item/started", SESSION, ROOT, "active", &first),
        frame(&user_input(100, "active", "different")),
        input_reply(100, "different", "Cancel"),
        frame(&disagreement),
        form_reply(96, false),
        frame(&wrong_tool),
        form_reply(97, false),
        frame(&missing_server),
        form_reply(106, false),
        frame(&exact),
        form_reply(98, true),
        turn_end(ROOT, "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    for request in 810..815 {
        let blocked = review(&mut replay).await;
        assert!(matches!(
            blocked.description,
            PermissionDescription::Undescribed { .. }
        ));
        assert!(
            blocked
                .scope
                .as_deref()
                .is_none_or(|scope| !scope.contains("Waiting for the harness"))
        );
        blocked.decide(&replay, false, None, request);
    }
    let bound = review(&mut replay).await;
    let version = bound.evidence(&mut replay, "active", &first).await;
    bound.decide(&replay, true, Some(version), 815);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn refusing_an_early_callback_prevents_replacement_when_its_call_arrives() {
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, ROOT),
        frame(&elicitation(101, SESSION, ROOT)),
        form_reply(101, false),
        item(
            "item/started",
            SESSION,
            ROOT,
            "late",
            &json!({"query":"prepared"}),
        ),
        turn_end(ROOT, "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    let waiting = review(&mut replay).await;
    waiting.waiting();
    waiting.decide(&replay, false, None, 815);
    let tail = replay.until_end().await;
    assert!(
        !tail
            .iter()
            .any(|event| matches!(event, ThreadEvent::PermissionRequest { .. }))
    );
    assert_eq!(end(&tail, StopReason::Completed), None);
}

#[tokio::test]
async fn a_call_with_a_waiting_approval_cannot_supply_its_neighbors_evidence() {
    let a = json!({"query":"first"});
    let b = json!({"query":"second"});
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, ROOT),
        item("item/started", SESSION, ROOT, "first", &a),
        frame(&elicitation(102, SESSION, ROOT)),
        frame(&elicitation(103, SESSION, ROOT)),
        json!({"wait_file":"neighbor"}),
        item("item/started", SESSION, ROOT, "second", &b),
        form_reply(102, true),
        form_reply(103, true),
        turn_end(ROOT, "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    let first = review(&mut replay).await;
    review(&mut replay).await.waiting();
    std::fs::write(replay.directory.path().join("neighbor"), []).unwrap();
    let second = review(&mut replay).await;
    let a_version = first.evidence(&mut replay, "first", &a).await;
    let b_version = second.evidence(&mut replay, "second", &b).await;
    first.decide(&replay, true, Some(a_version), 816);
    assert!(
        matches!(replay.event().await, ThreadEvent::PermissionResolved { id, .. } if id == first.id)
    );
    second.decide(&replay, true, Some(b_version), 817);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_start_that_matches_two_waiting_callbacks_does_not_describe_either() {
    let args = json!({"query":"prepared"});
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, ROOT),
        frame(&elicitation(104, SESSION, ROOT)),
        frame(&elicitation(105, SESSION, ROOT)),
        item("item/started", SESSION, ROOT, "shared-candidate", &args),
        form_reply(104, false),
        item("item/completed", SESSION, ROOT, "shared-candidate", &args),
        item(
            "item/started",
            SESSION,
            ROOT,
            "later-call",
            &json!({"query":"later"}),
        ),
        frame(&json!({"method":"item/agentMessage/delta","params":{
            "threadId":SESSION,"turnId":ROOT,"itemId":"message","delta":"Later start delivered."
        }})),
        form_reply(105, false),
        turn_end(ROOT, "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    let first = review(&mut replay).await;
    let second = review(&mut replay).await;
    first.waiting();
    second.waiting();
    loop {
        match replay.event().await {
            ThreadEvent::ToolCall(call) if call.id.0.ends_with("shared-candidate") => break,
            ThreadEvent::TurnEnd { .. } => panic!("ended before tool start"),
            _ => {}
        }
    }
    first.decide(&replay, false, None, 818);
    assert!(
        matches!(replay.event().await, ThreadEvent::PermissionResolved { id, .. } if id == first.id)
    );
    loop {
        match replay.event().await {
            ThreadEvent::PermissionRequest { .. } => {
                panic!("a later start replaced an ambiguous review")
            }
            ThreadEvent::MessageChunk { text } if text == "Later start delivered." => break,
            ThreadEvent::TurnEnd { .. } => panic!("ended before later tool start"),
            _ => {}
        }
    }
    second.decide(&replay, false, None, 819);
    let tail = replay.until_end().await;
    assert!(
        !tail
            .iter()
            .any(|event| matches!(event, ThreadEvent::PermissionRequest { .. }))
    );
    assert_eq!(end(&tail, StopReason::Completed), None);
}
