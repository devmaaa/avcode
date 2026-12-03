//! Wave 3 Part S probe (temporary): bounded command output at its boundaries.

use super::*;

fn send(translator: &mut Translator, method: &str, mut params: Value) -> Translation {
    params["threadId"] = json!("codex-thread");
    params["turnId"] = json!("turn-1");
    translator.translate(Message::Notification {
        method: method.into(),
        params,
    })
}

/// Independent oracle: the whole normalized output, never trimmed.
fn normalize(input: &str) -> String {
    let mut text = String::new();
    let mut cr = false;
    let mut esc = 0u8; // 0 none, 1 start, 2 csi, 3 osc, 4 osc-end
    for c in input.chars() {
        esc = match esc {
            0 => match c {
                '\u{1b}' => 1,
                '\r' => {
                    cr = true;
                    0
                }
                '\n' => {
                    cr = false;
                    text.push('\n');
                    0
                }
                c if !c.is_control() || c == '\t' => {
                    if std::mem::take(&mut cr) {
                        let start = text.rfind('\n').map_or(0, |i| i + 1);
                        text.truncate(start);
                    }
                    text.push(c);
                    0
                }
                _ => 0,
            },
            1 => match c {
                '[' => 2,
                ']' => 3,
                _ => 0,
            },
            2 if ('@'..='~').contains(&c) => 0,
            2 => 2,
            3 if c == '\u{7}' => 0,
            3 if c == '\u{1b}' => 4,
            3 => 3,
            4 if c == '\\' => 0,
            _ => 3,
        };
    }
    text
}

struct Outcome {
    live: Vec<ToolCallContent>,
    saved_bytes: usize,
    notices: usize,
    settled: Option<Vec<ToolCallContent>>,
}

fn run(deltas: &[String], settle: Option<&str>) -> Outcome {
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let mut running: Option<ToolCall> = None;
    let mut saved_bytes = 0;
    let mut notices = 0;
    let mut settled = None;
    let mut apply = |translation: Translation,
                     running: &mut Option<ToolCall>,
                     settled: &mut Option<Vec<ToolCallContent>>| {
        for event in translation.events {
            if matches!(&event, ThreadEvent::ToolCallUpdate(update) if update.retention.is_some()) {
                continue;
            }
            saved_bytes += serde_json::to_string(&event).unwrap().len();
            match event {
                ThreadEvent::ToolCall(call) => *running = Some(call),
                ThreadEvent::ToolCallUpdate(update) => {
                    if update.content.is_some() && update.terminal_patch.is_none() {
                        *settled = update.content.clone();
                    }
                    running.as_mut().unwrap().apply(&update);
                }
                ThreadEvent::EngineNotice { .. } => notices += 1,
                _ => {}
            }
        }
    };
    for delta in deltas {
        let t = send(
            &mut translator,
            "item/commandExecution/outputDelta",
            json!({"itemId":"cmd","delta":delta}),
        );
        apply(t, &mut running, &mut settled);
    }
    let live = running
        .as_ref()
        .map(|c| c.content.clone())
        .unwrap_or_default();
    match settle {
        Some("completed") => {
            let t = send(
                &mut translator,
                "item/completed",
                json!({"item":{"id":"cmd","type":"commandExecution","status":"completed","exitCode":0}}),
            );
            apply(t, &mut running, &mut settled);
        }
        Some("interrupted") => {
            let t = send(
                &mut translator,
                "turn/completed",
                json!({"turn":{"id":"turn-1","status":"interrupted","items":[]}}),
            );
            apply(t, &mut running, &mut settled);
        }
        _ => {}
    }
    Outcome {
        live,
        saved_bytes,
        notices,
        settled: settled.or_else(|| running.map(|c| c.content).filter(|_| settle.is_some())),
    }
}

fn terminal_text(content: &[ToolCallContent]) -> (String, u64, String) {
    // head, omitted, tail as shown
    let mut parts = Vec::new();
    let mut omitted = 0;
    for item in content {
        match item {
            ToolCallContent::Terminal { output, .. } => parts.push(output.clone()),
            ToolCallContent::TerminalOmitted { omitted_bytes } => omitted += omitted_bytes,
            _ => {}
        }
    }
    match parts.len() {
        0 => (String::new(), omitted, String::new()),
        1 => (String::new(), omitted, parts.remove(0)),
        _ => (parts[0].clone(), omitted, parts[parts.len() - 1].clone()),
    }
}

#[test]
fn interrupted_command_keeps_the_same_output_as_a_settled_command() {
    let deltas: Vec<_> = (0..1024)
        .map(|i| format!("{i:04}{}\n", "x".repeat(4091)))
        .collect();
    let reference = normalize(&deltas.concat());
    for ending in ["completed", "interrupted"] {
        let outcome = run(&deltas, Some(ending));
        assert_eq!(outcome.notices, 1);
        assert!(!outcome.live.is_empty());
        assert!(outcome.saved_bytes < 560 * 1024);
        let (head, omitted, tail) = terminal_text(&outcome.settled.unwrap());
        assert!(reference.starts_with(&head), "{ending}");
        assert!(reference.ends_with(&tail), "{ending}");
        assert_eq!(
            head.len() as u64 + omitted + tail.len() as u64,
            reference.len() as u64,
            "{ending}"
        );
        assert!(omitted > 0, "{ending}");
    }
}

fn record(id: &str) -> avcode_storage::ThreadRecord {
    avcode_storage::ThreadRecord {
        info: avcode_events::ThreadInfo {
            id: avcode_events::ThreadId::new(id),
            parent: None,
            driver: avcode_events::DriverSpec::Scripted {
                script: "tour".into(),
            },
        },
        harness_session_id: None,
        title: "t".into(),
        model: None,
        working_directory: None,
        permission_mode: Default::default(),
        created_at_ms: 1,
        updated_at_ms: 1,
        projection: Default::default(),
    }
}

/// A file written progressively, each update carrying the cumulative change.
#[test]
#[expect(
    clippy::print_stdout,
    reason = "reports the generated edit storage measurement"
)]
fn edit_replacements_have_bounded_disk_usage() {
    let updates: usize = std::env::var("PROBE_UPDATES").map_or(100, |v| v.parse().unwrap());
    let final_bytes: usize =
        std::env::var("PROBE_FILE_KIB").map_or(256, |v| v.parse().unwrap()) * 1024;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let mut store = avcode_storage::Store::open(&path).unwrap();
    let id = avcode_events::ThreadId::new("t");
    store.create_thread(&record("t")).unwrap();
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let mut seq = 0u64;
    let mut encoded = 0usize;
    let mut seed = 7u64;
    let mut body = String::new();
    while body.len() < final_bytes {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        body.push_str(&format!("let value_{seed:x} = compute({});\n", seed % 977));
    }
    let started = std::time::Instant::now();
    let mut trace = Vec::new();
    for step in 1..=updates {
        let upto = body.floor_char_boundary(final_bytes * step / updates);
        let diff: String = body[..upto].lines().map(|l| format!("+{l}\n")).collect();
        let t = send(
            &mut translator,
            "item/fileChange/patchUpdated",
            json!({"itemId":"edit","changes":[{"path":"src/generated.rs","kind":{"type":"add"},"diff":diff}]}),
        );
        for event in t.events {
            if matches!(&event, ThreadEvent::ToolCallUpdate(update)
                if update.retention.is_some() && !update.payload.edit_versions_omitted)
            {
                continue;
            }
            trace.push(event);
        }
    }
    trace.extend(
        send(
            &mut translator,
            "turn/completed",
            json!({"turn":{"id":"turn-1","status":"interrupted","items":[]}}),
        )
        .events,
    );
    for event in trace {
        seq += 1;
        encoded += serde_json::to_string(&event).unwrap().len();
        store
            .append(
                &id,
                &avcode_events::ThreadLogEntry {
                    seq: avcode_events::Seq(seq),
                    time_ms: seq,
                    event,
                },
            )
            .unwrap();
    }
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    let (log, originals): (i64, i64) = conn
        .query_row(
            "SELECT (SELECT sum(length(event_json)) FROM thread_log), (SELECT coalesce(sum(length(event_json)),0) FROM tool_payloads)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let disk_bytes = std::fs::metadata(&path).unwrap().len();
    println!(
        "S4 patch updates={updates} file={} KiB: encoded events {:.1} MiB; stored log {:.1} MiB, originals {:.1} MiB; file {:.1} MiB; {:?}",
        final_bytes / 1024,
        encoded as f64 / 1048576.0,
        log as f64 / 1048576.0,
        originals as f64 / 1048576.0,
        disk_bytes as f64 / 1048576.0,
        started.elapsed()
    );
    assert!(disk_bytes < (final_bytes + (1 << 20)) as u64);
}

#[test]
fn each_file_approval_keeps_its_own_exact_saved_replacement() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = avcode_storage::Store::open(directory.path().join("threads.sqlite")).unwrap();
    let thread = avcode_events::ThreadId::new("t");
    store.create_thread(&record("t")).unwrap();
    let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
    let mut versions = Vec::new();
    let mut seq = 0;
    for mark in ["permission one", "permission two"] {
        let mut expected = Value::Null;
        for step in 0..3 {
            let diff = format!("{mark} {step} 🦀\r\n{}", "let value = 1;\n".repeat(30_000));
            expected = json!([{"path":"edit.rs","kind":{"type":"add"},"diff":diff}]);
            send(
                &mut translator,
                "item/fileChange/patchUpdated",
                json!({"itemId":"edit","changes":expected}),
            );
        }
        let approval = translator.translate(Message::Request {
            id: RequestId::Text(mark.into()),
            method: "item/fileChange/requestApproval".into(),
            params: json!({"threadId":"codex-thread","turnId":"turn-1","itemId":"edit"}),
        });
        assert!(matches!(approval.action, Some(Action::Approve(_))));
        let [ThreadEvent::ToolCallUpdate(update)] = &approval.events[..] else {
            panic!("missing saved evidence before {mark}");
        };
        assert!(update.retention.is_none());
        seq += 1;
        let source = avcode_events::Seq(seq);
        store
            .append(
                &thread,
                &avcode_events::ThreadLogEntry {
                    seq: source,
                    time_ms: seq,
                    event: approval.events.into_iter().next().unwrap(),
                },
            )
            .unwrap();
        versions.push((source, expected));
    }
    for (source, expected) in versions {
        let review = store.read_tool_review(&thread, source).unwrap();
        assert_eq!(
            review.raw_input.as_deref(),
            Some(expected.to_string().as_str())
        );
        let content = review.content.unwrap();
        let [ToolCallContent::Diff(diff)] = &content[..] else {
            panic!("missing saved diff");
        };
        assert_eq!(
            diff.new_text.as_bytes(),
            expected[0]["diff"].as_str().unwrap().as_bytes()
        );
    }
}

#[test]
fn a_native_command_keeps_its_tail_on_interruption_and_disconnection() {
    use avcode_events::NativeSubagentItem;

    let deltas: Vec<_> = (0..256)
        .map(|i| format!("{i:04} {}\n", "🦀".repeat(1024)))
        .collect();
    let whole = deltas.concat();
    for protocol_ending in [true, false] {
        let mut translator = Translator::new("codex-thread".into(), "turn-1".into());
        translator.route(
            "thread/started",
            &json!({
                "thread": {"id":"child","parentThreadId":"codex-thread"},
            }),
        );
        for delta in &deltas {
            translator.route(
                "item/commandExecution/outputDelta",
                &json!({
                    "threadId":"child","turnId":"child-turn","itemId":"cmd","delta":delta,
                }),
            );
        }
        let events = if protocol_ending {
            translator
                .route(
                    "turn/completed",
                    &json!({
                        "threadId":"child","turn":{"id":"child-turn","status":"interrupted"},
                    }),
                )
                .events
        } else {
            translator.finish_disconnected(StopReason::Cancelled)
        };
        let content = events
            .iter()
            .find_map(|event| match event {
                ThreadEvent::NativeSubagentEntry {
                    id,
                    item: NativeSubagentItem::ToolCallUpdate(update),
                    ..
                } if id == "child" && update.status == Some(ToolStatus::Stopped) => {
                    update.content.as_deref()
                }
                _ => None,
            })
            .unwrap();
        let (head, omitted, tail) = terminal_text(content);
        assert!(whole.starts_with(&head));
        assert!(whole.ends_with(&tail));
        assert!(omitted > 0);
        assert_eq!(head.len() + omitted as usize + tail.len(), whole.len());
    }
}
