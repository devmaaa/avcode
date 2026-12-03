//! Holds a task-triggered continuation until Claude Code confirms its origin.

use std::collections::VecDeque;

use serde_json::Value;

use super::routing::EarlyFrames;
use crate::claude::translate::string;
use crate::thread_log::bounded_harness_id;

const MAX_TASKS: usize = 128;

#[derive(Debug, Default)]
pub(super) struct Activity {
    tasks: VecDeque<Task>,
    candidate: Option<Candidate>,
}

#[derive(Debug)]
struct Task {
    id: String,
    tool: String,
}

#[derive(Debug)]
struct Candidate {
    task: String,
    run: Option<String>,
    provenance: bool,
    autonomous_start: bool,
    interleaved: bool,
    frames: EarlyFrames,
}

pub(super) enum Attribution {
    Pass,
    Held,
    Gap {
        task: Option<String>,
        overflow: bool,
    },
    Confirmed(Continuation),
    Human(EarlyFrames),
}

#[derive(Debug)]
pub(in crate::claude) struct Continuation {
    pub frames: Vec<Box<[u8]>>,
    pub result: Value,
}

impl Activity {
    pub(super) fn inspect(
        &mut self,
        frame: &Value,
        line: &[u8],
        session: &str,
        human_open: bool,
    ) -> Attribution {
        if !frame["parent_tool_use_id"].is_null() || !frame["agent_id"].is_null() {
            return Attribution::Pass;
        }
        let same_session = frame["session_id"] == session;
        match string(frame, "type") {
            Some("system") if same_session => self.task_frame(frame),
            Some("result") => return self.result(frame, same_session, human_open),
            Some("command_lifecycle") if frame["state"] == "started" => self.interleaved_start(),
            Some("user") if frame["isReplay"] == true => self.interleaved_start(),
            Some("assistant" | "user" | "stream_event") => return self.content(frame, line),
            Some("conversation_reset") if same_session => *self = Self::default(),
            _ => {}
        }
        Attribution::Pass
    }

    fn interleaved_start(&mut self) {
        if let Some(candidate) = &mut self.candidate {
            candidate.interleaved = true;
        }
    }

    fn task_frame(&mut self, frame: &Value) {
        if frame["subtype"] == "init"
            && let Some(candidate) = &mut self.candidate
        {
            candidate.autonomous_start = true;
        }
        let Some(task) = identifier(frame, "task_id") else {
            return;
        };
        let tool = identifier(frame, "tool_use_id");
        match string(frame, "subtype") {
            Some("task_started") if let Some(tool) = tool => {
                if self.tasks.iter().any(|seen| seen.id == task) {
                    return;
                }
                if self.tasks.len() == MAX_TASKS {
                    self.tasks.pop_front();
                }
                self.tasks.push_back(Task {
                    id: task.into(),
                    tool: tool.into(),
                });
            }
            Some("task_notification") => {
                let owned = self
                    .tasks
                    .iter()
                    .any(|seen| seen.id == task && tool.is_none_or(|id| seen.tool == id));
                if let Some(candidate) = &mut self.candidate {
                    candidate.provenance &= candidate.task == task && owned;
                    return;
                }
                self.candidate = Some(Candidate {
                    task: task.into(),
                    autonomous_start: false,
                    interleaved: false,
                    run: identifier(frame, "run_id").map(str::to_owned),
                    provenance: owned,
                    frames: EarlyFrames::default(),
                });
            }
            _ => {}
        }
    }

    fn content(&mut self, frame: &Value, line: &[u8]) -> Attribution {
        if !frame["user_message_uuid"].is_null() || !frame["user_message_uuids"].is_null() {
            return Attribution::Pass;
        }
        if let Some(candidate) = &mut self.candidate {
            match string(&frame["origin"], "kind") {
                Some("task-notification") => candidate.autonomous_start = true,
                Some(_) => candidate.interleaved = true,
                None => {}
            }
            candidate.frames.push(line);
            Attribution::Held
        } else {
            Attribution::Pass
        }
    }

    fn result(&mut self, frame: &Value, same_session: bool, human_open: bool) -> Attribution {
        let origin = &frame["origin"];
        let task_wake = origin["kind"] == "task-notification";
        let Some(candidate) = self.candidate.take() else {
            return if task_wake && same_session {
                Attribution::Gap {
                    task: None,
                    overflow: false,
                }
            } else {
                Attribution::Pass
            };
        };
        if !task_wake {
            let human_end = origin["kind"] == "human"
                || !frame["user_message_uuid"].is_null()
                || !frame["user_message_uuids"].is_null()
                || (human_open && origin.is_null());
            if human_end && !candidate.autonomous_start && !candidate.interleaved {
                return Attribution::Human(candidate.frames);
            }
            return if candidate.frames.frames.is_empty() && !candidate.frames.lost {
                Attribution::Pass
            } else {
                candidate.gap()
            };
        }
        let matching_run = candidate
            .run
            .as_deref()
            .is_none_or(|run| identifier(origin, "runId") == Some(run));
        if same_session
            && matching_run
            && candidate.provenance
            && !candidate.interleaved
            && !candidate.frames.lost
        {
            Attribution::Confirmed(Continuation {
                frames: candidate.frames.frames,
                result: frame.clone(),
            })
        } else {
            candidate.gap()
        }
    }

    pub(super) fn holds_output(&self) -> bool {
        self.candidate.is_some()
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}

impl Candidate {
    fn gap(self) -> Attribution {
        Attribution::Gap {
            task: self.provenance.then_some(self.task),
            overflow: self.frames.lost,
        }
    }
}

fn identifier<'a>(frame: &'a Value, field: &str) -> Option<&'a str> {
    string(frame, field).filter(|id| bounded_harness_id(id))
}
