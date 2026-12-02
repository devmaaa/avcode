//! Kill a prepared app process at the durable first-message boundaries.

use std::path::PathBuf;
use std::process::{Command as Process, Stdio};
use std::time::{Duration, Instant};

use avcode_events::{Command, EngineEvent, ReplayPage, RequestId, ThreadEvent};

use super::*;

const CASE: &str = "AVCODE_DRAFT_CRASH_CASE";
const DIRECTORY: &str = "AVCODE_DRAFT_CRASH_DIRECTORY";
const WORKER: &str = "composer::drafts::tests::crash::crash_worker";
const BEFORE_DISPATCH: &str = "before-dispatch";
const BEFORE_ENGINE_COMMIT: &str = "before-engine-commit";
const BEFORE_HANDOFF: &str = "before-handoff";
const BEFORE_DRAFT_COMMIT: &str = "before-draft-commit";
const AFTER_HANDOFF: &str = "after-handoff";

#[test]
fn crash_worker() -> io::Result<()> {
    let Ok(case) = std::env::var(CASE) else {
        return Ok(());
    };
    let directory = PathBuf::from(std::env::var_os(DIRECTORY).unwrap());
    let (engine, mut events, mut drafts) = open_workspace(&directory)?;
    let place = Place::new(None, None);
    let id = Engine::new_thread_id();
    drafts.set_first(&place, "prepared first message", settings());
    drafts.record_start(&place, id.clone())?;
    fs::write(directory.join("started-id"), id.as_str())?;
    let mut blocker = None;
    if case == BEFORE_ENGINE_COMMIT {
        blocker = Some(block_writes(directory.join("threads.sqlite3")));
    }
    if case != BEFORE_DISPATCH {
        dispatch(&engine, &id);
    }
    if [BEFORE_HANDOFF, BEFORE_DRAFT_COMMIT, AFTER_HANDOFF].contains(&case.as_str()) {
        wait_for(
            &mut events,
            |event| matches!(event, EngineEvent::ThreadStarted { thread, .. } if thread.id == id),
        );
    }
    if case == BEFORE_DRAFT_COMMIT {
        blocker = Some(block_writes(directory.join("drafts.sqlite3")));
    }
    if case == BEFORE_DRAFT_COMMIT || case == AFTER_HANDOFF {
        drafts.finish_start(&place, &id);
    }
    if case == AFTER_HANDOFF {
        drafts.flush()?;
    }
    fs::write(directory.join("ready"), b"ready")?;
    std::thread::park();
    drop(blocker);
    Ok(())
}

#[test]
fn restart_reconciles_every_first_message_crash_boundary() -> io::Result<()> {
    for case in [
        BEFORE_DISPATCH,
        BEFORE_ENGINE_COMMIT,
        BEFORE_HANDOFF,
        BEFORE_DRAFT_COMMIT,
        AFTER_HANDOFF,
    ] {
        let directory = tempfile::tempdir()?;
        kill_at(case, directory.path())?;
        let id = ThreadId::new(fs::read_to_string(directory.path().join("started-id"))?);
        let (engine, mut events, mut drafts) = open_workspace(directory.path())?;
        let place = Place::new(None, None);
        let existed = [BEFORE_HANDOFF, BEFORE_DRAFT_COMMIT, AFTER_HANDOFF].contains(&case);
        assert_eq!(drafts.first_locked(&place), case != AFTER_HANDOFF, "{case}");
        let ids = list(&engine, &mut events);
        assert_eq!(
            ids,
            if existed { vec![id.clone()] } else { vec![] },
            "{case}"
        );
        drafts.reconcile_starts(|id| ids.contains(id));
        drafts.flush()?;
        if existed {
            assert!(drafts.first(&place).is_none(), "{case}");
            assert!(drafts.get(&id).is_empty(), "{case}");
            assert_opening(&engine, &mut events, &id);
        } else {
            let first = drafts.first(&place).unwrap();
            assert_eq!(first.start, Start::NotSent, "{case}");
            assert_eq!(first.text, "prepared first message", "{case}");
            assert!(!drafts.first_locked(&place), "{case}");
            let id = Engine::new_thread_id();
            drafts.record_start(&place, id.clone())?;
            dispatch(&engine, &id);
            assert_opening(&engine, &mut events, &id);
            assert_eq!(list(&engine, &mut events).len(), 1, "{case}");
        }
    }
    Ok(())
}

fn kill_at(case: &str, directory: &Path) -> io::Result<()> {
    let log = fs::File::create(directory.join("worker.log"))?;
    let mut child = Process::new(std::env::current_exe()?)
        .args(["--exact", WORKER, "--nocapture"])
        .env(CASE, case)
        .env(DIRECTORY, directory)
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log))
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let ready = directory.join("ready");
    while !ready.exists() && child.try_wait()?.is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    if child.try_wait()?.is_none() {
        child.kill()?;
        assert!(!child.wait()?.success());
    }
    assert!(
        ready.exists(),
        "{case}: {}",
        fs::read_to_string(directory.join("worker.log"))?
    );
    Ok(())
}

fn open_workspace(
    directory: &Path,
) -> io::Result<(Engine, avcode_engine::EngineEvents, DraftFile)> {
    let config = EngineConfig::default()
        .database_path(directory.join("threads.sqlite3"))
        .script_delay_factor(0.);
    let (mut engine, events) = avcode_engine::start(config)?;
    let drafts = DraftFile::open(
        &directory.join("drafts"),
        engine.take_data_folder_lease().unwrap(),
    )?;
    Ok((engine, events, drafts))
}

fn block_writes(path: PathBuf) -> rusqlite::Connection {
    let blocker = rusqlite::Connection::open(path).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    blocker
}

fn dispatch(engine: &Engine, id: &ThreadId) {
    engine
        .send_with_start_id(
            Command::StartThread {
                request: RequestId(1),
                driver: settings().driver.unwrap(),
                parent: None,
                working_directory: None,
                permission_mode: PermissionMode::Ask,
                initial_prompt: Some("prepared first message".into()),
                choice: ModelChoice::default(),
            },
            Some(id.clone()),
        )
        .unwrap();
}

fn list(engine: &Engine, events: &mut avcode_engine::EngineEvents) -> Vec<ThreadId> {
    engine
        .send(Command::ListThreads {
            request: RequestId(2),
            include_archived: true,
        })
        .unwrap();
    let EngineEvent::ThreadList { threads, .. } = wait_for(events, |event| {
        matches!(
            event,
            EngineEvent::ThreadList {
                request: RequestId(2),
                ..
            }
        )
    }) else {
        unreachable!()
    };
    threads.into_iter().map(|thread| thread.info.id).collect()
}

fn assert_opening(engine: &Engine, events: &mut avcode_engine::EngineEvents, id: &ThreadId) {
    engine
        .send(Command::ReplayThread {
            thread: id.clone(),
            after: None,
            page: Some(ReplayPage {
                before: None,
                limit: 32,
                forward: true,
            }),
            request: Some(RequestId(3)),
        })
        .unwrap();
    let EngineEvent::ThreadReplayPage { page, .. } = wait_for(
        events,
        |event| matches!(event, EngineEvent::ThreadReplayPage { thread, .. } if thread == id),
    ) else {
        unreachable!()
    };
    assert_eq!(page.entries.iter().filter(|entry| {
        matches!(&entry.event, ThreadEvent::UserMessage { text } if text == "prepared first message")
    }).count(), 1);
}

fn wait_for(
    events: &mut avcode_engine::EngineEvents,
    matches: impl Fn(&EngineEvent) -> bool,
) -> EngineEvent {
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if let Some(event) = events.try_recv()
            && matches(&event)
        {
            return event;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the prepared engine event did not arrive");
}
