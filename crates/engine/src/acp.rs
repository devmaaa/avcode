//! A native ACP v1 harness connection, owned by a single thread.

mod choice;
mod config;
mod connection;
mod error;
mod exchange;
mod late;
mod mode;
mod permission;
mod protocol;
mod questions;
mod saved_session;
mod translate;

use std::path::PathBuf;
use std::time::Duration;

use avcode_events::{PermissionMode, StopReason, ThreadEvent};
use serde_json::json;

use crate::driver::{BoxFuture, DriverError, DriverSession, Prompt, Turn};
use crate::harness_process::ProcessGroups;

pub use self::config::AcpConfig;
use self::connection::Inbox;
use self::error::Error;
use self::exchange::Exchange;

const STOP_RESERVE: Duration = Duration::from_millis(150);

#[derive(Debug)]
pub(crate) struct AcpSession {
    config: AcpConfig,
    directory: PathBuf,
    groups: ProcessGroups,
    live: Option<Live>,
    tool_server: Option<crate::tool_server::Registration>,
    saved: Option<String>,
    cancel_grace: Duration,
    reporter: Option<crate::catalogue::Reporter>,
}

#[derive(Debug)]
struct Live {
    connection: connection::Connection,
    session: String,
    modes: mode::Offer,
    choices: choice::Choices,
    subagents: translate::native::Subagents,
    announcements: Vec<ThreadEvent>,
}

enum Preparation {
    Ready,
    Cancelled { keep: bool },
}

impl AcpSession {
    pub(crate) fn new(
        config: AcpConfig,
        directory: PathBuf,
        groups: ProcessGroups,
        cancel_grace: Duration,
        saved: Option<String>,
    ) -> Result<Self, String> {
        if !config.executable.is_absolute() {
            return Err(format!(
                "the {} driver's executable must be an absolute path",
                config.harness.name
            ));
        }
        if !directory.is_absolute() || directory.to_str().is_none() {
            return Err(format!(
                "the {} driver requires an absolute UTF-8 working folder",
                config.harness.name
            ));
        }
        Ok(Self {
            config,
            directory,
            groups,
            live: None,
            tool_server: None,
            saved,
            // Reserve time for the shared process-group shutdown.
            cancel_grace: cancel_grace.saturating_sub(STOP_RESERVE),
            reporter: None,
        })
    }

    /// Reports the models and levels a fresh session offers.
    pub(crate) fn with_catalogue(mut self, reporter: crate::catalogue::Reporter) -> Self {
        self.reporter = Some(reporter);
        self
    }

    pub(crate) fn with_tool_server(
        mut self,
        registration: Option<crate::tool_server::Registration>,
    ) -> Self {
        self.tool_server = registration;
        self
    }

    async fn open(&self) -> Result<(Live, Inbox, bool), Error> {
        let mut connection = self.config.launch(&self.directory, &self.groups)?;
        if let Some(registration) = &self.tool_server {
            registration.attach_process(&connection.process);
        }
        let mut inbox = connection.attach().await?;
        let init = inbox
            .control(&mut connection, "initialize", protocol::initialize())
            .await?;
        let version = init["protocolVersion"]
            .as_u64()
            .ok_or(Error::InvalidReply("initialize"))?;
        if version != protocol::VERSION {
            return Err(Error::ProtocolVersion(version));
        }
        let cwd = self
            .directory
            .to_str()
            .ok_or(Error::InvalidReply("working folder"))?;
        let servers: Vec<_> = self
            .tool_server
            .iter()
            .map(crate::tool_server::Registration::acp)
            .collect();
        if let Some(id) = &self.saved
            && let Some(restored) = saved_session::reopen(
                &mut connection,
                &mut inbox,
                &init["agentCapabilities"],
                cwd,
                id,
                &servers,
            )
            .await?
        {
            restored.choices.publish(self.reporter.as_ref());
            return Ok((
                Live {
                    connection,
                    session: id.clone(),
                    modes: restored.modes,
                    choices: restored.choices,
                    subagents: restored.subagents,
                    announcements: restored.announcements,
                },
                inbox,
                false,
            ));
        }
        let result = inbox
            .control(
                &mut connection,
                "session/new",
                json!({"cwd": cwd, "mcpServers": servers}),
            )
            .await?;
        let session = result["sessionId"]
            .as_str()
            .filter(|id| !id.trim().is_empty())
            .ok_or(Error::InvalidReply("session/new"))?
            .to_owned();
        let modes = mode::Offer::parse(&result);
        let choices = choice::Choices::parse(&result);
        choices.publish(self.reporter.as_ref());
        Ok((
            Live {
                connection,
                session,
                modes,
                choices,
                subagents: translate::native::Subagents::default(),
                announcements: Vec::new(),
            },
            inbox,
            true,
        ))
    }

    async fn open_compatible(&mut self, turn: &Turn) -> Result<(Live, Inbox, bool), Error> {
        let result = self.open().await;
        if self.tool_server.is_some() && matches!(result, Err(Error::ToolServerUnsupported)) {
            self.tool_server = None;
            turn.emit(ThreadEvent::ToolServerUnavailable);
            return self.open().await;
        }
        result
    }

    async fn run(&mut self, prompt: &str, turn: &Turn) -> Result<StopReason, Error> {
        if let Some(mut live) = self.live.take() {
            live.drain_late(turn, self.reporter.as_ref());
            if !live.connection.is_closed()
                && let Some((result, keep)) = self.on_cached(&mut live, prompt, turn).await
            {
                return self.finish(live, result, keep).await;
            }
            live.connection.stop().await;
            live.drain_late(turn, self.reporter.as_ref());
        }
        let (mut live, mut inbox, created) = tokio::select! {
            biased;
            () = turn.cancelled() => return Ok(StopReason::Cancelled),
            opened = self.open_compatible(turn) => opened?,
        };
        // Once creation succeeds, finish saving the link before honouring a
        // cancellation. The engine could otherwise save an id this driver lost.
        if created {
            if self.saved.is_some() {
                turn.emit(ThreadEvent::HarnessSessionReset);
            }
            turn.report_harness_session_id(live.session.clone()).await?;
            self.saved = Some(live.session.clone());
        }
        let prepared = self.prepare_or_cancel(&mut live, &mut inbox, turn).await?;
        live.collect_mode_updates(&mut inbox);
        let (result, keep) = self
            .after_preparation(&mut live, &mut inbox, prepared, prompt, turn)
            .await;
        self.finish(live, result, keep).await
    }

    async fn on_cached(
        &self,
        live: &mut Live,
        prompt: &str,
        turn: &Turn,
    ) -> Option<(Result<StopReason, Error>, bool)> {
        let mut inbox = match live.connection.attach().await {
            Ok(inbox) => inbox,
            Err(error) if error.disconnected() => return None,
            Err(error) => return Some((Err(error), false)),
        };
        let prepared = match self.prepare_or_cancel(live, &mut inbox, turn).await {
            Ok(prepared) => prepared,
            Err(error) if error.disconnected() => return None,
            Err(error) => return Some((Err(error), false)),
        };
        live.collect_mode_updates(&mut inbox);
        let (result, keep) = self
            .after_preparation(live, &mut inbox, prepared, prompt, turn)
            .await;
        if matches!(result, Err(Error::PromptUnsent(_))) {
            return None;
        }
        Some((result, keep))
    }

    async fn prepare_or_cancel(
        &self,
        live: &mut Live,
        inbox: &mut Inbox,
        turn: &Turn,
    ) -> Result<Preparation, Error> {
        let preparing = self.prepare(live, inbox, turn);
        tokio::pin!(preparing);
        tokio::select! {
            biased;
            () = turn.cancelled() => {
                let keep = tokio::time::timeout(self.cancel_grace, &mut preparing)
                    .await
                    .is_ok_and(|result| result.is_ok());
                Ok(Preparation::Cancelled { keep })
            }
            result = &mut preparing => result.map(|()| Preparation::Ready),
        }
    }

    async fn prepare(&self, live: &mut Live, inbox: &mut Inbox, turn: &Turn) -> Result<(), Error> {
        loop {
            if turn.is_cancelled() {
                return Ok(());
            }
            let requested = turn.permission_mode();
            let target = live
                .modes
                .select(self.config.harness.modes, requested)
                .ok_or(Error::NoPermissionMode)?;
            if target.mode != requested {
                let held = turn
                    .report_permission_fallback(requested, target.mode)
                    .await?;
                if held != target.mode {
                    continue;
                }
            }
            if turn.is_cancelled() {
                return Ok(());
            }
            let actual = live
                .modes
                .set(
                    &mut live.connection,
                    inbox,
                    &live.session,
                    self.config.harness.modes,
                    target,
                )
                .await?;
            if actual != target.mode {
                let held = turn.report_permission_fallback(target.mode, actual).await?;
                if held != actual {
                    continue;
                }
            }
            if live
                .modes
                .select(self.config.harness.modes, turn.permission_mode())
                .is_some_and(|selection| selection.mode == actual)
            {
                live.verify_pre_prompt_updates(inbox, self.config.harness.modes, actual)?;
                let events = live
                    .choices
                    .apply(
                        &mut live.connection,
                        inbox,
                        &live.session,
                        turn.model_choice(),
                    )
                    .await?;
                for event in events {
                    turn.emit(event);
                }
                inbox.ready_updates(&live.connection).await?;
                live.verify_pre_prompt_updates(inbox, self.config.harness.modes, actual)?;
                live.choices.publish(self.reporter.as_ref());
                for event in live.choices.reports() {
                    turn.emit(event);
                }
                if turn.permission_mode() >= actual {
                    return Ok(());
                }
            }
        }
    }

    async fn after_preparation(
        &self,
        live: &mut Live,
        inbox: &mut Inbox,
        prepared: Preparation,
        prompt: &str,
        turn: &Turn,
    ) -> (Result<StopReason, Error>, bool) {
        let keep = match prepared {
            Preparation::Cancelled { keep } => Some(keep),
            Preparation::Ready if turn.is_cancelled() => Some(true),
            Preparation::Ready => None,
        };
        if let Some(keep) = keep {
            return (
                Ok(StopReason::Cancelled),
                keep && inbox.finish(&live.connection).await.is_ok(),
            );
        }
        for event in live.announcements.drain(..) {
            turn.emit(event);
        }
        let mut exchange = Exchange::new(
            &live.session,
            self.config.harness.modes,
            (&mut live.modes, &mut live.choices),
            &mut live.subagents,
            turn,
            self.reporter.as_ref(),
        );
        let result = exchange
            .run(&mut live.connection, inbox, prompt, self.cancel_grace)
            .await;
        let questions_settled = exchange.close_questions(&live.connection).await.is_ok();
        exchange.emit_usage();
        let keep = questions_settled
            && result.is_ok()
            && inbox
                .finish_observing(&live.connection, |params| {
                    for event in live.subagents.update(&live.session, params).events {
                        turn.emit(event);
                    }
                })
                .await
                .is_ok();
        if !keep {
            for event in live
                .subagents
                .incomplete(avcode_events::NativeTimelineGapReason::DriverDisconnected)
            {
                turn.emit(event);
            }
        }
        (result, keep)
    }

    async fn finish(
        &mut self,
        live: Live,
        result: Result<StopReason, Error>,
        keep: bool,
    ) -> Result<StopReason, Error> {
        if keep {
            self.live = Some(live);
        } else {
            live.connection.stop().await;
        }
        match result {
            Err(Error::CancelTimeout) => Ok(StopReason::Cancelled),
            result => result,
        }
    }
}

impl DriverSession for AcpSession {
    fn next_native_events(&mut self) -> BoxFuture<'_, Vec<ThreadEvent>> {
        Box::pin(async move {
            let Some(live) = self.live.as_mut() else {
                return std::future::pending().await;
            };
            if !live.announcements.is_empty() {
                return std::mem::take(&mut live.announcements);
            }
            let frame = live.connection.late.next().await;
            let disconnected = matches!(frame, crate::late_frames::Frame::Disconnected);
            let events = live.apply_late(frame, self.reporter.as_ref());
            if disconnected {
                self.live = None;
            }
            events
        })
    }

    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        if let Some(live) = &self.live {
            live.modes
                .select(self.config.harness.modes, requested)
                .map(|mode| mode.mode)
        } else {
            Some(requested.max(PermissionMode::ReadOnly))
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
                    .finish_observing(&live.connection, |params| {
                        live.announcements
                            .extend(live.subagents.update(&live.session, params).events);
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
                result => result.map_err(|error| error.into_driver_error(self.config.harness.name)),
            }
        })
    }
}
