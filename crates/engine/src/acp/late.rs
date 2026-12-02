//! Translates ACP updates that cannot belong to the current prompt.

use avcode_events::{NativeTimelineGapReason, ThreadEvent, ToolCallUpdate, ToolStatus};
use serde_json::Value;

pub(super) mod decisions;

use super::protocol::{self, Frame as Wire};
use super::translate::Update;
use crate::driver::{IdleOutput, Turn};

use crate::late_frames::Frame;
pub(super) use decisions::Decisions;

use super::{Live, connection::Inbox};

impl Live {
    pub(super) fn collect_mode_updates(&mut self, inbox: &mut Inbox) {
        self.deferred.extend(inbox.take_deferred());
        let (updates, lost) = inbox.take_mode_updates();
        for params in updates {
            let events = self.late_update(&params, None);
            self.announcements.extend(events);
        }
        if lost {
            self.announcements.extend(
                self.subagents
                    .incomplete(NativeTimelineGapReason::OutputLimit),
            );
        }
    }

    pub(super) fn verify_pre_prompt_updates(
        &mut self,
        inbox: &mut Inbox,
        names: super::mode::Names,
        held: avcode_events::PermissionMode,
    ) -> Result<(), super::error::Error> {
        let (updates, lost) = inbox.take_mode_updates();
        if lost {
            return Err(super::error::Error::ModeMismatch);
        }
        for params in updates {
            if params["sessionId"] == self.session {
                self.modes
                    .verify_before_prompt(names, held, &params["update"])?;
                if params["update"]["sessionUpdate"] == "config_option_update" {
                    self.choices.update(&params["update"]);
                }
            }
        }
        Ok(())
    }

    pub(super) fn late_update(
        &mut self,
        params: &Value,
        reporter: Option<&crate::catalogue::Reporter>,
    ) -> Vec<ThreadEvent> {
        let update = &params["update"];
        if params["sessionId"] != self.session || update["sessionUpdate"] == "subagent_update" {
            return self.subagents.update(&self.session, params).events;
        }
        let (update_kind, drift) = self.translator.translate(update);
        if drift {
            log::debug!("ACP: ignored unknown or invalid late session update fields");
        }
        match update_kind {
            Some(Update::Configuration) => {
                let _ = self.modes.apply_configuration(update);
                if self.choices.update(update) {
                    self.choices.publish(reporter);
                    self.choices.reports()
                } else {
                    Vec::new()
                }
            }
            Some(Update::Mode(mode)) => {
                self.modes.announce_legacy(mode);
                Vec::new()
            }
            Some(Update::Event(mut event)) => {
                match &mut event {
                    ThreadEvent::ToolCall(call) if call.status == ToolStatus::InProgress => {
                        call.status = ToolStatus::Background;
                    }
                    ThreadEvent::ToolCallUpdate(update)
                        if update.status == Some(ToolStatus::InProgress) =>
                    {
                        update.status = Some(ToolStatus::Background);
                    }
                    _ => {}
                }
                vec![event]
            }
            Some(Update::Addressed { item, chunk }) => vec![item, chunk],
            None => Vec::new(),
        }
    }

    pub(super) async fn next_idle(
        &mut self,
        reporter: Option<&crate::catalogue::Reporter>,
    ) -> IdleOutput {
        if !self.announcements.is_empty() {
            return IdleOutput::Events(std::mem::take(&mut self.announcements));
        }
        if let Some(sent) = &mut self.sending {
            let result = sent.await;
            self.sending = None;
            if !matches!(result, Ok(Ok(()))) {
                return self.disconnected(vec![ThreadEvent::EngineNotice {
                    text: "A saved decision could not be sent to Antigravity.".into(),
                }]);
            }
        }
        let frame = tokio::select! {
            biased;
            answer = self.decisions.answer(), if !self.decisions.is_empty() => {
                self.sending = Some(self.connection.send_background(answer));
                return IdleOutput::Events(Vec::new());
            }
            frame = next_frame(&mut self.deferred, &mut self.connection.late) => frame,
        };
        match frame {
            Frame::Activity(message) => match protocol::frame(&message) {
                Some(Wire::Notification {
                    method: protocol::UPDATE,
                    params,
                }) => IdleOutput::Events(self.late_update(params, reporter)),
                Some(Wire::Notification {
                    method: protocol::WITHDRAW,
                    params,
                }) => match params.get("requestId").and_then(protocol::Id::parse) {
                    Some(id) => IdleOutput::WithdrawDecision(id.key()),
                    None => IdleOutput::Events(Vec::new()),
                },
                Some(Wire::Request { id, method, params }) => match self.decisions.request(
                    (&self.session, &mut self.translator, &mut self.subagents),
                    id,
                    method,
                    params,
                ) {
                    decisions::Request::Ask(request) => IdleOutput::Decision(request),
                    decisions::Request::Refuse(reply, event) => {
                        self.sending = Some(self.connection.send_background(reply));
                        IdleOutput::Events(event.into_iter().map(|event| *event).collect())
                    }
                    decisions::Request::Duplicate => IdleOutput::Events(Vec::new()),
                },
                _ => IdleOutput::Events(Vec::new()),
            },
            Frame::Overflow => {
                let mut events = self
                    .subagents
                    .incomplete(NativeTimelineGapReason::OutputLimit);
                events.push(ThreadEvent::EngineNotice {
                    text: "Some post-prompt activity exceeded avcode's output queue.".into(),
                });
                IdleOutput::Events(events)
            }
            Frame::Disconnected => self.disconnected(Vec::new()),
        }
    }

    pub(super) async fn flush_idle_replies(&mut self) -> Result<(), super::error::Error> {
        if let Some(sent) = self.sending.take() {
            sent.await
                .map_err(|_| super::error::Error::ReaderStopped)??;
        }
        while !self.decisions.is_empty() {
            let reply = self.decisions.answer().await;
            self.connection.send(reply).await?;
        }
        Ok(())
    }

    pub(super) fn disconnected_events(&self) -> Vec<ThreadEvent> {
        let mut events = self
            .subagents
            .incomplete(NativeTimelineGapReason::DriverDisconnected);
        events.extend(self.translator.running_tools().into_iter().map(|id| {
            ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id).status(ToolStatus::Unresolved))
        }));
        events
    }

    fn disconnected(&mut self, mut events: Vec<ThreadEvent>) -> IdleOutput {
        events.extend(self.disconnected_events());
        IdleOutput::SessionClosed(events)
    }

    pub(super) async fn drain_late(&mut self, turn: &Turn) -> Result<(), super::error::Error> {
        self.flush_idle_replies().await?;
        for _ in 0..crate::late_frames::CAPACITY {
            let Some(frame) = self.connection.late.take() else {
                break;
            };
            match frame {
                Frame::Activity(message) if self.deferred.len() < crate::late_frames::CAPACITY => {
                    self.deferred.push_back(message);
                }
                Frame::Activity(_) => {
                    turn.emit(ThreadEvent::EngineNotice {
                        text: "Post-prompt activity exceeded avcode's queue. The connection was closed.".into(),
                    });
                    return Err(super::error::Error::OutputBudget);
                }
                Frame::Overflow => turn.emit(ThreadEvent::EngineNotice {
                    text: "Some post-prompt activity exceeded avcode's output queue.".into(),
                }),
                Frame::Disconnected => break,
            }
        }
        Ok(())
    }
}

async fn next_frame(
    deferred: &mut std::collections::VecDeque<Value>,
    late: &mut crate::late_frames::Receiver<Value>,
) -> Frame<Value> {
    if let Some(message) = deferred.pop_front() {
        Frame::Activity(message)
    } else {
        late.next().await
    }
}
