//! Saves the turn opening and starts its driver only if Stop did not win.

use avcode_events::{EngineMessageSource, RejectionKind, StopReason, ThreadEvent, TurnId};

use crate::delegation::channel::{Notice, TurnStart};
use crate::driver::Prompt;
use crate::thread_log::LogError;
use crate::thread_turn;
use crate::turn_stop::TurnStop;

use super::ThreadTask;

impl ThreadTask {
    pub(super) async fn start_prompt(
        &mut self,
        prompt: Prompt,
        recorded: Option<TurnId>,
        stop: Option<TurnStop>,
    ) -> Result<bool, LogError> {
        if recorded.is_none() && !self.can_start_prompt().await {
            return Ok(true);
        }
        let stop = stop.unwrap_or_else(|| self.stops.register(&self.log.id));
        if let Some(turn) = recorded {
            self.log.prompt_accepted(turn.0).await;
        }
        let prepared = self.mode.prepare(&mut self.log).await;
        if let (Err(_), Some(turn)) = (&prepared, recorded) {
            self.notify_end(turn, StopReason::Failed, None);
        }
        if !prepared? {
            if let Some(turn) = recorded {
                let reason = if stop.finish() {
                    StopReason::Cancelled
                } else {
                    StopReason::Failed
                };
                self.close_opening(turn, reason, &stop, prompt.origin.as_ref())
                    .await?;
            }
            self.log.request = None;
            return Ok(true);
        }
        let turn = if let Some(turn) = recorded {
            turn
        } else {
            let turn = TurnId(self.log.next_seq());
            if let Some(source @ EngineMessageSource::AsyncQuestionAnswer) = &prompt.origin {
                self.log
                    .record(ThreadEvent::EngineMessage {
                        text: "Answering the question in Codex.".into(),
                        source: source.clone(),
                    })
                    .await?;
            } else {
                self.log.begin(prompt.text.clone()).await?;
            }
            self.log.prompt_accepted(turn.0).await;
            turn
        };
        self.run_prompt(prompt, turn, stop).await
    }

    async fn can_start_prompt(&mut self) -> bool {
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.harness_update_needed())
        {
            self.log
                .reject(
                    RejectionKind::HarnessUpdateNeeded,
                    avcode_discovery::LaunchFailure::UpdateNeeded.message(),
                )
                .await;
            return false;
        }
        if self.idle_permissions.is_waiting() {
            self.log
                .reject(
                    RejectionKind::Other,
                    "Answer or refuse the waiting permission request before sending a message.",
                )
                .await;
            return false;
        }
        true
    }

    pub(super) async fn run_prompt(
        &mut self,
        prompt: Prompt,
        id: TurnId,
        stop: TurnStop,
    ) -> Result<bool, LogError> {
        self.log.request = None;
        if !stop.begin(id) {
            stop.finish();
            self.close_opening(id, StopReason::Cancelled, &stop, prompt.origin.as_ref())
                .await?;
            return Ok(true);
        }
        if let Err(error) = self.log.record_turn_context(id.0).await {
            self.notify_end(id, StopReason::Failed, None);
            return Err(error);
        }
        let port = self.port(id);
        if let Some(port) = &port {
            let _ = port
                .sender
                .send(Notice::Began(port.origin.clone(), prompt.origin.clone()));
        }
        let turn = TurnStart { prompt, port };
        let started_with = self.mode.effective();
        let keep = Box::pin(thread_turn::run(
            &mut self.session,
            &mut self.inbox,
            &mut self.log,
            &mut self.mode,
            self.cancel_grace,
            (turn, &stop, &mut self.async_questions, &mut self.background),
        ))
        .await;
        if keep.is_err() {
            self.notify_end(id, StopReason::Failed, None);
        }
        if keep? {
            return self.sync_idle_mode(started_with).await;
        }
        Ok(false)
    }

    async fn close_opening(
        &mut self,
        turn: TurnId,
        reason: StopReason,
        stop: &TurnStop,
        origin: Option<&EngineMessageSource>,
    ) -> Result<(), LogError> {
        if stop.cancelled() {
            self.log.record(ThreadEvent::TurnStopRequested).await?;
        }
        let seq = self.log.next_seq();
        let detail = (reason == StopReason::Failed)
            .then(|| "The initial prompt could not run in the effective permission mode.".into());
        let stop_origin = self.mode.has_parent().then(|| stop.origin()).flatten();
        let assignment = matches!(
            origin,
            Some(EngineMessageSource::DelegatedAssignment { .. })
        )
        .then(|| avcode_storage::AssignmentResult {
            opening: turn.0,
            result: crate::delegation::result::AnswerExcerpt::default().finish(reason, Some(seq)),
        });
        self.log
            .end(
                ThreadEvent::TurnEnd {
                    failure: None,
                    stop_origin,
                    reason,
                    detail,
                },
                true,
                stop.end_commit(),
                assignment,
            )
            .await?;
        self.notify_end(turn, reason, Some(seq));
        Ok(())
    }
}
