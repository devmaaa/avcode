//! Admits, authorizes and commits a delegated thread on the inherited folder.

use avcode_events::{
    Delegate, DelegationError, DelegationErrorCode as Code, DelegationId, DelegationRequest,
    DelegationState, DelegationStatus, PermissionModeCause, PermissionOption, PermissionOptionId,
    PermissionOptionKind, PermissionOutcome, ThreadEvent, ThreadId, ToolCall, ToolCallContent,
    ToolCallId, ToolCallUpdate, ToolKind, ToolStatus, TurnId,
};
use avcode_storage::{DelegationAssignment, DelegationLedger, DelegationReceipt, ThreadRecord};
use tokio::sync::oneshot;

use crate::delegation::GRANT;
use crate::delegation::channel::{Caller, Notice, Origin, PermissionAnswer};
use crate::delegation::policy::{
    canonical_task, capacity, cohort_mut, error, refused, refused_task, validate,
};
use crate::delegation::result::preview;
use crate::driver::{PermissionDetails, PermissionRequest};
use crate::thread_mode::known;

use super::{EngineTask, write};

impl EngineTask {
    pub(super) async fn request_delegation(
        &mut self,
        origin: Origin,
        args: Delegate,
        mut reply: Caller,
    ) {
        if reply.withdrew() {
            return;
        }
        let (parent, cohort) = match self.delegation_origin(&origin).await {
            Ok(value) => value,
            Err(failure) => {
                if validate(&args).is_ok() {
                    self.record_refusal_without_ledger(&origin, &args.client_request_id, &failure)
                        .await;
                }
                reply.send(Err(failure));
                return;
            }
        };
        let ledger = self.ledger(&origin.thread);
        if let Some(receipt) = ledger.requests.iter().find(|receipt| {
            receipt.turn == origin.turn && receipt.args.client_request_id == args.client_request_id
        }) {
            self.repeat_launch(receipt, &args, reply);
            return;
        }
        if let Err(failure) = validate(&args) {
            reply.send(Err(failure));
            return;
        }
        let canonical = canonical_task(&args.task);
        if ledger
            .requests
            .iter()
            .any(|receipt| receipt.turn == origin.turn && refused_task(receipt, &canonical))
        {
            reply.send(Err(error(Code::PersonRefused)));
            return;
        }
        let client_request_id = args.client_request_id.clone();
        let can_request_permission =
            known(parent.permission_mode) > avcode_events::PermissionMode::ReadOnly;
        let result = match self.proposal(&parent, origin.turn, cohort, &args, &ledger) {
            Ok(assignment) => self.ask_to_launch(parent, ledger, args, assignment).await,
            Err(failure) => self.rejected_launch(&origin, ledger, args, failure).await,
        };
        match result {
            Ok(id) => {
                if can_request_permission {
                    reply.accepted();
                }
                self.delegation.waiters.entry(id).or_default().push(reply);
            }
            Err(failure) => {
                self.record_refusal_without_ledger(&origin, &client_request_id, &failure)
                    .await;
                reply.send(Err(failure));
            }
        }
    }

    fn repeat_launch(&mut self, receipt: &DelegationReceipt, args: &Delegate, reply: Caller) {
        if receipt.args != *args {
            let code = if refused_task(receipt, &canonical_task(&args.task)) {
                Code::PersonRefused
            } else {
                Code::RequestConflict
            };
            reply.send(Err(error(code)));
        } else if let Some(answer) = &receipt.reply {
            reply.send(answer.clone());
        } else if let Some(item) = &receipt.assignment {
            self.delegation
                .waiters
                .entry(item.status.id.clone())
                .or_default()
                .push(reply);
        }
    }

    fn proposal(
        &self,
        parent: &ThreadRecord,
        turn: TurnId,
        cohort: TurnId,
        args: &Delegate,
        ledger: &DelegationLedger,
    ) -> Result<DelegationAssignment, DelegationError> {
        let targets = self
            .config
            .delegation_catalogue
            .targets(&parent.info.driver);
        let harness = args
            .harness
            .or_else(|| targets.first().map(|target| target.selection.harness))
            .ok_or_else(|| error(Code::HarnessUnavailable))?;
        let mut targets = targets
            .iter()
            .filter(|target| target.selection.harness == harness)
            .peekable();
        if targets.peek().is_none() {
            return Err(error(Code::HarnessUnavailable));
        }
        let target = targets
            .find(|target| {
                args.model
                    .as_ref()
                    .is_none_or(|model| target.selection.model == *model)
            })
            .ok_or_else(|| error(Code::ModelUnsupported))?;
        let parent_mode = known(parent.permission_mode);
        let requested_mode = args.permission_mode.unwrap_or(parent_mode);
        let effective_mode = requested_mode.min(parent_mode);
        capacity(ledger, self.delegation.roots.values(), cohort, harness).check()?;
        let id = new_delegation_id();
        let title = args
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| task_title(&args.task));
        let selection = target.selection.clone();
        let request = DelegationRequest {
            id: id.clone(),
            turn,
            cohort,
            client_request_id: args.client_request_id.clone(),
            tool_call: ToolCallId::new(id.0.clone()),
            title: title.clone(),
            selection: selection.clone(),
            requested_mode,
            assignment: Some(args.task.as_str().into()),
            effective_mode: Some(effective_mode),
            mode_narrowing: (effective_mode < requested_mode)
                .then_some(PermissionModeCause::Parent),
            working_directory: parent.working_directory.clone(),
        };
        let status = DelegationStatus {
            id,
            title,
            selection,
            effective_mode,
            state: DelegationState::AwaitingPermission,
            child: None,
            pending_permissions: Vec::new(),
        };
        Ok(DelegationAssignment {
            request,
            status,
            child_turn: None,
            permission_at_request: parent_mode,
            reported: false,
        })
    }

    async fn rejected_launch(
        &mut self,
        origin: &Origin,
        mut ledger: DelegationLedger,
        args: Delegate,
        failure: DelegationError,
    ) -> Result<DelegationId, DelegationError> {
        let event = Self::launch_refusal(new_delegation_id(), failure.clone());
        ledger.requests.push(DelegationReceipt {
            turn: origin.turn,
            args,
            reply: Some(Err(failure.clone())),
            assignment: None,
        });
        self.save_ledger(&origin.thread, ledger, vec![event])
            .await?;
        Err(failure)
    }

    async fn ask_to_launch(
        &mut self,
        parent: ThreadRecord,
        mut ledger: DelegationLedger,
        args: Delegate,
        assignment: DelegationAssignment,
    ) -> Result<DelegationId, DelegationError> {
        let id = assignment.status.id.clone();
        let thread = parent.info.id;
        let authority = Some((assignment.request.turn, known(parent.permission_mode)));
        let (permission, answer) = permission_request(&assignment);
        let events = vec![
            ThreadEvent::ToolCall(tool_card(&assignment, &args.task)),
            ThreadEvent::DelegationRequested(assignment.request.clone()),
        ];
        cohort_mut(&mut ledger, assignment.request.cohort);
        ledger.requests.push(DelegationReceipt {
            turn: assignment.request.turn,
            args,
            reply: None,
            assignment: Some(assignment),
        });
        self.journal(&thread, write(ledger), events, authority, Some(permission))
            .await?;
        let sender = self.delegation.sender.clone();
        let requested = id.clone();
        tokio::spawn(async move {
            let decision = match answer.await {
                Ok(PermissionOutcome::Selected { option })
                    if matches!(option.0.as_str(), "allow" | "always") =>
                {
                    PermissionAnswer::Allow
                }
                Ok(PermissionOutcome::Selected { .. }) => PermissionAnswer::Refuse,
                _ => PermissionAnswer::TurnEnded,
            };
            let _ = sender.send(Notice::Permission(thread, requested, decision));
        });
        Ok(id)
    }

    pub(super) async fn delegation_permission(
        &mut self,
        parent: ThreadId,
        id: DelegationId,
        answer: PermissionAnswer,
    ) {
        let ledger = self.ledger(&parent);
        let Some(index) = pending_index(&ledger, &id) else {
            return;
        };
        if self.delegation.all_callers_gone(&id) {
            let _ = self.cancel_assignment(&parent, &id).await;
            return;
        }
        let key = (
            ledger.requests[index].turn,
            ledger.requests[index].args.client_request_id.clone(),
        );
        let result = match answer {
            PermissionAnswer::Allow => self.launch(&parent, ledger, index).await,
            PermissionAnswer::Refuse => {
                let cause = self
                    .person_or_mode_refusal(&parent, &ledger.requests[index])
                    .await;
                let code = if cause == avcode_events::DelegationRefusal::Person {
                    Code::PersonRefused
                } else {
                    Code::PermissionCeiling
                };
                Err(refused(code, cause))
            }
            PermissionAnswer::TurnEnded => Err(error(Code::NoActiveTurn)),
        };
        if let Err(failure) = &result
            && self
                .reject_pending(&parent, &id, failure.clone())
                .await
                .is_err()
        {
            let failure = error(Code::StorageUnavailable);
            self.delegation
                .unavailable_refusals
                .insert((parent.clone(), key.0, key.1));
            self.record_refusal(&parent, Self::launch_refusal(id.clone(), failure.clone()))
                .await;
            self.delegation.resolve(&id, &Err(failure));
        } else {
            self.delegation.resolve(&id, &result);
        }
        self.delegation.ready.insert(parent);
    }

    pub(super) async fn reject_pending(
        &mut self,
        parent: &ThreadId,
        id: &DelegationId,
        failure: DelegationError,
    ) -> Result<(), DelegationError> {
        let mut ledger = self.ledger(parent);
        let Some(index) = pending_index(&ledger, id) else {
            return Ok(());
        };
        let events = reject_receipt(&mut ledger.requests[index], failure)
            .ok_or_else(|| error(Code::NotFound))?;
        self.save_ledger(parent, ledger, events).await
    }
}

fn new_delegation_id() -> DelegationId {
    DelegationId(uuid::Uuid::new_v4().to_string())
}

pub(super) fn reject_receipt(
    receipt: &mut DelegationReceipt,
    failure: DelegationError,
) -> Option<Vec<ThreadEvent>> {
    let item = receipt.assignment.as_mut()?;
    item.status.state = DelegationState::Rejected {
        error: failure.clone(),
    };
    receipt.reply = Some(Err(failure));
    Some(vec![
        state_change(item),
        tool_finished(item, ToolStatus::Failed),
    ])
}

fn pending_index(ledger: &DelegationLedger, id: &DelegationId) -> Option<usize> {
    ledger.requests.iter().position(|receipt| {
        receipt.reply.is_none()
            && receipt
                .assignment
                .as_ref()
                .is_some_and(|item| &item.status.id == id)
    })
}

fn task_title(task: &str) -> String {
    let title = task
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Delegated task");
    title[..title.floor_char_boundary(120)].to_owned()
}

fn tool_card(assignment: &DelegationAssignment, task: &str) -> ToolCall {
    let request = &assignment.request;
    let mut call = ToolCall::new(
        request.tool_call.clone(),
        format!("Delegate {}", request.title),
        ToolKind::Delegate,
    );
    let text = format!(
        "{:?} · {}\nFolder: {}\nPermission mode: {:?}\n\n{}",
        request.selection.harness,
        request.selection.model,
        request.working_directory.as_deref().unwrap_or("/project"),
        assignment.status.effective_mode,
        preview(task),
    );
    call.content.push(ToolCallContent::Text { text });
    call
}

fn permission_request(
    assignment: &DelegationAssignment,
) -> (PermissionRequest, oneshot::Receiver<PermissionOutcome>) {
    let (reply, answer) = oneshot::channel();
    let options = [
        ("allow", "Allow once", PermissionOptionKind::AllowOnce),
        (
            "always",
            "Allow for the rest of this thread",
            PermissionOptionKind::AllowAlways,
        ),
        ("reject", "Reject", PermissionOptionKind::RejectOnce),
    ]
    .into_iter()
    .map(|(id, label, kind)| PermissionOption {
        id: PermissionOptionId::new(id),
        label: label.to_owned(),
        kind,
    })
    .collect();
    (
        PermissionRequest {
            tool_call: assignment.request.tool_call.clone(),
            options,
            reply,
            key: Some(assignment.status.id.0.clone()),
            details: PermissionDetails {
                kind: ToolKind::Delegate,
                grant: Some(GRANT.to_owned()),
                engine_decides: true,
                ..PermissionDetails::default()
            },
        },
        answer,
    )
}

pub(super) fn state_change(item: &DelegationAssignment) -> ThreadEvent {
    ThreadEvent::DelegationChanged {
        delegation: item.status.id.clone(),
        state: item.status.state.clone(),
    }
}

pub(super) fn tool_finished(item: &DelegationAssignment, status: ToolStatus) -> ThreadEvent {
    ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(item.request.tool_call.clone()).status(status))
}
