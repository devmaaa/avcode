//! Routes Claude stdout for as long as the process is live.

use super::activity::{Activity, Attribution};
use super::{LateOutput, reports};
use std::mem;
use std::sync::atomic::Ordering;

use serde_json::Value;
use tokio::sync::{oneshot, watch};

use super::{ControlReply, Frame, Mode, Route, send};
use crate::claude::correlation::Ownership;
use crate::claude::mode::StartupMode;
use crate::claude::task_completion::TaskCompletion;
use crate::claude::{protocol, translate::string};
use crate::harness_process::{Input, MAX_TURN_BYTES, ProcessError};

const MAX_NOTICES: usize = 10;

pub(super) struct Router {
    input: Input,
    initialize: Option<oneshot::Sender<Option<Value>>>,
    route: Option<Route>,
    replies: watch::Sender<Option<ControlReply>>,
    session_id: String,
    pending_session_id: Option<String>,
    notices: usize,
    first_init: bool,
    attached: bool,
    startup_modes: Vec<StartupMode>,
    startup_bytes: usize,
    startup_settings: Option<&'static str>,
    registration: Option<String>,
    late: crate::late_frames::Sender<LateOutput>,
    activity: Activity,
    expected_mode: watch::Receiver<Mode>,
}

pub(super) enum RouteStatus {
    Continue,
    Stop,
}

impl Router {
    pub(super) fn new(
        input: Input,
        initialize: oneshot::Sender<Option<Value>>,
        replies: watch::Sender<Option<ControlReply>>,
        session_id: String,
        expected_mode: watch::Receiver<Mode>,
        late: crate::late_frames::Sender<LateOutput>,
    ) -> Self {
        Self {
            input,
            initialize: Some(initialize),
            route: None,
            replies,
            session_id,
            pending_session_id: None,
            notices: 0,
            first_init: true,
            attached: false,
            startup_modes: Vec::new(),
            startup_bytes: 0,
            startup_settings: None,
            registration: None,
            late,
            activity: Activity::default(),
            expected_mode,
        }
    }

    pub(super) fn with_registration(mut self, registration: Option<String>) -> Self {
        self.registration = registration;
        self
    }

    pub(super) async fn attach(&mut self, route: Route) {
        self.route = Some(route);
        self.attached = true;
        if let Some(id) = self.pending_session_id.take() {
            self.forward(Frame::SessionChanged(id)).await;
        }
        if let Some(scope) = self.startup_settings.take() {
            self.forward(Frame::SettingsNotApplied(scope)).await;
        }
        for mode in mem::take(&mut self.startup_modes) {
            self.forward(Frame::InitialMode(mode)).await;
        }
    }

    pub(super) async fn line(&mut self, line: &[u8]) -> Result<RouteStatus, ProcessError> {
        if !self.attached {
            self.startup_bytes += line.len() + 1;
            if self.startup_bytes > MAX_TURN_BYTES {
                return Err(ProcessError::SetupBudget);
            }
        }
        let value = serde_json::from_slice::<Value>(line).ok();
        if let Some(value) = &value
            && self.route_activity(value, line).await?
        {
            return Ok(RouteStatus::Continue);
        }
        let ownership = self.classify(value.as_ref(), line.len() + 1).await;
        if let Some(value) = &value
            && value["parent_tool_use_id"].is_null()
        {
            if self.session_report(value).await {
                return Ok(RouteStatus::Continue);
            }
            if self.control_response(value).await {
                return Ok(RouteStatus::Continue);
            }
            if let Some(status) = self.inspect_mode(value).await
                && (matches!(status, RouteStatus::Stop)
                    || (value["status"] != "compacting" && value["compact_result"].is_null()))
            {
                return Ok(status);
            }
        }
        self.route_output(ownership, line, value.as_ref()).await?;
        Ok(RouteStatus::Continue)
    }

    async fn route_activity(&mut self, value: &Value, line: &[u8]) -> Result<bool, ProcessError> {
        let explicitly_owned = self
            .route
            .as_ref()
            .is_some_and(|route| route.correlation.explicitly_owns(value));
        if value["type"] == "control_request" && self.activity.holds_output() && !explicitly_owned {
            self.discard(Some(value)).await?;
            return Ok(true);
        }
        let human_open = self
            .route
            .as_ref()
            .is_some_and(|route| route.correlation.owns_untagged());
        match self
            .activity
            .inspect(value, line, &self.session_id, human_open)
        {
            Attribution::Held => {
                self.charge_held_output(line.len() + 1).await;
                Ok(true)
            }
            Attribution::Confirmed(continuation) => {
                self.clear_early();
                self.late.offer(LateOutput::Continuation(continuation));
                Ok(true)
            }
            Attribution::Gap { task, overflow } => {
                self.clear_early();
                self.late
                    .offer(LateOutput::ContinuationGap { task, overflow });
                Ok(value["origin"]["kind"] == "task-notification")
            }
            Attribution::Human(early) => {
                let no_foreign_origin = value["origin"]["kind"]
                    .as_str()
                    .is_none_or(|kind| kind == "human");
                if (explicitly_owned || human_open && no_foreign_origin)
                    && let Some(route) = &mut self.route
                {
                    route.early = early;
                }
                Ok(false)
            }
            Attribution::Pass => Ok(false),
        }
    }

    async fn charge_held_output(&mut self, bytes: usize) {
        if let Some(route) = &mut self.route
            && !route.correlation.ended()
            && !route.charge(bytes)
        {
            self.forward(Frame::BudgetExceeded).await;
            self.route = None;
        }
    }

    async fn route_output(
        &mut self,
        ownership: Ownership,
        line: &[u8],
        value: Option<&Value>,
    ) -> Result<(), ProcessError> {
        match ownership {
            Ownership::Candidate => {
                if let Some(route) = &mut self.route {
                    route.early.push(line);
                }
            }
            Ownership::Confirmed => {
                self.forward_early().await;
                self.forward(Frame::Output(line.into())).await;
            }
            Ownership::Owned => self.forward(Frame::Output(line.into())).await,
            Ownership::DidNotStart => self.forward(Frame::DidNotStart).await,
            Ownership::Acknowledged => {
                self.clear_early();
                self.forward(Frame::Acknowledged).await;
            }
            Ownership::Uncertain => self.forward(Frame::PromptUncertain).await,
            Ownership::Started => {
                self.clear_early();
                self.forward(Frame::Started).await;
            }
            Ownership::Unowned | Ownership::Marker => {
                if value.is_some_and(ends_candidate_prefix) {
                    self.clear_early();
                }
                if ownership == Ownership::Unowned {
                    self.discard(value).await?;
                }
            }
        }
        Ok(())
    }

    async fn forward_early(&mut self) {
        let Some(early) = self.route.as_mut().map(|route| mem::take(&mut route.early)) else {
            return;
        };
        if early.lost {
            self.forward(Frame::EarlyOutputLost).await;
        }
        for bytes in early.frames {
            self.forward(Frame::Output(bytes)).await;
        }
    }

    fn clear_early(&mut self) {
        if let Some(route) = &mut self.route {
            route.early = EarlyFrames::default();
        }
    }

    async fn classify(&mut self, value: Option<&Value>, bytes: usize) -> Ownership {
        let Some(route) = &mut self.route else {
            return Ownership::Unowned;
        };
        if !route.writing.load(Ordering::Acquire) {
            return Ownership::Unowned;
        }
        let was_active = !route.correlation.ended();
        let ownership = match value {
            Some(value) => route.correlation.frame(value),
            None => route.correlation.untagged(),
        };
        if (was_active || ownership == Ownership::Owned) && !route.charge(bytes) {
            self.forward(Frame::BudgetExceeded).await;
            self.route = None;
            return Ownership::Unowned;
        }
        ownership
    }

    async fn control_response(&mut self, value: &Value) -> bool {
        if string(value, "type") != Some("control_response") {
            return false;
        }
        let response = &value["response"];
        let succeeded = string(response, "subtype") == Some("success");
        let id = string(response, "request_id");
        if id == Some(protocol::INITIALIZE_ID) {
            if let Some(initialize) = self.initialize.take() {
                let payload = &response["response"];
                if succeeded && let Some(reported) = reported_mode(payload) {
                    let mode = StartupMode::reported(reported.as_str().unwrap_or_default());
                    self.startup_modes.push(mode);
                }
                let _ = initialize.send(succeeded.then(|| payload.clone()));
            }
        } else if let Some(id) = id.filter(|id| {
            id.starts_with(protocol::MODE_ID_PREFIX) || id.starts_with(protocol::CHOICE_ID_PREFIX)
        }) {
            self.replies.send_replace(Some(ControlReply {
                id: id.to_owned(),
                accepted: succeeded,
                mode: reported_mode(&response["response"])
                    .map(|mode| mode.as_str().unwrap_or_default().to_owned()),
                error_code: string(response, "error_code")
                    .or_else(|| string(&response["response"], "error_code"))
                    .map(str::to_owned),
            }));
        } else if self
            .route
            .as_ref()
            .is_some_and(|route| id == Some(route.interrupt_id.as_str()))
        {
            let queued = response["response"]["still_queued"].as_array();
            self.forward(Frame::InterruptAck(
                succeeded && queued.is_none_or(Vec::is_empty),
            ))
            .await;
        } else {
            self.notice("discarded unmatched control response");
        }
        true
    }

    async fn session_report(&mut self, value: &Value) -> bool {
        if value["session_id"] != self.session_id {
            return false;
        }
        if let Some(scope) = reports::settings_warning(value) {
            if self.is_idle() {
                self.startup_settings = Some(scope);
            } else {
                self.forward(Frame::SettingsNotApplied(scope)).await;
            }
            return true;
        }
        if let Some(notice) = reports::writes_lost(value, &self.session_id) {
            if self.is_idle() {
                self.late.offer(LateOutput::Notice(notice));
            } else {
                self.forward(Frame::SessionNotice(notice)).await;
            }
            return true;
        }
        false
    }

    async fn inspect_mode(&mut self, value: &Value) -> Option<RouteStatus> {
        if string(value, "type") != Some("system") {
            return None;
        }
        let reported = string(value, "permissionMode");
        let mode = reported.and_then(Mode::reported);
        match string(value, "subtype") {
            Some("init") => Some(self.inspect_init(value, reported, mode).await),
            Some("status") if reported.is_some() => {
                match mode {
                    Some(mode) => return Some(self.route_mode(mode).await),
                    None if reported != Some("plan") => {
                        self.notice("status reported an unknown permission mode");
                        if self.attached && self.is_idle() {
                            return Some(self.check_idle_mode(StartupMode::Unrecognized));
                        }
                    }
                    None => {}
                }
                Some(RouteStatus::Continue)
            }
            _ => None,
        }
    }

    async fn inspect_init(
        &mut self,
        value: &Value,
        reported: Option<&str>,
        mode: Option<Mode>,
    ) -> RouteStatus {
        self.inspect_session_id(value).await;
        self.inspect_registration(value).await;
        if !mem::replace(&mut self.first_init, false) {
            return match mode {
                Some(mode) => self.route_mode(mode).await,
                None => RouteStatus::Continue,
            };
        }
        let report = reported.map_or(StartupMode::Missing, StartupMode::reported);
        if !self.attached {
            self.startup_modes.push(report);
        } else if self.is_idle() {
            return self.check_idle_mode(report);
        } else {
            self.forward(Frame::InitialMode(report)).await;
        }
        RouteStatus::Continue
    }

    async fn inspect_registration(&mut self, value: &Value) {
        if self
            .registration
            .as_deref()
            .is_some_and(|name| reports::mcp_failed(value, name))
        {
            self.registration = None;
            if self.is_idle() {
                self.late.offer(LateOutput::McpUnavailable);
            } else {
                self.forward(Frame::McpUnavailable).await;
            }
        }
    }

    async fn inspect_session_id(&mut self, value: &Value) {
        let Some(id) = string(value, "session_id")
            .filter(|id| !id.is_empty() && id.len() <= 256 && *id != self.session_id)
        else {
            return;
        };
        self.notice("init reported a different harness session id");
        self.activity.reset();
        self.session_id = id.to_owned();
        if self.is_idle() {
            self.pending_session_id = Some(id.to_owned());
        } else {
            self.forward(Frame::SessionChanged(id.to_owned())).await;
        }
    }

    async fn route_mode(&mut self, mode: Mode) -> RouteStatus {
        if !self.attached {
            // Bound reports before the first prompt. A drift at startup must
            // remain visible even if another report arrives after it.
            if self.startup_modes.len() >= 8 {
                return RouteStatus::Stop;
            }
            self.startup_modes.push(StartupMode::Reported(mode));
        } else if self.is_idle() {
            return self.check_idle_mode(StartupMode::Reported(mode));
        } else {
            self.forward(Frame::ReportedMode(mode)).await;
        }
        RouteStatus::Continue
    }

    fn is_idle(&self) -> bool {
        self.route
            .as_ref()
            .is_none_or(|route| route.correlation.ended() || route.frames.is_closed())
    }

    fn check_idle_mode(&self, report: StartupMode) -> RouteStatus {
        if matches!(report, StartupMode::Reported(mode) if mode == *self.expected_mode.borrow()) {
            RouteStatus::Continue
        } else {
            log::debug!("Claude Code reported a different permission mode while idle");
            RouteStatus::Stop
        }
    }

    async fn discard(&mut self, value: Option<&Value>) -> Result<(), ProcessError> {
        if let Some(message) = value {
            if native_output(message)
                && message["session_id"]
                    .as_str()
                    .is_none_or(|id| id == self.session_id)
            {
                self.late.offer(LateOutput::Wire(message.clone()));
                return Ok(());
            }
            match string(message, "type") {
                Some("control_request") => {
                    if let Some(id) = string(message, "request_id")
                        .filter(|id| crate::thread_log::bounded_harness_id(id))
                    {
                        let reply =
                            if string(&message["request"], "subtype") == Some("can_use_tool") {
                                protocol::deny_permission(id)
                            } else {
                                protocol::unsupported_control(id)
                            };
                        send(&self.input, &reply).await?;
                    }
                }
                Some("keep_alive" | "rate_limit_event" | "command_lifecycle") => return Ok(()),
                _ => {}
            }
        }
        self.notice("discarded stdout that belongs to no active prompt");
        Ok(())
    }

    async fn forward(&mut self, frame: Frame) {
        if let Some(route) = &self.route
            && let Err(error) = route.frames.send(frame).await
        {
            self.route = None;
            if let Frame::Output(line) = error.0
                && let Ok(message) = serde_json::from_slice(&line)
                && native_output(&message)
            {
                self.late.offer(LateOutput::Wire(message));
            }
        }
    }

    fn notice(&mut self, message: &str) {
        if self.notices < MAX_NOTICES {
            self.notices += 1;
            log::debug!("Claude Code: {message}");
        }
    }
}

fn ends_candidate_prefix(value: &Value) -> bool {
    matches!(string(value, "type"), Some("result" | "command_lifecycle"))
        || !value["user_message_uuid"].is_null()
        || !value["user_message_uuids"].is_null()
}

fn native_output(message: &Value) -> bool {
    TaskCompletion::from_frame(message).is_some()
        || (matches!(
            string(message, "type"),
            Some("assistant" | "stream_event" | "user" | "tool_progress")
        ) && ["parent_tool_use_id", "agent_id"].into_iter().any(|field| {
            string(message, field).is_some_and(|id| !id.is_empty() && id.len() <= 256)
        }))
}

fn reported_mode(payload: &Value) -> Option<&Value> {
    payload
        .get("current_permission_mode")
        .or_else(|| payload.get("permissionMode"))
        .or_else(|| payload.get("mode"))
}

impl Route {
    fn charge(&mut self, bytes: usize) -> bool {
        self.bytes += bytes;
        self.bytes <= MAX_TURN_BYTES
    }
}

#[derive(Debug, Default)]
pub(super) struct EarlyFrames {
    pub(super) frames: Vec<Box<[u8]>>,
    bytes: usize,
    pub(super) lost: bool,
}

impl EarlyFrames {
    pub(super) fn push(&mut self, line: &[u8]) {
        if self.lost {
            return;
        }
        self.bytes += line.len() + 1;
        if self.bytes > 512 * 1024 || self.frames.len() == 256 {
            self.frames.clear();
            self.lost = true;
        } else {
            self.frames.push(line.into());
        }
    }
}
