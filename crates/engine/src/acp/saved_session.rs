//! Reopens a saved harness session using the methods offered by the harness.

use avcode_events::ThreadEvent;
use serde_json::{Value, json};

use super::connection::{Connection, Inbox};
use super::error::Error;
use super::mode::Offer;
use super::protocol::{LOAD, METHOD_NOT_FOUND, RESOURCE_NOT_FOUND, RESUME};
use super::translate::native::Subagents;

pub(super) struct Restored {
    pub modes: Offer,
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
    if capabilities["sessionCapabilities"]["resume"].is_object() {
        let reply = restore(connection, inbox, RESUME, params.clone(), id).await;
        if !matches!(
            reply,
            Err(Error::Rpc {
                code: METHOD_NOT_FOUND,
                ..
            })
        ) {
            return reply;
        }
    }
    if capabilities["loadSession"] == true {
        match restore(connection, inbox, LOAD, params, id).await {
            Err(Error::Rpc {
                code: METHOD_NOT_FOUND,
                ..
            }) => Ok(None),
            reply => reply,
        }
    } else {
        Ok(None)
    }
}

async fn restore(
    connection: &mut Connection,
    inbox: &mut Inbox,
    method: &'static str,
    params: Value,
    root: &str,
) -> Result<Option<Restored>, Error> {
    let mut subagents = Subagents::default();
    let mut announcements = Vec::new();
    let reply = inbox
        .control_observing(connection, method, params, |params| {
            if params["update"]["sessionUpdate"] != "subagent_update" {
                return;
            }
            if method == LOAD {
                subagents.remember_history(root, params);
            } else {
                announcements.extend(subagents.update(root, params).events);
            }
        })
        .await;
    match reply {
        Ok(result) if result.is_object() => {
            let modes = Offer::parse(&result);
            if modes.has_modes() {
                Ok(Some(Restored {
                    modes,
                    subagents,
                    announcements,
                }))
            } else {
                Err(Error::NoSavedPermissionModes)
            }
        }
        Ok(_) => Err(Error::InvalidReply(method)),
        Err(Error::Rpc {
            code: RESOURCE_NOT_FOUND,
            ..
        }) => Ok(None),
        Err(error) => Err(error),
    }
}
