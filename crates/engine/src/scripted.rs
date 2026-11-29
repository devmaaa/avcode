//! The scripted driver: plays a prepared script of thread events with timing
//! instead of running a harness. Tests use it, and the app runs on it so that
//! interface work spends no subscription.

mod tour;

use std::collections::HashMap;
use std::time::Duration;

use avcode_events::{PermissionOption, StopReason, ThreadEvent, ToolCallId};

use crate::driver::{BoxFuture, DriverError, DriverSession, Prompt, Turn};

/// The name of the built-in script that shows a streamed markdown answer and a
/// tool call.
pub const MARKDOWN_TOUR: &str = "markdown-tour";

/// A script: what the scripted driver does in every turn, step by step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Script {
    steps: Vec<ScriptStep>,
}

/// One step of a script. Each waits for its delay, then acts.
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptStep {
    /// Emit a thread event.
    Emit { after: Duration, event: ThreadEvent },
    /// Ask for permission and wait for the answer. The script goes on the same
    /// way whatever the answer is.
    AskPermission {
        after: Duration,
        tool_call: ToolCallId,
        options: Vec<PermissionOption>,
    },
}

impl Script {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn steps(&self) -> &[ScriptStep] {
        &self.steps
    }

    /// Adds an event, emitted `after` the previous step.
    pub fn emit(mut self, after: Duration, event: ThreadEvent) -> Self {
        self.steps.push(ScriptStep::Emit { after, event });
        self
    }

    /// Adds a permission request, made `after` the previous step.
    pub fn ask_permission(
        mut self,
        after: Duration,
        tool_call: ToolCallId,
        options: Vec<PermissionOption>,
    ) -> Self {
        self.steps.push(ScriptStep::AskPermission {
            after,
            tool_call,
            options,
        });
        self
    }

    /// Adds `text` as message chunks, one every `every`. The text is cut into
    /// pieces of the given sizes in turn (in characters, cycling), and also at
    /// every `¦`, which is removed. The cuts land wherever they land, inside
    /// markup included, which is what a harness does too.
    pub fn stream_message(self, every: Duration, text: &str, sizes: &[usize]) -> Self {
        self.stream(every, text, sizes, |text| ThreadEvent::MessageChunk { text })
    }

    /// Adds `text` as thought chunks, cut as in [`Script::stream_message`].
    pub fn stream_thought(self, every: Duration, text: &str, sizes: &[usize]) -> Self {
        self.stream(every, text, sizes, |text| ThreadEvent::ThoughtChunk { text })
    }

    fn stream(
        mut self,
        every: Duration,
        text: &str,
        sizes: &[usize],
        event: impl Fn(String) -> ThreadEvent,
    ) -> Self {
        for chunk in cut(text, sizes) {
            self.steps.push(ScriptStep::Emit {
                after: every,
                event: event(chunk),
            });
        }
        self
    }
}

/// Cuts `text` into pieces at every `¦` and, within those, into pieces of the
/// given sizes in characters, cycling through them.
fn cut(text: &str, sizes: &[usize]) -> Vec<String> {
    let mut sizes = sizes.iter().copied().filter(|&size| size > 0).cycle();
    let mut chunks = Vec::new();
    for part in text.split('¦') {
        let mut rest = part;
        while !rest.is_empty() {
            let size = sizes.next().unwrap_or(usize::MAX);
            let end = rest.char_indices().nth(size).map_or(rest.len(), |(i, _)| i);
            chunks.push(rest[..end].to_owned());
            rest = &rest[end..];
        }
    }
    chunks
}

/// The scripts a scripted thread can be started with, by name.
#[derive(Clone, Debug)]
pub(crate) struct Scripts {
    scripts: HashMap<String, Script>,
}

impl Default for Scripts {
    fn default() -> Self {
        let mut scripts = HashMap::new();
        scripts.insert(MARKDOWN_TOUR.to_owned(), tour::script());
        Self { scripts }
    }
}

impl Scripts {
    pub(crate) fn insert(&mut self, name: String, script: Script) {
        self.scripts.insert(name, script);
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Script> {
        self.scripts.get(name)
    }
}

/// A thread's session on the scripted driver. Every turn plays the whole
/// script.
#[derive(Debug)]
pub(crate) struct ScriptedSession {
    script: Script,
    /// Multiplies every delay; 0 plays the script at once.
    delay_factor: f64,
}

impl ScriptedSession {
    pub(crate) fn new(script: Script, delay_factor: f64) -> Self {
        Self {
            script,
            delay_factor,
        }
    }

    async fn play(&self, turn: Turn) -> Result<StopReason, DriverError> {
        for step in self.script.steps() {
            let after = match step {
                ScriptStep::Emit { after, .. } | ScriptStep::AskPermission { after, .. } => *after,
            };
            let delay = after.mul_f64(self.delay_factor);
            if !delay.is_zero() {
                tokio::select! {
                    () = tokio::time::sleep(delay) => {}
                    () = turn.cancelled() => return Ok(StopReason::Cancelled),
                }
            }
            if turn.is_cancelled() {
                return Ok(StopReason::Cancelled);
            }
            match step {
                ScriptStep::Emit { event, .. } => turn.emit(event.clone()),
                ScriptStep::AskPermission {
                    tool_call, options, ..
                } => {
                    let reply = turn.request_permission(tool_call.clone(), options.clone());
                    tokio::select! {
                        _outcome = reply => {}
                        () = turn.cancelled() => return Ok(StopReason::Cancelled),
                    }
                }
            }
        }
        Ok(StopReason::Completed)
    }
}

impl DriverSession for ScriptedSession {
    fn run_turn(
        &mut self,
        _prompt: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        Box::pin(self.play(turn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_by_size_and_at_markers() {
        assert_eq!(cut("abcdefg", &[3]), ["abc", "def", "g"]);
        assert_eq!(cut("ab¦cdef", &[3]), ["ab", "cde", "f"]);
        assert_eq!(cut("äöü", &[2]), ["äö", "ü"]);
        assert_eq!(cut("abc", &[]), ["abc"]);
        assert!(cut("", &[2]).is_empty());
    }
}
