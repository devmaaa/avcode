//! Accepts scoped Claude activity without giving it control of a new turn.

use avcode_events::{
    NativeTimelineGapReason, StopReason, ThreadEvent, ToolCall, ToolCallContent, ToolCallId,
    ToolKind, ToolStatus,
};
use serde_json::Value;

use crate::claude::connection::LateOutput;
use crate::claude::task_completion::TaskCompletion;
use crate::late_frames::{Frame, Receiver};

use super::{History, Translation, Translator, parent_tool};

impl History {
    pub(in crate::claude) fn apply_late(&mut self, frame: Frame<LateOutput>) -> Vec<ThreadEvent> {
        match frame {
            Frame::Activity(LateOutput::Wire(frame)) => self.native_frame(&frame),
            Frame::Activity(LateOutput::Notice(text)) => {
                vec![ThreadEvent::EngineNotice { text: text.into() }]
            }
            Frame::Activity(LateOutput::McpUnavailable) => vec![ThreadEvent::ToolServerUnavailable],
            Frame::Activity(LateOutput::Continuation(continuation)) => {
                continuation_events(continuation.frames, &continuation.result)
            }
            Frame::Activity(LateOutput::ContinuationGap { task, overflow }) => {
                let id = task
                    .as_deref()
                    .and_then(|task| self.subagents.task_owner(task));
                vec![if let Some(id) = id {
                    ThreadEvent::NativeTimelineGap {
                        id: id.into(),
                        reason: if overflow {
                            NativeTimelineGapReason::OutputLimit
                        } else {
                            NativeTimelineGapReason::Unknown
                        },
                    }
                } else {
                    ThreadEvent::EngineNotice {
                        text: "Claude Code background activity is incomplete. avcode could not verify or retain its reply.".into(),
                    }
                }]
            }
            Frame::Overflow => {
                let mut events = self.incomplete(NativeTimelineGapReason::OutputLimit);
                if events.is_empty() {
                    events.push(ThreadEvent::EngineNotice {
                        text: "Some background activity exceeded avcode’s output limit.".into(),
                    });
                }
                events
            }
            Frame::Disconnected => {
                let mut events = self.incomplete(NativeTimelineGapReason::DriverDisconnected);
                events.extend(self.shells.disconnect());
                events
            }
        }
    }

    pub(in crate::claude) fn drain_late(
        &mut self,
        late: &mut Receiver<LateOutput>,
    ) -> Vec<ThreadEvent> {
        let mut events = Vec::new();
        while let Some(frame) = late.take() {
            let closed = matches!(frame, Frame::Disconnected);
            events.extend(self.apply_late(frame));
            if closed {
                break;
            }
        }
        events
    }

    fn native_frame(&mut self, frame: &Value) -> Vec<ThreadEvent> {
        if let Some(task) = TaskCompletion::from_frame(frame) {
            let mut out = Translation::default();
            if let Some(event) = self.shells.finish(&task) {
                out.events.push(event);
            } else {
                self.subagents.finish_background(task, &mut out);
            }
            return out.events;
        }
        let own_task =
            super::string(frame, "agent_id").and_then(|task| self.subagents.task_owner(task));
        if !own_task
            .or_else(|| parent_tool(frame))
            .is_some_and(|id| self.subagents.announced(id))
        {
            return Vec::new();
        }
        let mut translator = Translator::with_history(std::mem::take(self), "");
        let events = translator
            .translate(frame)
            .events
            .into_iter()
            .filter(|event| {
                matches!(
                    event,
                    ThreadEvent::NativeSubagentEntry { .. } | ThreadEvent::Subagent { .. }
                )
            })
            .collect();
        *self = translator.into_history();
        events
    }

    pub(in crate::claude) fn incomplete(
        &self,
        reason: NativeTimelineGapReason,
    ) -> Vec<ThreadEvent> {
        self.subagents
            .unfinished()
            .map(|id| ThreadEvent::NativeTimelineGap {
                id: id.to_owned(),
                reason,
            })
            .collect()
    }
}

fn continuation_events(frames: Vec<Box<[u8]>>, result: &Value) -> Vec<ThreadEvent> {
    let mut translator = Translator::default();
    for line in frames {
        if let Ok(frame) = serde_json::from_slice(&line) {
            translator.translate(&frame);
        }
    }
    let mut text = translator.answer.text();
    let translated = translator.translate(result);
    let (reason, detail) = match translated.action {
        Some(super::Action::End { reason, detail }) => (reason, detail),
        _ => (StopReason::Unknown, None),
    };
    if reason == StopReason::Completed && text.is_empty() {
        text = crate::question_form::bounded_text(&result["result"], 32 * 1024).unwrap_or_default();
    }
    use sha2::{Digest as _, Sha256};
    let fingerprint = Sha256::digest(result.to_string());
    let id = ToolCallId::new(format!("avcode-claude-background-{fingerprint:x}"));
    let mut call = ToolCall::new(id, "Claude Code background reply", ToolKind::Other);
    call.status = match reason {
        StopReason::Completed => ToolStatus::Completed,
        StopReason::Cancelled | StopReason::Interrupted => ToolStatus::Stopped,
        _ => ToolStatus::Failed,
    };
    if !text.is_empty() {
        call.content.push(ToolCallContent::Text { text });
    }
    if let Some(detail) = detail {
        call.content.push(ToolCallContent::Text {
            text: detail.to_string(),
        });
    }
    vec![ThreadEvent::ToolCall(call)]
}
