//! Repairs open decisions, tools and native timelines before discovery starts.

use avcode_events::{Seq, ThreadActivity, ThreadEvent, ThreadId, ThreadLogEntry};
use avcode_storage::{StorageError, Store, ThreadProjection};

use crate::harness_process::ProcessJournal;
use crate::thread_log::recording::now_ms;
use crate::thread_recovery::{RestartWork, interrupted_entries};
use crate::tool_settlement::OpenTools;

use super::retry_locked;

pub(super) fn recover_thread(
    store: &Store,
    id: &ThreadId,
    projection: ThreadProjection,
    journal: &ProcessJournal,
    notice: Option<&str>,
) -> Result<Vec<ThreadLogEntry>, StorageError> {
    let mut work = RestartWork {
        thread: id,
        native: retry_locked(|| store.native_restart_work(id))?,
        checkpoints: retry_locked(|| store.terminal_checkpoints(id))?,
    };
    if projection.has_live_turn() {
        return recover_open(store, id, projection, work, notice);
    }
    if projection.activity == ThreadActivity::Unknown {
        // A newer activity value does not establish that the thread was idle.
        // Leave its saved projection and decisions intact.
        work.checkpoints.retain(|checkpoint| {
            if checkpoint.native.is_some() {
                return true;
            }
            log::warn!(
                "thread {id}: skipped terminal checkpoint for tool {} because thread activity is unknown",
                checkpoint.tool.0,
            );
            false
        });
        let mut entries = recover_unknown(store, id, journal, notice)?;
        if !work.is_empty() {
            let last = match entries.last() {
                Some(entry) => Some(entry.seq),
                None => retry_locked(|| store.last_seq(id))?,
            };
            entries.extend(recover_idle(
                ThreadProjection::default(),
                work,
                None,
                last,
                now_ms(),
            ));
        }
        return Ok(entries);
    }
    if notice.is_none()
        && projection.pending_questions.is_empty()
        && projection.pending_permissions.is_empty()
        && projection.background_tools().next().is_none()
        && work.is_empty()
    {
        return Ok(Vec::new());
    }
    let last = retry_locked(|| store.last_seq(id))?;
    Ok(recover_idle(projection, work, notice, last, now_ms()))
}

fn recover_open(
    store: &Store,
    id: &ThreadId,
    projection: ThreadProjection,
    work: RestartWork<'_>,
    notice: Option<&str>,
) -> Result<Vec<ThreadLogEntry>, StorageError> {
    let background = projection.background_tools().cloned().collect();
    let last = retry_locked(|| store.last_seq(id))?;
    let open = retry_locked(|| store.read_for_restart(id, projection.turn_started_seq))?;
    let mut interrupted = interrupted_entries(
        projection.pending_permissions,
        projection.pending_questions,
        &open,
        (background, work),
        last,
        now_ms(),
    );
    if let Some(notice) = notice
        && let Some(ThreadLogEntry {
            event: ThreadEvent::TurnEnd { detail, .. },
            ..
        }) = interrupted.last_mut()
    {
        *detail = Some(format!("The turn was interrupted by a restart. {notice}"));
    }
    Ok(interrupted)
}

fn recover_unknown(
    store: &Store,
    id: &ThreadId,
    journal: &ProcessJournal,
    notice: Option<&str>,
) -> Result<Vec<ThreadLogEntry>, StorageError> {
    let Some(notice) = notice else {
        return Ok(Vec::new());
    };
    if !journal.unreadable() {
        log::info!("thread {id}: {notice}");
        return Ok(Vec::new());
    }
    let last = retry_locked(|| store.last_seq(id))?;
    Ok(vec![ThreadLogEntry {
        seq: last.map_or(Seq::FIRST, Seq::next),
        time_ms: now_ms(),
        event: ThreadEvent::EngineNotice {
            text: notice.into(),
        },
    }])
}

fn recover_idle(
    projection: ThreadProjection,
    work: RestartWork<'_>,
    notice: Option<&str>,
    last: Option<Seq>,
    time_ms: u64,
) -> Vec<ThreadLogEntry> {
    let mut tools = OpenTools::default();
    for id in projection.background_tools() {
        tools.mark_projected_root(id);
    }
    for checkpoint in &work.checkpoints {
        if checkpoint.native.is_none() && projection.tool_is_active(&checkpoint.tool) {
            tools.mark_projected_root(&checkpoint.tool);
        }
    }
    let mut seq = last.map_or(Seq::FIRST, Seq::next);
    let questions = projection
        .pending_questions
        .into_iter()
        .filter(|question| question.id.is_asynchronous())
        .map(|question| ThreadEvent::QuestionResolved {
            id: question.id,
            outcome: avcode_events::QuestionOutcome::Interrupted,
        });
    let permissions =
        projection
            .pending_permissions
            .into_iter()
            .map(|pending| ThreadEvent::PermissionResolved {
                id: pending.id,
                outcome: avcode_events::PermissionOutcome::Cancelled,
                by: avcode_events::PermissionResolver::Person,
            });
    let settled = work.settle(tools);
    let notice = notice.map(|text| ThreadEvent::EngineNotice { text: text.into() });
    questions
        .chain(permissions)
        .chain(settled)
        .chain(notice)
        .map(|event| {
            let entry = ThreadLogEntry {
                seq,
                time_ms,
                event,
            };
            seq = seq.next();
            entry
        })
        .collect()
}
