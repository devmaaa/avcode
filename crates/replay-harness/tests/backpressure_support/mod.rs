use serde_json::{Value, json};

pub(super) fn large_prompt() -> String {
    // The engine accepts up to 256 KiB of text. These control characters
    // expand the JSON input to over 1.5 MiB, well past a pipe buffer.
    "\u{1}".repeat(avcode_events::MAX_PROMPT_BYTES - 1) + "x"
}

pub(super) fn repeat(frame: &Value, count: usize) -> Value {
    json!({"repeat":{"text":frame["stdout"],"count":count}})
}

pub(super) fn close_during_write() -> [Value; 4] {
    [
        json!({"lock":"partial.lock"}),
        json!({"read_input_prefix":4096}),
        json!("close_input"),
        json!({"wait_file":"release-partial"}),
    ]
}

pub(super) async fn assert_retired(directory: &std::path::Path) {
    let lock = std::fs::File::options()
        .write(true)
        .open(directory.join("partial.lock"))
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while lock.try_lock().is_err() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[allow(dead_code)]
pub(super) async fn assert_incomplete_then_completed(events: &mut avcode_engine::EngineEvents) {
    use avcode_events::{EngineEvent, StopReason, ThreadEvent};
    let mut incomplete = false;
    let mut saved_prefix = false;
    let mut following_frame = false;
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            if let EngineEvent::Thread { entry, .. } = events.recv().await.unwrap() {
                match entry.event {
                    ThreadEvent::ThoughtChunk { text } if text == "thought" => saved_prefix = true,
                    ThreadEvent::MessageChunk { text } if text == "p" => saved_prefix = true,
                    ThreadEvent::MessageChunk { text } if text == "after over-cap frame" => {
                        assert!(incomplete);
                        following_frame = true;
                    }
                    ThreadEvent::EngineNotice { text } if text.contains("output is incomplete") => {
                        assert!(saved_prefix);
                        assert!(!incomplete);
                        incomplete = true;
                    }
                    ThreadEvent::TurnEnd { reason, detail, .. } => {
                        assert_eq!(reason, StopReason::Completed, "{detail:?}");
                        assert!(incomplete && following_frame);
                        return;
                    }
                    _ => {}
                }
            }
        }
    })
    .await
    .unwrap();
}
