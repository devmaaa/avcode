//! Reopens a saved harness session using the methods offered by the harness.

use avcode_events::ThreadEvent;
use serde_json::{Value, json};

use super::connection::{Connection, Inbox};
use super::error::Error;
use super::mode::Offer;
use super::protocol::{LOAD, METHOD_NOT_FOUND, RESUME};
use super::translate::native::Subagents;

pub(super) struct Restored {
    pub modes: Offer,
    pub choices: super::choice::Choices,
    pub subagents: Subagents,
    pub announcements: Vec<ThreadEvent>,
}

pub(super) async fn reopen(
    connection: &mut Connection,
    inbox: &mut Inbox,
    capabilities: &Value,
    cwd: &str,
    id: &str,
    servers: &[Value],
) -> Result<Option<Restored>, Error> {
    let params = json!({"sessionId": id, "cwd": cwd, "mcpServers": servers});
    let can_load = capabilities["loadSession"] == true || advertised(capabilities, "load");
    if advertised(capabilities, "resume") {
        match restore(connection, inbox, RESUME, params.clone(), id).await {
            Err(Error::MissingSession) if !can_load => return Ok(None),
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
    match restore(connection, inbox, LOAD, params, id).await {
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
) -> Result<Restored, Error> {
    let mut subagents = Subagents::default();
    let mut announcements = Vec::new();
    let mut configuration = Configuration::default();
    let result = inbox
        .control_observing(connection, method, params, |params| {
            let update = &params["update"];
            if update["sessionUpdate"] == "subagent_update" {
                if method == LOAD {
                    subagents.remember_history(root, params);
                } else {
                    announcements.extend(subagents.update(root, params).events);
                }
            } else if params["sessionId"] == root
                && update["sessionUpdate"] == "config_option_update"
            {
                configuration.observe(update);
            }
        })
        .await?;
    if !result.is_object() {
        return Err(Error::InvalidReply(method));
    }
    let from_reply = Offer::parse(&result);
    let modes = match configuration.modes {
        _ if configuration.conflict => return Err(Error::ModeMismatch),
        Some(mode) if from_reply.current.is_some() && mode.current != from_reply.current => {
            return Err(Error::ModeMismatch);
        }
        Some(mode) if !from_reply.is_verified() => mode,
        _ => from_reply,
    };
    if !modes.is_verified() {
        return Err(Error::NoSavedPermissionModes);
    }
    let mut choices = super::choice::Choices::restored(&result);
    if let Some(update) = configuration.latest {
        choices.update(&update);
    }
    Ok(Restored {
        modes,
        choices,
        subagents,
        announcements,
    })
}

#[derive(Default)]
struct Configuration {
    modes: Option<Offer>,
    latest: Option<Value>,
    conflict: bool,
}

impl Configuration {
    fn observe(&mut self, update: &Value) {
        let modes = Offer::parse(update);
        if !modes.is_verified()
            || self
                .modes
                .as_ref()
                .is_some_and(|seen| !seen.agrees_with(&modes))
        {
            self.conflict = true;
            return;
        }
        self.modes = Some(modes);
        self.latest = Some(update.clone());
    }
}
