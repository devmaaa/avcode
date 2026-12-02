//! Routes ACP permission requests and records a positively declined tool.

use serde_json::Value;

use super::super::{permission, protocol};
use super::{Error, Exchange, Id, Inbox, session_id};
use avcode_events::{NativeSubagentItem, ThreadEvent};

impl Exchange<'_> {
    pub(super) fn request(
        &mut self,
        inbox: &mut Inbox,
        id: Id,
        method: &str,
        params: &Value,
    ) -> Option<Value> {
        if method != protocol::PERMISSION {
            return Some(protocol::method_not_found(&id));
        }
        let Some(session) = session_id(params) else {
            return Some(permission::cancelled(&id));
        };
        let translator = if session == self.session {
            &mut self.translator
        } else if let Some(translator) = self.subagents.permission_translator(session) {
            translator
        } else {
            return Some(permission::cancelled(&id));
        };
        let cancelling = self.cancel_at.is_some();
        let child = (session != self.session).then_some(session);
        let (reply, drift) =
            self.permissions
                .request(self.turn, translator, id, (params, child), cancelling);
        if (drift || protocol::has_extra(params, &["sessionId", "toolCall", "options"]))
            && log::log_enabled!(log::Level::Debug)
        {
            inbox.notice(&format!(
                "unknown or invalid permission fields: {}",
                crate::permission_contract::shape(params)
            ));
        }
        reply
    }

    pub(super) fn permission_answer(&mut self, answer: permission::Answer) -> Result<(), Error> {
        self.writes.send(answer.message)?;
        let Some((tool, child)) = answer.declined else {
            return Ok(());
        };
        let event = match child.as_deref() {
            None => self.translator.decline_tool(tool),
            Some(child) => self
                .subagents
                .permission_translator(child)
                .and_then(|translator| translator.decline_tool(tool))
                .and_then(NativeSubagentItem::from_event)
                .map(|item| ThreadEvent::NativeSubagentEntry {
                    id: child.into(),
                    item,
                    owning_turn_start: None,
                }),
        };
        if let Some(event) = event {
            self.turn.emit(event);
        }
        Ok(())
    }
}
