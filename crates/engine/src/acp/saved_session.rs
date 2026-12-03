//! Reopens a saved harness session using the methods offered by the harness.

use avcode_events::ThreadEvent;
use serde_json::{Value, json};

use crate::driver::reply_wait::with_notice;

mod resume;

use super::connection::{Connection, Inbox};
use super::error::Error;
use super::late::Decisions;
use super::mode::Offer;
use super::protocol::{LOAD, METHOD_NOT_FOUND, RESUME};
use super::translate::{Translator, Update, native::Subagents};

pub(super) struct Restored {
    pub modes: Offer,
    pub choices: super::choice::Choices,
    pub subagents: Subagents,
    pub announcements: Vec<ThreadEvent>,
    pub decisions: Decisions,
    pub translator: Translator,
}

pub(super) async fn reopen(
    connection: &mut Connection,
    inbox: &mut Inbox,
    capabilities: &Value,
    (cwd, id, servers): (&str, &str, &[Value]),
    turn: &crate::driver::Turn,
) -> Result<Option<Restored>, Error> {
    let params = json!({"sessionId": id, "cwd": cwd, "mcpServers": servers});
    let can_load = capabilities["loadSession"] == true || advertised(capabilities, "load");
    if advertised(capabilities, "resume") {
        match restore(connection, inbox, RESUME, params.clone(), id, turn).await {
            Err(
                Error::MissingSession
                | Error::Rpc {
                    code: METHOD_NOT_FOUND,
                    ..
                },
            ) if !can_load => {
                return Ok(None);
            }
            Err(Error::LoadSuggested | Error::MissingSession) if can_load => {}
            Err(Error::Rpc {
                code: METHOD_NOT_FOUND,
                ..
            }) if can_load => {}
            reply => return reply.map(Some),
        }
    }
    if !can_load {
        return Ok(None);
    }
    turn.emit(ThreadEvent::EngineNotice {
        text: "Reopening the saved harness session. Antigravity is replaying its history. Stop cancels the replay.".into(),
    });
    match restore(connection, inbox, LOAD, params, id, turn).await {
        Err(Error::MissingSession) => Ok(None),
        reply => reply.map(Some),
    }
}

fn advertised(capabilities: &Value, method: &str) -> bool {
    let declared = &capabilities["sessionCapabilities"][method];
    declared.is_object() || *declared == true
}

async fn restore(
    connection: &mut Connection,
    inbox: &mut Inbox,
    method: &'static str,
    params: Value,
    root: &str,
    turn: &crate::driver::Turn,
) -> Result<Restored, Error> {
    let mut state = Setup {
        translator: Translator::default()
            .with_working_folder(params["cwd"].as_str().unwrap_or_default()),
        ..Setup::default()
    };
    let result = if method == RESUME {
        match state.resume(connection, inbox, params, root, turn).await {
            Err(_) if state.published => return Err(Error::ResumeAfterActivity),
            result => result?,
        }
    } else {
        with_notice(
            turn,
            "Antigravity to finish loading its session",
            inbox.load(
                connection,
                params,
                |params| {
                    state.observe(root, method, params);
                    params["sessionId"] == root
                        || params["sessionId"]
                            .as_str()
                            .is_some_and(|child| state.subagents.contains(child))
                },
                |loaded| {
                    turn.emit(ThreadEvent::EngineNotice {
                        text: format!("Discarded {loaded} MiB of replayed harness history."),
                    });
                },
            ),
        )
        .await?
    };
    if !result.is_object() {
        return Err(Error::InvalidReply(method));
    }
    let from_reply = Offer::parse(&result);
    let mut modes = match state.configuration.modes.take() {
        _ if state.configuration.conflict => return Err(Error::ModeMismatch),
        Some(mode) if from_reply.current.is_some() && mode.current != from_reply.current => {
            return Err(Error::ModeMismatch);
        }
        Some(mode) if !from_reply.is_verified() => mode,
        _ => from_reply,
    };
    let mut choices = super::choice::Choices::restored(&result);
    if let Some(update) = state.configuration.latest.take() {
        choices.update(&update);
    }
    if !modes.is_verified() {
        with_notice(
            turn,
            "Antigravity to report its permission mode",
            inbox.await_mode(connection, |params| {
                let ready = observe_mode(root, &mut modes, &mut choices, params)?;
                if method == RESUME && !ready {
                    state.observe(root, method, params);
                }
                Ok(ready)
            }),
        )
        .await?;
    }
    Ok(Restored {
        modes,
        choices,
        subagents: state.subagents,
        announcements: state.announcements,
        decisions: state.decisions,
        translator: state.translator,
    })
}

#[derive(Default)]
struct Setup {
    subagents: Subagents,
    announcements: Vec<ThreadEvent>,
    configuration: Configuration,
    decisions: Decisions,
    published: bool,
    translator: Translator,
    overflowed: bool,
}

impl Setup {
    fn observe(&mut self, root: &str, method: &str, params: &Value) {
        let update = &params["update"];
        if params["sessionId"] == root
            && matches!(
                update["sessionUpdate"].as_str(),
                Some("config_option_update" | "current_mode_update")
            )
        {
            self.configuration.observe(update);
        } else if method == LOAD {
            if update["sessionUpdate"] == "subagent_update" {
                self.subagents.remember_history(root, params);
            }
        } else if self.announcements.len() < 128 {
            if params["sessionId"] != root || update["sessionUpdate"] == "subagent_update" {
                self.announcements
                    .extend(self.subagents.update(root, params).events);
            } else {
                let (translated, drift) = self.translator.translate(update);
                if drift {
                    log::debug!("ACP: ignored unknown or invalid activity during resume");
                }
                match translated {
                    Some(Update::Event(event)) => self.announcements.push(event),
                    Some(Update::Addressed { item, chunk }) => {
                        self.announcements.extend([item, chunk]);
                    }
                    _ => {}
                }
            }
        } else if !self.overflowed {
            self.overflowed = true;
            self.announcements.push(ThreadEvent::EngineNotice {
                text: "Some live activity during resume exceeded avcode's output queue.".into(),
            });
        }
    }
}

#[derive(Default)]
struct Configuration {
    modes: Option<Offer>,
    latest: Option<Value>,
    conflict: bool,
}

impl Configuration {
    fn observe(&mut self, update: &Value) {
        let mut modes = self
            .modes
            .take()
            .unwrap_or_else(|| Offer::parse(&Value::Null));
        let previous = modes.current.clone();
        if modes.observe_setup(update).is_err() {
            self.conflict = true;
            return;
        }
        if !modes.is_verified() && previous.is_none() {
            if update["configOptions"].is_array() {
                self.latest = Some(update.clone());
            }
            return;
        }
        if !modes.is_verified()
            || previous
                .as_ref()
                .is_some_and(|mode| Some(mode) != modes.current.as_ref())
        {
            self.conflict = true;
            return;
        }
        self.modes = Some(modes);
        if update["configOptions"].is_array() {
            self.latest = Some(update.clone());
        }
    }
}

pub(super) async fn await_mode(
    connection: &Connection,
    inbox: &mut Inbox,
    root: &str,
    modes: &mut Offer,
    choices: &mut super::choice::Choices,
) -> Result<(), Error> {
    inbox
        .await_mode(connection, |params| {
            observe_mode(root, modes, choices, params)
        })
        .await
}

pub(super) fn observe_mode(
    root: &str,
    modes: &mut Offer,
    choices: &mut super::choice::Choices,
    params: &Value,
) -> Result<bool, Error> {
    if params["sessionId"] != root {
        return Ok(false);
    }
    let update = &params["update"];
    choices.update(update);
    modes.observe_setup(update)?;
    Ok(modes.is_verified())
}
