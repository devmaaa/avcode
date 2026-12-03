//! The ACP driver boundary used by the thread task.

use avcode_events::{PermissionMode, StopReason, ThreadEvent};

use crate::driver::{BoxFuture, DriverError, DriverSession, IdleOutput, Prompt, Turn};

use super::{AcpSession, Error, protocol};

impl DriverSession for AcpSession {
    fn harness_update_needed(&self) -> bool {
        self.config.update_needed()
    }

    fn next_idle(&mut self) -> BoxFuture<'_, IdleOutput> {
        Box::pin(async move {
            let Some(live) = self.live.as_mut() else {
                return std::future::pending().await;
            };
            let output = live.next_idle(self.reporter.as_ref()).await;
            if matches!(output, IdleOutput::SessionClosed(_)) {
                self.live = None;
            }
            output
        })
    }

    fn stop_idle(&mut self) -> BoxFuture<'_, Option<Vec<ThreadEvent>>> {
        Box::pin(async move {
            let mut live = self.live.take()?;
            let _ = tokio::time::timeout(
                self.cancel_grace,
                live.connection.send(protocol::cancel(&live.session)),
            )
            .await;
            live.connection.stop().await;
            let mut events = live.disconnected_events();
            events.push(ThreadEvent::EngineNotice {
                text: "Stopped the Antigravity connection. Final outcomes may be incomplete."
                    .into(),
            });
            Some(events)
        })
    }

    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        if let Some(live) = &self.live {
            live.modes
                .select(self.config.harness.modes, requested)
                .map(|mode| mode.mode)
        } else {
            self.config.allows(requested).then_some(requested)
        }
    }

    fn apply_permission_mode(
        &mut self,
        mode: PermissionMode,
    ) -> BoxFuture<'_, Result<Option<PermissionMode>, DriverError>> {
        Box::pin(async move {
            let Some(mut live) = self.live.take().filter(|live| !live.connection.is_closed())
            else {
                return Ok(None);
            };
            let result: Result<Option<PermissionMode>, Error> = async {
                let target = live
                    .modes
                    .select(self.config.harness.modes, mode)
                    .ok_or(Error::NoPermissionMode)?;
                if target.mode < mode {
                    return Ok(Some(target.mode));
                }
                let mut inbox = live.connection.attach().await?;
                let actual = live
                    .modes
                    .set(
                        &mut live.connection,
                        &mut inbox,
                        &live.session,
                        self.config.harness.modes,
                        target,
                    )
                    .await?;
                live.collect_mode_updates(&mut inbox);
                inbox
                    .finish_observing(&live.connection, |message| {
                        live.deferred.push_back(message.clone());
                    })
                    .await?;
                Ok((actual != target.mode).then_some(actual))
            }
            .await;
            if result.is_ok() {
                self.live = Some(live);
            }
            result.map_err(|error| error.into_driver_error(self.config.harness.name))
        })
    }

    fn run_turn(
        &mut self,
        prompt: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        Box::pin(async move {
            match self.run(&prompt.framed_text(), &turn).await {
                Err(Error::ContextLimit) => Ok(StopReason::ContextWindowExceeded),
                Err(Error::UsageLimit(reset)) => {
                    if let Some(reset_at_ms) = reset {
                        turn.emit(ThreadEvent::UsageLimits(avcode_events::UsageLimits {
                            primary: Some(avcode_events::UsageWindow {
                                reset_at_ms: Some(reset_at_ms),
                                ..avcode_events::UsageWindow::default()
                            }),
                            secondary: None,
                        }));
                    }
                    Ok(StopReason::UsageLimit)
                }
                Err(Error::CompletionUnconfirmed) => {
                    turn.emit(ThreadEvent::EngineNotice {
                        text: "Antigravity did not confirm that the prompt ended within one hour. The saved harness session was kept and the prompt was not resent.".into(),
                    });
                    Ok(StopReason::Interrupted)
                }
                result => result.map_err(|error| error.into_driver_error(self.config.harness.name)),
            }
        })
    }
}
