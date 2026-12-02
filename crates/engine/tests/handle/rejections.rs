use std::sync::Arc;

use avcode_engine::{LogError, LogStore, ThreadLog};

use super::*;

#[derive(Debug)]
struct UnwritableLog;

impl LogStore for UnwritableLog {
    fn open(&self, _: &ThreadId) -> Result<Box<dyn ThreadLog>, LogError> {
        Err(LogError::new("cannot open a new thread log"))
    }
}

#[tokio::test]
async fn a_failed_start_save_rejects_the_original_request_as_storage() {
    let (engine, mut events) =
        start(EngineConfig::default().log_store(Arc::new(UnwritableLog))).unwrap();
    let _ = engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(7),
        driver: scripted(MARKDOWN_TOUR),
        parent: None,
        working_directory: None,
        permission_mode: PermissionMode::Ask,
    });
    assert!(matches!(
        next(&mut events).await,
        EngineEvent::CommandRejected {
            thread: None,
            request: Some(RequestId(7)),
            kind: RejectionKind::Storage,
            ..
        }
    ));
}
