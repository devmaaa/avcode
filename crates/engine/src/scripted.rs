//! The scripted driver: plays a prepared script of thread events with timing
//! instead of running a harness. Tests use it, and the app runs on it so that
//! interface work spends no subscription.

mod catalogue;
mod charts;
mod delegation;
mod delegation_examples;
mod model_choice;
mod native;
#[cfg(test)]
pub(crate) mod permission_review;
#[cfg(test)]
mod playback;
pub(crate) mod questions;
mod tools;
mod tour;
#[cfg(feature = "snapshots")]
mod waiting_decisions;
mod worst_case;

use std::collections::HashMap;
use std::time::Duration;

use avcode_events::{
    EngineMessageSource, PermissionMode, PermissionOption, PermissionOptionKind, PermissionOutcome,
    QuestionRequest, StopReason, ThreadEvent, ToolCallId,
};

use crate::driver::{BoxFuture, DriverError, DriverSession, PermissionDetails, Prompt, Turn};

pub use delegation::{ScriptDelegation, ScriptDelegationMatch, ScriptTool};
pub(crate) use model_choice::demo_catalogue;

/// The name of the built-in script that shows a streamed markdown answer and a
/// tool call.
pub const MARKDOWN_TOUR: &str = "markdown-tour";

/// A script: what the scripted driver does in every turn, step by step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Script {
    steps: Vec<ScriptStep>,
    on_assignment: Option<Box<Script>>,
    on_wake: Option<Box<Script>>,
    person_prompts: HashMap<String, Script>,
    wake_acceptance: delegation::WakeAcceptance,
}

/// One step of a script. Each waits for its delay, then acts.
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptStep {
    /// Wait for the recorder to commit the events already emitted.
    FlushOutput,
    /// Emit a thread event.
    Emit {
        after: Duration,
        event: ThreadEvent,
    },
    /// Ask for permission and wait for the answer. The script goes on the same
    /// way whatever the answer is.
    AskPermission {
        after: Duration,
        tool_call: ToolCallId,
        options: Vec<PermissionOption>,
    },
    /// Ask for several permissions before waiting for their answers.
    AskPermissions {
        after: Duration,
        requests: Vec<(ToolCallId, Vec<PermissionOption>)>,
    },
    /// Ask for permission, then emit the events for the selected branch.
    BranchPermission {
        after: Duration,
        tool_call: ToolCallId,
        options: Vec<PermissionOption>,
        allowed: Vec<ThreadEvent>,
        rejected: Vec<ThreadEvent>,
    },
    /// Ask with the tool kind, paths and optional thread grant.
    Permission {
        after: Duration,
        tool_call: ToolCallId,
        options: Vec<PermissionOption>,
        details: PermissionDetails,
        allowed: Vec<ThreadEvent>,
        rejected: Vec<ThreadEvent>,
    },
    ReportPermissionMode {
        after: Duration,
        mode: PermissionMode,
    },
    /// Pause for the person, or simulate the harness withdrawing its request.
    Question {
        after: Duration,
        question: QuestionRequest,
        withdraw_after: Option<Duration>,
    },
    #[cfg(test)]
    QuestionBoundary(questions::testing::Boundary),
    #[cfg(test)]
    PermissionBoundary(permission_review::Boundary),
    #[cfg(feature = "snapshots")]
    WaitingDecisions(usize),
    #[cfg(feature = "snapshots")]
    WaitingChunks(usize),
    /// Return a driver error, which the thread task records as a failed turn.
    Fail {
        after: Duration,
        detail: String,
    },
    Delegation(ScriptDelegation),
}

impl Script {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(feature = "snapshots")]
    pub fn waiting_decisions(mut self, entries: usize) -> Self {
        self.steps.push(ScriptStep::WaitingDecisions(entries));
        self
    }

    #[cfg(feature = "snapshots")]
    pub fn waiting_chunks(mut self, chunks: usize) -> Self {
        self.steps.push(ScriptStep::WaitingChunks(chunks));
        self
    }

    pub fn steps(&self) -> &[ScriptStep] {
        &self.steps
    }

    /// The built-in script names and their labels in the app.
    pub const CATALOGUE: &[(&str, &str)] = catalogue::CATALOGUE;

    /// Number of turns to generate when opening the long thread example.
    pub fn history_turns(name: &str) -> usize {
        if name == catalogue::LONG_THREAD {
            500
        } else {
            0
        }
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

    pub fn ask_permission_with_details(
        mut self,
        after: Duration,
        tool_call: ToolCallId,
        options: Vec<PermissionOption>,
        details: PermissionDetails,
    ) -> Self {
        self.steps.push(ScriptStep::Permission {
            after,
            tool_call,
            options,
            details,
            allowed: Vec::new(),
            rejected: Vec::new(),
        });
        self
    }

    pub fn ask_permissions(
        mut self,
        after: Duration,
        requests: Vec<(ToolCallId, Vec<PermissionOption>)>,
    ) -> Self {
        self.steps
            .push(ScriptStep::AskPermissions { after, requests });
        self
    }

    pub fn report_permission_mode(mut self, after: Duration, mode: PermissionMode) -> Self {
        self.steps
            .push(ScriptStep::ReportPermissionMode { after, mode });
        self
    }

    /// Separate zero-delay bursts without exhausting the outstanding-output budget.
    pub fn flush_output(mut self) -> Self {
        self.steps.push(ScriptStep::FlushOutput);
        self
    }

    /// Adds `text` as message chunks, one every `every`. The text is cut into
    /// pieces of the given sizes in turn (in characters, cycling), and also at
    /// every `¦`, which is removed. The cuts land wherever they land, inside
    /// markup included, which is what a harness does too.
    pub fn stream_message(self, every: Duration, text: &str, sizes: &[usize]) -> Self {
        self.stream(every, text, sizes, |text| ThreadEvent::MessageChunk {
            text,
        })
    }

    /// Adds `text` as thought chunks, cut as in [`Script::stream_message`].
    pub fn stream_thought(self, every: Duration, text: &str, sizes: &[usize]) -> Self {
        self.stream(every, text, sizes, |text| ThreadEvent::ThoughtChunk {
            text,
        })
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
        Self {
            scripts: catalogue::scripts()
                .map(|(name, script)| (name.into(), script))
                .collect(),
        }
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
/// script, so a saved thread needs no harness session id to resume.
#[derive(Debug)]
pub(crate) struct ScriptedSession {
    script: Script,
    /// Multiplies every delay; 0 plays the script at once.
    delay_factor: f64,
    catalogue: avcode_events::HarnessCatalogue,
    reporter: Option<crate::catalogue::Reporter>,
    honoured: avcode_events::ModelChoice,
}

impl ScriptedSession {
    pub(crate) fn new(script: Script, delay_factor: f64) -> Self {
        Self {
            script,
            delay_factor,
            catalogue: demo_catalogue(),
            reporter: None,
            honoured: avcode_events::ModelChoice::default(),
        }
    }

    /// Chooses from this catalogue and reports it at the start of each turn.
    pub(crate) fn with_catalogue(
        mut self,
        catalogue: avcode_events::HarnessCatalogue,
        reporter: crate::catalogue::Reporter,
    ) -> Self {
        self.catalogue = catalogue;
        self.reporter = Some(reporter);
        self
    }

    /// Reports the catalogue, then what this turn runs on when the choice
    /// changed since the last turn.
    fn honour(&mut self, turn: &Turn) {
        if let Some(reporter) = self
            .reporter
            .as_ref()
            .filter(|_| !self.catalogue.is_empty())
        {
            reporter.report(self.catalogue.clone());
        }
        let choice = turn.model_choice();
        if *choice != self.honoured {
            for event in model_choice::honour(&self.catalogue, choice) {
                turn.emit(event);
            }
            self.honoured = choice.clone();
        }
    }

    async fn play(&self, prompt: Prompt, turn: Turn) -> Result<StopReason, DriverError> {
        let script = match prompt.origin {
            Some(EngineMessageSource::DelegationResults { .. }) => {
                match self.script.wake_acceptance {
                    delegation::WakeAcceptance::Accept => {
                        turn.may_write_prompt().await?;
                        turn.acknowledge_prompt();
                    }
                    delegation::WakeAcceptance::Fail => {
                        return Err(DriverError::new(
                            "The scripted driver could not accept the wake.",
                        ));
                    }
                    delegation::WakeAcceptance::HoldAfterDispatch => {
                        turn.may_write_prompt().await?;
                        turn.cancelled().await;
                        return Ok(StopReason::Cancelled);
                    }
                    delegation::WakeAcceptance::Hold => {
                        turn.cancelled().await;
                        return Ok(StopReason::Cancelled);
                    }
                }
                self.script.on_wake.as_deref().unwrap_or(&self.script)
            }
            Some(EngineMessageSource::DelegatedAssignment { .. }) => {
                self.script.on_assignment.as_deref().unwrap_or(&self.script)
            }
            _ => self
                .script
                .person_prompts
                .get(&prompt.text)
                .unwrap_or(&self.script),
        };
        let mut bindings = delegation::Bindings::default();
        for step in script.steps() {
            let after = match step {
                ScriptStep::Emit { after, .. }
                | ScriptStep::AskPermission { after, .. }
                | ScriptStep::AskPermissions { after, .. }
                | ScriptStep::BranchPermission { after, .. }
                | ScriptStep::Permission { after, .. }
                | ScriptStep::ReportPermissionMode { after, .. }
                | ScriptStep::Question { after, .. }
                | ScriptStep::Fail { after, .. } => *after,
                ScriptStep::Delegation(_) | ScriptStep::FlushOutput => Duration::ZERO,
                #[cfg(feature = "snapshots")]
                ScriptStep::WaitingDecisions(_) | ScriptStep::WaitingChunks(_) => Duration::ZERO,
                #[cfg(test)]
                ScriptStep::QuestionBoundary(_) | ScriptStep::PermissionBoundary(_) => {
                    Duration::ZERO
                }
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
            if !play_step(step, &turn, &mut bindings, self.delay_factor).await? {
                return Ok(StopReason::Cancelled);
            }
        }
        Ok(StopReason::Completed)
    }
}

async fn play_step(
    step: &ScriptStep,
    turn: &Turn,
    bindings: &mut delegation::Bindings,
    delay_factor: f64,
) -> Result<bool, DriverError> {
    let (call, options, details, allowed, rejected) = match step {
        ScriptStep::FlushOutput => {
            turn.flush_output().await?;
            return Ok(true);
        }
        ScriptStep::Delegation(step) => return bindings.play(step, turn).await,
        ScriptStep::Emit { event, .. } => {
            turn.output_ready().await;
            if turn.is_cancelled() {
                return Ok(false);
            }
            turn.emit(event.clone());
            return Ok(true);
        }
        ScriptStep::ReportPermissionMode { mode, .. } => {
            turn.report_permission_mode(*mode).await?;
            return Ok(true);
        }
        ScriptStep::Fail { detail, .. } => return Err(DriverError::new(detail.clone())),
        ScriptStep::Question {
            question,
            withdraw_after,
            ..
        } => {
            let withdraw_after = withdraw_after.map(|delay| delay.mul_f64(delay_factor));
            return Ok(questions::play(turn, question, withdraw_after).await);
        }
        #[cfg(test)]
        ScriptStep::QuestionBoundary(boundary) => return boundary.play(turn).await,
        #[cfg(test)]
        ScriptStep::PermissionBoundary(boundary) => return Ok(boundary.play(turn).await),
        #[cfg(feature = "snapshots")]
        ScriptStep::WaitingDecisions(entries) => {
            return waiting_decisions::play(turn, *entries).await;
        }
        #[cfg(feature = "snapshots")]
        ScriptStep::WaitingChunks(chunks) => {
            return crate::stress_data::live::play(turn, *chunks).await;
        }
        ScriptStep::AskPermissions { requests, .. } => return Ok(permissions(turn, requests).await),
        ScriptStep::AskPermission {
            tool_call, options, ..
        } => (
            tool_call,
            options,
            PermissionDetails::default(),
            &[][..],
            &[][..],
        ),
        ScriptStep::BranchPermission {
            tool_call,
            options,
            allowed,
            rejected,
            ..
        } => (
            tool_call,
            options,
            PermissionDetails::default(),
            allowed.as_slice(),
            rejected.as_slice(),
        ),
        ScriptStep::Permission {
            tool_call,
            options,
            details,
            allowed,
            rejected,
            ..
        } => (
            tool_call,
            options,
            details.clone(),
            allowed.as_slice(),
            rejected.as_slice(),
        ),
    };
    let Some(allow) = permission(turn, call, options, details).await else {
        return Ok(false);
    };
    for event in if allow { allowed } else { rejected } {
        turn.emit(event.clone());
    }
    Ok(true)
}

async fn permissions(turn: &Turn, requests: &[(ToolCallId, Vec<PermissionOption>)]) -> bool {
    let replies: Vec<_> = requests
        .iter()
        .map(|(tool, options)| {
            turn.request_permission_with_details(
                tool.clone(),
                options.clone(),
                None,
                described_permission(PermissionDetails::default()),
            )
        })
        .collect();
    for reply in replies {
        tokio::select! {
            biased;
            () = turn.cancelled() => return false,
            _ = reply => {}
        }
    }
    true
}

fn described_permission(details: PermissionDetails) -> PermissionDetails {
    if matches!(
        details.target,
        Some(avcode_events::PermissionTarget::Review { .. })
    ) {
        details
    } else {
        details.prepared()
    }
}

async fn permission(
    turn: &Turn,
    call: &ToolCallId,
    options: &[PermissionOption],
    details: PermissionDetails,
) -> Option<bool> {
    let reply = turn.request_permission_with_details(
        call.clone(),
        options.to_vec(),
        None,
        described_permission(details),
    );
    let outcome = tokio::select! {
        biased;
        () = turn.cancelled() => return None,
        outcome = reply => outcome,
    };
    let PermissionOutcome::Selected { option } = outcome else {
        return Some(false);
    };
    Some(options.iter().any(|choice| {
        choice.id == option
            && matches!(
                choice.kind,
                PermissionOptionKind::AllowOnce | PermissionOptionKind::AllowAlways
            )
    }))
}

impl DriverSession for ScriptedSession {
    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        Some(crate::thread_mode::known(requested))
    }

    fn apply_permission_mode(
        &mut self,
        _mode: PermissionMode,
    ) -> BoxFuture<'_, Result<Option<PermissionMode>, DriverError>> {
        Box::pin(async { Ok(None) })
    }

    fn run_turn(
        &mut self,
        prompt: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        self.honour(&turn);
        Box::pin(self.play(prompt, turn))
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
