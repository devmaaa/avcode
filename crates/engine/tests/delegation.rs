//! Delegation exercised through the same handle the app uses.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[path = "delegation/admission.rs"]
mod admission;
#[path = "delegation/cohorts.rs"]
mod cohorts;
#[path = "delegation/delivery.rs"]
mod delivery;
#[path = "delegation/failures.rs"]
mod failures;
#[path = "delegation/ledger_rows.rs"]
mod ledger_rows;
#[path = "delegation/restart.rs"]
mod restart;

use std::time::Duration;

use avcode_engine::{
    Engine, EngineConfig, EngineEvents, Script, ScriptDelegation, ScriptTool, start,
};
use avcode_events::{
    Command, Delegate, DelegationAnswer, DelegationCall, DelegationLink, DelegationReply,
    DelegationResult, DelegationState, DelegationStatus, DelegationWake, DriverSpec, EngineEvent,
    Harness, PermissionId, PermissionMode, PermissionOptionId, PermissionOutcome, RequestId,
    StopReason, ThreadEvent, ThreadId, ThreadLogEntry, ThreadSummary, WakeState,
};

struct App {
    engine: Engine,
    events: EngineEvents,
    observed: Vec<EngineEvent>,
    request: u64,
}

impl App {
    fn start(config: EngineConfig) -> Self {
        let (engine, events) = start(config.script_delay_factor(0.)).unwrap();
        Self {
            engine,
            events,
            observed: Vec::new(),
            request: 0,
        }
    }

    async fn find<T>(&mut self, accept: impl Fn(&EngineEvent) -> Option<T>) -> T {
        if let Some(found) = self.observed.iter().find_map(&accept) {
            return found;
        }
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let event = self.events.recv().await.unwrap();
                let found = accept(&event);
                self.observed.push(event);
                if let Some(found) = found {
                    return found;
                }
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "no matching event among {} engine events; last: {:?}",
                self.observed.len(),
                self.observed.last()
            )
        })
    }

    async fn entry<T>(
        &mut self,
        id: &ThreadId,
        matches: impl Fn(&ThreadLogEntry) -> Option<T>,
    ) -> T {
        self.find(|event| match event {
            EngineEvent::Thread { thread, entry } if thread == id => matches(entry),
            _ => None,
        })
        .await
    }

    fn request(&mut self) -> RequestId {
        self.request += 1;
        RequestId(self.request)
    }

    async fn root(&mut self, script: &str, mode: PermissionMode) -> ThreadId {
        let request = self.request();
        let _ = self.engine.send(Command::StartThread {
            choice: Default::default(),
            request,
            driver: DriverSpec::Scripted {
                script: script.into(),
            },
            parent: None,
            working_directory: Some("/prepared/project".into()),
            permission_mode: mode,
            initial_prompt: Some("Review".into()),
        });
        self.find(|event| match event {
            EngineEvent::ThreadStarted {
                request: Some(actual),
                thread,
            } if *actual == request => Some(thread.id.clone()),
            _ => None,
        })
        .await
    }

    async fn summaries(&mut self) -> Vec<ThreadSummary> {
        let request = self.request();
        let _ = self.engine.send(Command::ListThreads {
            request,
            include_archived: true,
        });
        self.find(|event| match event {
            EngineEvent::ThreadList {
                request: actual,
                threads,
            } if *actual == request => Some(threads.clone()),
            _ => None,
        })
        .await
    }

    async fn replay(&mut self, thread: &ThreadId) -> Vec<ThreadLogEntry> {
        let _ = self.engine.send(Command::ReplayThread {
            thread: thread.clone(),
            page: None,
            after: None,
            request: None,
        });
        self.find(|event| match event {
            EngineEvent::ThreadReplay {
                thread: id,
                entries,
                ..
            } if id == thread => Some(entries.clone()),
            _ => None,
        })
        .await
    }

    async fn permission(&mut self, thread: &ThreadId, name: &str) -> PermissionId {
        self.entry(thread, |entry| match &entry.event {
            ThreadEvent::PermissionRequest { id, tool_call, .. } if tool_call.0 == name => {
                Some(id.clone())
            }
            _ => None,
        })
        .await
    }

    fn answer(&self, thread: &ThreadId, id: PermissionId, option: &str) {
        let _ = self
            .engine
            .answer_fixture_permission(Command::AnswerPermission {
                reviewed_through: None,
                thread: thread.clone(),
                id,
                request: None,
                outcome: PermissionOutcome::Selected {
                    option: PermissionOptionId::new(option),
                },
            });
    }

    async fn reply(&mut self, thread: &ThreadId, name: &str) -> DelegationReply {
        self.entry(thread, |entry| match &entry.event {
            ThreadEvent::MessageChunk { text } => {
                serde_json::from_str::<(String, DelegationReply)>(text)
                    .ok()
                    .filter(|(bind, _)| bind == name)
                    .map(|(_, reply)| reply)
            }
            _ => None,
        })
        .await
    }

    async fn link(&mut self, root: &ThreadId) -> DelegationLink {
        self.entry(root, |entry| match &entry.event {
            ThreadEvent::DelegatedThreadLinked(link) => Some(link.clone()),
            _ => None,
        })
        .await
    }

    async fn wake(&mut self, root: &ThreadId, state: WakeState) -> DelegationWake {
        self.entry(root, |entry| match &entry.event {
            ThreadEvent::DelegationWakeChanged(wake) if wake.state == state => Some(wake.clone()),
            _ => None,
        })
        .await
    }

    async fn result(&mut self, root: &ThreadId, link: &DelegationLink) -> DelegationResult {
        self.entry(root, |entry| match &entry.event {
            ThreadEvent::DelegationChanged {
                delegation,
                state: DelegationState::Settled { result },
            } if delegation == &link.delegation => Some(result.clone()),
            _ => None,
        })
        .await
    }

    async fn end(&mut self, thread: &ThreadId, reason: StopReason) {
        self.entry(thread, |entry| match entry.event {
            ThreadEvent::TurnEnd { reason: actual, .. } if actual == reason => Some(()),
            _ => None,
        })
        .await;
    }

    fn live(&self, id: &ThreadId) -> Vec<ThreadLogEntry> {
        self.observed
            .iter()
            .filter_map(|event| match event {
                EngineEvent::Thread { thread, entry } if thread == id => Some(entry.clone()),
                _ => None,
            })
            .collect()
    }
}

fn submit(script: Script, bind: &str, tool: ScriptTool) -> Script {
    script.delegation(ScriptDelegation::Submit {
        bind: bind.into(),
        tool,
    })
}

fn report(script: Script, bind: &str) -> Script {
    script.delegation(ScriptDelegation::Report { bind: bind.into() })
}

fn launch(script: Script, bind: &str, request: Delegate) -> Script {
    submit(
        script,
        bind,
        ScriptTool::Call(DelegationCall::Delegate(request)),
    )
}

fn request(key: &str, harness: Harness) -> Delegate {
    Delegate {
        client_request_id: key.into(),
        task: format!("Check {key}"),
        title: Some(format!("Check {key}")),
        harness: Some(harness),
        model: None,
        permission_mode: None,
    }
}

fn gate(name: &str) -> Script {
    gated(Script::new(), name)
}

fn gated(script: Script, name: &str) -> Script {
    use avcode_events::{PermissionOption, PermissionOptionKind, ToolCallId};
    let options = [
        ("allow", PermissionOptionKind::AllowOnce),
        ("reject", PermissionOptionKind::RejectOnce),
    ]
    .into_iter()
    .map(|(id, kind)| PermissionOption {
        id: PermissionOptionId::new(id),
        label: id.into(),
        kind,
    })
    .collect();
    script.ask_permission(Duration::ZERO, ToolCallId::new(name), options)
}

fn delegated(answer: DelegationReply) -> DelegationStatus {
    let DelegationAnswer::Delegated { delegation } = answer.unwrap() else {
        panic!("expected a launch receipt");
    };
    delegation
}

fn message(text: impl Into<String>) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

fn solo() -> Script {
    report(
        launch(
            Script::new(),
            "child",
            request("child", Harness::Antigravity),
        ),
        "child",
    )
    .on_wake(Script::new())
}
