//! Test-only gates around scripted question boundaries.

use std::sync::Arc;

use avcode_events::QuestionRequest;
use tokio::sync::Notify;

use crate::driver::{DriverError, Turn};
use crate::scripted::{Script, ScriptStep};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    End,
    Fail,
    Withdraw,
    Receive,
}

#[derive(Clone, Debug)]
pub struct Boundary {
    request: QuestionRequest,
    release: Arc<Notify>,
    action: Action,
}

impl PartialEq for Boundary {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.release, &other.release)
    }
}

impl Boundary {
    pub(crate) fn script(request: QuestionRequest, action: Action) -> (Script, Arc<Notify>) {
        let release = Arc::new(Notify::new());
        let boundary = Self {
            request,
            release: release.clone(),
            action,
        };
        let script = Script {
            steps: vec![ScriptStep::QuestionBoundary(boundary)],
            ..Script::default()
        };
        (script, release)
    }

    pub(crate) async fn play(&self, turn: &Turn) -> Result<bool, DriverError> {
        let key = "gated-question";
        let reply = turn.request_question(key.into(), self.request.clone());
        tokio::select! {
            () = turn.cancelled() => return Ok(false),
            () = self.release.notified() => {}
        }
        match self.action {
            Action::End => Ok(true),
            Action::Receive => {
                reply.await;
                Ok(true)
            }
            Action::Fail => Err(DriverError::new("The scripted turn failed.")),
            Action::Withdraw => {
                turn.withdraw_question(key.into());
                reply.await;
                Ok(true)
            }
        }
    }
}
