//! Prepares and commits a full delegated thread before opening its driver turn.

use avcode_events::{
    Delegate, DelegationAnswer, DelegationError, DelegationErrorCode as Code, DelegationLink,
    DelegationReply, DelegationState, EngineMessageSource, PermissionMode, PermissionModeCause,
    Seq, ThreadEvent, ThreadId, ThreadInfo, ThreadLogEntry, ToolStatus, TurnId,
};
use avcode_storage::{DelegationAssignment, DelegationLedger, ThreadRecord};

use crate::delegation::channel::Origin;
use crate::delegation::policy::{capacity, child_mode, error};
use crate::driver::{DriverSession, Prompt};
use crate::thread_folder::ThreadFolder;
use crate::thread_log::recording::{ThreadLogRecorder, now_ms};
use crate::thread_mode::{SessionModes, ThreadMode, known};
use crate::thread_task::{ThreadAction, ThreadCommand};

use super::launch::{state_change, tool_finished};
use super::{EngineTask, write};

impl EngineTask {
    pub(super) async fn launch(
        &mut self,
        parent: &ThreadId,
        mut ledger: DelegationLedger,
        index: usize,
    ) -> DelegationReply {
        let receipt = &ledger.requests[index];
        let item = receipt
            .assignment
            .as_ref()
            .ok_or_else(|| error(Code::NotFound))?;
        let origin = Origin {
            thread: parent.clone(),
            turn: receipt.turn,
        };
        let (record, _) = self.delegation_origin(&origin).await?;
        let parent_mode = known(record.permission_mode);
        if parent_mode == PermissionMode::ReadOnly
            || parent_mode < item.status.effective_mode
            || (item.permission_at_request >= PermissionMode::AutoReview
                && parent_mode < PermissionMode::AutoReview)
        {
            return Err(error(Code::PermissionCeiling));
        }
        capacity(
            &ledger,
            self.delegation.roots.values(),
            item.request.cohort,
            item.status.selection.harness,
        )
        .check()?;
        let prepared = self.prepare_child(&record, &receipt.args, item).await?;
        let receipt = &mut ledger.requests[index];
        let item = receipt
            .assignment
            .as_mut()
            .ok_or_else(|| error(Code::NotFound))?;
        let child = prepared.record.info.id.clone();
        let stop = self.stops.register(&child);
        let turn = prepared.turn;
        item.child_turn = Some(turn);
        item.status.child = Some(child.clone());
        item.status.state = DelegationState::Running;
        item.status.effective_mode = prepared.effective;
        let result = Ok(DelegationAnswer::Delegated {
            delegation: item.status.clone(),
        });
        receipt.reply = Some(result.clone());
        let events = vec![
            ThreadEvent::DelegatedThreadLinked(DelegationLink {
                delegation: item.status.id.clone(),
                child: child.clone(),
                turn,
                effective_mode: prepared.effective,
            }),
            state_change(item),
            tool_finished(item, ToolStatus::Completed),
        ];
        let mut write = write(ledger);
        let choice = prepared.record.projection.model_choice.clone();
        let working_directory = prepared.record.working_directory.clone();
        write.child = Some((prepared.record, prepared.entries));
        self.journal(
            parent,
            write,
            events,
            Some((origin.turn, parent_mode)),
            None,
        )
        .await?;
        let log =
            ThreadLogRecorder::new(child, self.store.clone(), Some(turn.0), self.events.clone())
                .with_model_choice(choice)
                .with_working_directory(working_directory);
        let mode = ThreadMode::new(
            self.modes.channel(log.id.clone(), prepared.effective),
            prepared.ancestors,
            self.modes.changed.clone(),
            prepared.folder,
            None,
            prepared.supported,
        );
        self.spawn(
            log,
            prepared.session,
            mode,
            Some(ThreadCommand {
                action: ThreadAction::Assignment {
                    prompt: prepared.prompt,
                    turn,
                },
                request: None,
                stop: Some(stop),
            }),
        );
        result
    }

    async fn prepare_child(
        &mut self,
        parent: &ThreadRecord,
        args: &Delegate,
        item: &DelegationAssignment,
    ) -> Result<PreparedChild, DelegationError> {
        let selection = &item.status.selection;
        let driver = self
            .config
            .delegation_routes
            .find(&parent.info.driver, selection)
            .map(|route| route.driver.clone())
            .ok_or_else(|| error(Code::HarnessUnavailable))?;
        let id = self
            .next_thread_id()
            .await
            .map_err(|_| error(Code::StorageUnavailable))?;
        let parent_id = parent.info.id.clone();
        let time = now_ms();
        let record = ThreadRecord {
            info: ThreadInfo {
                id,
                parent: Some(parent_id.clone()),
                driver,
            },
            harness_session_id: None,
            title: item.status.title.clone(),
            model: Some(selection.model.clone()),
            working_directory: parent.working_directory.clone(),
            permission_mode: PermissionMode::Ask,
            created_at_ms: time,
            updated_at_ms: time,
            projection: Default::default(),
        };
        let mut record = record;
        record.projection.delegated_harness = Some(selection.harness);
        record.projection.model_choice = selected_model(selection);
        let folder = Self::select_folder(&record.info.driver, record.working_directory.as_deref())
            .map_err(|_| error(Code::HarnessUnavailable))?;
        let session = self
            .open_session(&record)
            .map_err(|_| error(Code::HarnessUnavailable))?;
        let supported = SessionModes::read(&*session);
        let ancestors = self
            .modes
            .ancestors(&self.store, Some(parent_id.clone()))
            .await
            .map_err(|_| error(Code::StorageUnavailable))?;
        let effective = child_mode(
            known(parent.permission_mode),
            Some(item.status.effective_mode),
            |mode| supported.resolve(mode),
        )?;
        let source = EngineMessageSource::DelegatedAssignment {
            parent: parent_id,
            delegation: item.status.id.clone(),
            selection: selection.clone(),
        };
        let prompt = Prompt {
            text: args.task.clone(),
            origin: Some(source.clone()),
        };
        let turn = TurnId(Seq::FIRST.next());
        let entries = vec![
            ThreadLogEntry {
                seq: Seq::FIRST,
                time_ms: time,
                event: ThreadEvent::PermissionModeChanged {
                    requested: item.request.requested_mode,
                    effective,
                    cause: PermissionModeCause::Parent,
                },
            },
            ThreadLogEntry {
                seq: turn.0,
                time_ms: time,
                event: ThreadEvent::EngineMessage {
                    text: args.task.clone(),
                    source,
                },
            },
        ];
        Ok(PreparedChild {
            record,
            turn,
            entries,
            session,
            supported,
            ancestors,
            prompt,
            effective,
            folder,
        })
    }
}

struct PreparedChild {
    record: ThreadRecord,
    turn: TurnId,
    entries: Vec<ThreadLogEntry>,
    session: Box<dyn DriverSession>,
    supported: SessionModes,
    ancestors: Vec<tokio::sync::watch::Receiver<PermissionMode>>,
    prompt: Prompt,
    effective: PermissionMode,
    folder: ThreadFolder,
}

/// A delegated thread runs on the model its parent selected; its reasoning
/// level stays with the harness.
fn selected_model(selection: &avcode_events::DelegationSelection) -> avcode_events::ModelChoice {
    avcode_events::ModelChoice {
        model: Some(selection.model.clone()),
        reasoning_level: None,
    }
}
