//! Real stdio framing and exit ordering with a replay harness.

use super::*;

#[tokio::test]
async fn a_final_crlf_result_buffered_before_process_exit_completes_the_turn() {
    let chunk = message("Before exit.");
    let result = completed(4);
    let crlf = |step: &Value| {
        let line = step["stdout"].as_str().unwrap().trim_end_matches('\n');
        json!({"stdout":format!("{line}\r\n")})
    };
    let mut replay =
        Replay::start(|project| turn(project, &[crlf(&chunk), crlf(&result), json!({"exit":23})]))
            .await;
    replay.prompt(PROMPT);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    assert_eq!(text(&events), "Before exit.");
}

const RESTART_PROJECT: &str = "AVCODE_REPLAY_RESTART_PROJECT";
const RESTART_TEST: &str = "process::a_restart_stops_a_verified_replay_process_group";

#[tokio::test]
async fn a_restart_stops_a_verified_replay_process_group() {
    if let Some(path) = std::env::var_os(RESTART_PROJECT) {
        leave_replay_running(Path::new(&path)).await;
        // Simulate the engine owner dying without any destructors.
        std::process::exit(0);
    }

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    std::fs::write(path.join("include-child"), "").unwrap();
    let _release = ReleaseReplay(path);
    let lock = crash_replay_owner(path);
    let child = std::fs::File::options()
        .write(true)
        .open(path.join("descendant.lock"))
        .unwrap();
    assert!(matches!(
        child.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    let (engine, _events) = start(config(path)).unwrap();
    let stopped = tokio::time::timeout(Duration::from_secs(1), async {
        while lock.try_lock().is_err() || child.try_lock().is_err() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    stopped.expect("the previous replay process still owned its lock");
    drop(engine);
    assert!(interruption_detail(path).contains("stopped the previous harness process group"));
}

#[tokio::test]
async fn a_restart_leaves_a_mismatched_replay_process_alive_and_records_uncertainty() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let _release = ReleaseReplay(path);
    let lock = crash_replay_owner(path);
    let journal = path.join("threads.sqlite.processes");
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&journal).unwrap()).unwrap();
    saved["records"][0]["identity"]["executable"] = json!([0]);
    std::fs::write(&journal, saved.to_string()).unwrap();

    let (engine, _events) = start(config(path)).unwrap();
    assert!(matches!(
        lock.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    drop(engine);

    assert!(interruption_detail(path).contains("may still hold this harness session"));
    let saved: Value = serde_json::from_slice(&std::fs::read(journal).unwrap()).unwrap();
    assert_eq!(saved["records"], json!([]));
}

#[tokio::test]
async fn unreadable_process_journals_leave_threads_available_without_signalling() {
    use std::os::unix::fs::PermissionsExt;

    for (contents, mode) in [
        (None, 0o644),
        (Some(r#"{"version":2,"records":[]}"#), 0o600),
        (Some(r#"{"version":1,"records":["#), 0o600),
        (Some("invalid JSON"), 0o600),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        let _release = ReleaseReplay(path);
        let lock = crash_replay_owner(path);
        let journal = path.join("threads.sqlite.processes");
        let aside = path.join("threads.sqlite.processes.unreadable");
        std::fs::write(&aside, "previous").unwrap();
        if let Some(contents) = contents {
            std::fs::write(&journal, contents).unwrap();
        }
        std::fs::set_permissions(&journal, std::fs::Permissions::from_mode(mode)).unwrap();
        let unreadable = std::fs::read(&journal).unwrap();

        let (engine, _events) = start(config(path)).unwrap();
        assert!(matches!(
            lock.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(engine);
        assert!(interruption_detail(path).contains("may still hold this harness session"));
        assert!(!journal.exists());
        assert_eq!(std::fs::read(aside).unwrap(), unreadable);
    }
}

#[tokio::test]
async fn an_already_empty_process_group_is_known_to_be_gone() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let release = ReleaseReplay(path);
    let lock = crash_replay_owner(path);
    let journal = path.join("threads.sqlite.processes");
    let saved: Value = serde_json::from_slice(&std::fs::read(&journal).unwrap()).unwrap();
    let pid = saved["records"][0]["pid"].as_i64().unwrap() as i32;
    let group = rustix::process::Pid::from_raw(pid).unwrap();
    drop(release);
    tokio::time::timeout(PATIENCE, async {
        while rustix::process::test_kill_process_group(group) != Err(rustix::io::Errno::SRCH) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(lock.try_lock().is_ok());

    let (engine, _events) = start(config(path)).unwrap();
    drop(engine);
    let detail = interruption_detail(path);
    assert!(detail.contains("had already exited"), "{detail}");
}

fn crash_replay_owner(path: &Path) -> std::fs::File {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", RESTART_TEST, "--nocapture"])
        .env(RESTART_PROJECT, path)
        .status()
        .unwrap();
    assert!(status.success());
    let lock = std::fs::File::options()
        .write(true)
        .open(path.join("replay.lock"))
        .unwrap();
    assert!(matches!(
        lock.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    lock
}

fn interruption_detail(path: &Path) -> String {
    let store = avcode_storage::Store::open(path.join("threads.sqlite")).unwrap();
    let record = store.list_threads().unwrap().pop().unwrap();
    let log = store.read_after(&record.info.id, None).unwrap();
    let detail = log
        .into_iter()
        .find_map(|entry| match entry.event {
            ThreadEvent::TurnEnd {
                reason: StopReason::Interrupted,
                detail,
                ..
            } => detail,
            _ => None,
        })
        .unwrap();
    assert!(detail.contains("restart"));
    detail
}

struct ReleaseReplay<'a>(&'a Path);

impl Drop for ReleaseReplay<'_> {
    fn drop(&mut self) {
        let _ = std::fs::write(self.0.join("release"), "");
        if let Ok(leader) = std::fs::File::options()
            .write(true)
            .open(self.0.join("replay.lock"))
        {
            for _ in 0..50 {
                if leader.try_lock().is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let child = self.0.join("descendant.lock");
        // Only the prepared replay descendant holds this test-owned file.
        if let Ok(file) = std::fs::File::options().write(true).open(&child)
            && matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
            && let Ok(pid) = std::fs::read_to_string(child)
            && let Some(pid) = pid
                .trim()
                .parse::<i32>()
                .ok()
                .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
}

async fn leave_replay_running(path: &Path) {
    let mut steps = vec![json!({"lock": path.join("replay.lock")})];
    if path.join("include-child").exists() {
        steps.push(json!({"spawn_descendant":{
            "path":path.join("descendant.lock"),"ignore_term":false
        }}));
    }
    steps.extend([
        message("Waiting across restart."),
        json!({"wait_file": path.join("release")}),
    ]);
    write_plan(path, &turn(path, &steps));
    let (engine, mut events) = start(config(path)).unwrap();
    engine
        .send(Command::StartThread {
            choice: Default::default(),
            initial_prompt: Some(PROMPT.into()),
            request: RequestId(1),
            driver: DriverSpec::Antigravity,
            parent: None,
            working_directory: Some(path.to_str().unwrap().into()),
            permission_mode: PermissionMode::Ask,
        })
        .unwrap();
    loop {
        let event = next(&mut events).await;
        if matches!(event, EngineEvent::Thread { entry, .. }
            if matches!(entry.event, ThreadEvent::MessageChunk { .. }))
        {
            break;
        }
    }
    // The subprocess exits directly after this function returns.
    std::mem::forget(engine);
}
