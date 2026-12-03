//! Prepared tool calls and bindings for the scripted driver.

use std::collections::HashMap;
use std::time::Duration;

use avcode_events::{
    DelegationAnswer, DelegationCall, DelegationErrorCode, DelegationId, DelegationReply,
    ThreadEvent,
};
use tokio::sync::oneshot;

use crate::driver::{DriverError, Turn};

use super::{Script, ScriptStep};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptTool {
    Call(DelegationCall),
    StatusOf(String),
    CancelOf(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptDelegationMatch {
    Success,
    Error(DelegationErrorCode),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScriptDelegation {
    /// Start a call, leaving the script free to play while it is pending.
    Submit { bind: String, tool: ScriptTool },
    /// Collect the answer and choose the events to emit.
    Branch {
        bind: String,
        outcome: ScriptDelegationMatch,
        matched: Vec<ThreadEvent>,
        otherwise: Vec<ThreadEvent>,
    },
    /// Record a typed result as JSON in a scripted reply.
    Report { bind: String },
    /// Wait for the person to stop this turn.
    Hold,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum WakeAcceptance {
    #[default]
    Accept,
    Fail,
    Hold,
    HoldAfterDispatch,
}

impl Script {
    pub fn delegation(mut self, step: ScriptDelegation) -> Self {
        self.steps.push(ScriptStep::Delegation(step));
        self
    }

    pub fn on_assignment(mut self, script: Script) -> Self {
        self.on_assignment = Some(Box::new(script));
        self
    }

    pub fn on_wake(mut self, script: Script) -> Self {
        self.on_wake = Some(Box::new(script));
        self
    }

    pub fn on_person_prompt(mut self, text: impl Into<String>, script: Script) -> Self {
        self.person_prompts.insert(text.into(), script);
        self
    }

    /// Simulates a driver failing before it accepts an engine wake.
    pub fn fail_to_accept_wake(mut self) -> Self {
        self.wake_acceptance = WakeAcceptance::Fail;
        self
    }

    /// Simulates a wake whose prompt acceptance remains unknown.
    pub fn hold_before_accepting_wake(mut self) -> Self {
        self.wake_acceptance = WakeAcceptance::Hold;
        self
    }

    /// Simulates a wake that may have reached the harness before it stopped replying.
    pub fn hold_after_dispatching_wake(mut self) -> Self {
        self.wake_acceptance = WakeAcceptance::HoldAfterDispatch;
        self
    }

    pub fn fail(mut self, detail: impl Into<String>) -> Self {
        self.steps.push(ScriptStep::Fail {
            after: Duration::ZERO,
            detail: detail.into(),
        });
        self
    }
}

#[derive(Default)]
pub(super) struct Bindings(HashMap<String, Binding>);

enum Binding {
    Pending(oneshot::Receiver<DelegationReply>),
    Answer(DelegationReply),
}

impl Bindings {
    pub(super) async fn play(
        &mut self,
        step: &ScriptDelegation,
        turn: &Turn,
    ) -> Result<bool, DriverError> {
        match step {
            ScriptDelegation::Submit { bind, tool } => {
                let call = match tool {
                    ScriptTool::Call(call) => call.clone(),
                    ScriptTool::StatusOf(name) => DelegationCall::Status {
                        delegation: self.id(name)?,
                    },
                    ScriptTool::CancelOf(name) => DelegationCall::Cancel {
                        delegation: self.id(name)?,
                    },
                };
                self.0
                    .insert(bind.clone(), Binding::Pending(turn.submit_delegation(call)));
            }
            ScriptDelegation::Branch {
                bind,
                outcome,
                matched,
                otherwise,
            } => {
                let Some(reply) = self.answer(bind, turn).await? else {
                    return Ok(false);
                };
                let matches = match outcome {
                    ScriptDelegationMatch::Success => reply.is_ok(),
                    ScriptDelegationMatch::Error(code) => {
                        reply.as_ref().is_err_and(|error| error.code == *code)
                    }
                };
                for event in if matches { matched } else { otherwise } {
                    turn.emit(event.clone());
                }
            }
            ScriptDelegation::Report { bind } => {
                let Some(reply) = self.answer(bind, turn).await? else {
                    return Ok(false);
                };
                let text = serde_json::to_string(&(bind, reply)).map_err(|_| {
                    DriverError::new("Could not report the scripted delegation reply.")
                })?;
                turn.emit(ThreadEvent::MessageChunk { text });
            }
            ScriptDelegation::Hold => {
                turn.cancelled().await;
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn id(&self, bind: &str) -> Result<DelegationId, DriverError> {
        match self.0.get(bind) {
            Some(Binding::Answer(Ok(
                DelegationAnswer::Delegated { delegation }
                | DelegationAnswer::Status { delegation }
                | DelegationAnswer::Cancelled { delegation },
            ))) => Ok(delegation.id.clone()),
            _ => Err(DriverError::new("The script binding has no delegation ID.")),
        }
    }

    async fn answer(
        &mut self,
        bind: &str,
        turn: &Turn,
    ) -> Result<Option<&DelegationReply>, DriverError> {
        let Some(binding) = self.0.get_mut(bind) else {
            return Err(DriverError::new(
                "The script binding has no delegation call.",
            ));
        };
        if let Binding::Pending(pending) = binding {
            let outcome = tokio::select! {
                biased;
                () = turn.cancelled() => return Ok(None),
                reply = pending => reply,
            };
            *binding = Binding::Answer(
                outcome.map_err(|_| DriverError::new("The delegation service stopped."))?,
            );
        }
        match binding {
            Binding::Answer(reply) => Ok(Some(reply)),
            Binding::Pending(_) => Ok(None),
        }
    }
}
