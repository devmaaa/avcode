//! Repairs open decisions, tools and native timelines before discovery starts.

use avcode_events::{
    Seq, ThreadActivity, ThreadEvent, ThreadId, ThreadLogEntry, ToolCallUpdate, ToolStatus,
};
use avcode_storage::{NativeRestartWork, StorageError, Store, ThreadProjection, open_tool_order};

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
    let control = retry_locked(|| store.control_summary(id))?;
    let has_turn = projection.has_live_turn();
    let (mut work, tools) = if control.is_some() {
        let mut tools = retry_locked(|| store.open_tools(id))?;
        tools.retain(|tool| {
            tool.native.is_some()
                || has_turn
                || (projection.activity != ThreadActivity::Unknown
                    && tool.background_order.is_some())
        });
        // Preserve the saved listing's order for the background commands it
        // tracked. Membership and every omitted command come from open_tools.
        let background: std::collections::HashMap<_, _> = projection
            .background_tools()
            .enumerate()
            .map(|(index, id)| (&id.0, index))
            .collect();
        tools.sort_unstable_by(|left, right| {
            let order = |tool: &avcode_storage::OpenTool| {
                let (group, seq, _, _) = open_tool_order(tool, has_turn);
                let known = (group == 0)
                    .then(|| background.get(&tool.id.0).copied())
                    .flatten();
                (group, known.unwrap_or(usize::MAX), seq)
            };
            order(left)
                .cmp(&order(right))
                .then_with(|| left.native.cmp(&right.native))
                .then_with(|| left.id.0.cmp(&right.id.0))
        });
        let mut ready = OpenTools::default();
        for tool in tools {
            ready.mark_projected(tool.native.as_deref(), &tool.id);
        }
        let native = NativeRestartWork {
            scopes: retry_locked(|| store.active_native_scopes(id))?,
            tools: ready.native_keys(),
        };
        (restart_work(store, id, native)?, Some(ready))
    } else {
        (
            restart_work(store, id, retry_locked(|| store.native_restart_work(id))?)?,
            None,
        )
    };
    let last = match &control {
        Some(control) => control.last,
        None => retry_locked(|| store.last_seq(id))?,
    };
    if projection.has_live_turn() {
        return recover_open(store, projection, work, (tools, last), notice);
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
        let mut entries = recover_unknown(id, journal, notice, last);
        if !work.is_empty() {
            let last = match entries.last() {
                Some(entry) => Some(entry.seq),
                None => last,
            };
            entries.extend(recover_idle(
                ThreadProjection::default(),
                work,
                tools,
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
        && tools.as_ref().is_none_or(OpenTools::is_empty)
    {
        return Ok(Vec::new());
    }
    Ok(recover_idle(
        projection,
        work,
        tools,
        notice,
        last,
        now_ms(),
    ))
}

fn restart_work<'a>(
    store: &Store,
    id: &'a ThreadId,
    native: NativeRestartWork,
) -> Result<RestartWork<'a>, StorageError> {
    Ok(RestartWork {
        thread: id,
        native,
        checkpoints: retry_locked(|| store.terminal_checkpoints(id))?,
    })
}

fn recover_open(
    store: &Store,
    projection: ThreadProjection,
    work: RestartWork<'_>,
    (tools, last): (Option<OpenTools>, Option<Seq>),
    notice: Option<&str>,
) -> Result<Vec<ThreadLogEntry>, StorageError> {
    let tools = match tools {
        Some(tools) => tools,
        None => retry_locked(|| legacy_open_tools(store, work.thread, &projection))?,
    };
    let mut interrupted = interrupted_entries(
        projection.pending_permissions,
        projection.pending_questions,
        tools,
        work,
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

fn legacy_open_tools(
    store: &Store,
    id: &ThreadId,
    projection: &ThreadProjection,
) -> Result<OpenTools, StorageError> {
    let mut tools = OpenTools::default();
    for id in projection.background_tools() {
        tools.observe(&ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id.clone()).status(ToolStatus::Background),
        ));
    }
    store.fold_legacy_restart(id, projection.turn_started_seq, |entry| {
        tools.observe(&entry.event);
    })?;
    Ok(tools)
}

fn recover_unknown(
    id: &ThreadId,
    journal: &ProcessJournal,
    notice: Option<&str>,
    last: Option<Seq>,
) -> Vec<ThreadLogEntry> {
    let Some(notice) = notice else {
        return Vec::new();
    };
    if !journal.unreadable() {
        log::info!("thread {id}: {notice}");
        return Vec::new();
    }
    vec![ThreadLogEntry {
        seq: last.map_or(Seq::FIRST, Seq::next),
        time_ms: now_ms(),
        event: ThreadEvent::EngineNotice {
            text: notice.into(),
        },
    }]
}

fn recover_idle(
    projection: ThreadProjection,
    work: RestartWork<'_>,
    tools: Option<OpenTools>,
    notice: Option<&str>,
    last: Option<Seq>,
    time_ms: u64,
) -> Vec<ThreadLogEntry> {
    let tools = tools.unwrap_or_else(|| legacy_idle_tools(&projection, &work));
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

fn legacy_idle_tools(projection: &ThreadProjection, work: &RestartWork<'_>) -> OpenTools {
    let mut tools = OpenTools::default();
    for id in projection.background_tools() {
        tools.mark_projected(None, id);
    }
    for checkpoint in &work.checkpoints {
        if checkpoint.native.is_none() && projection.tool_is_active(&checkpoint.tool) {
            tools.mark_projected(None, &checkpoint.tool);
        }
    }
    tools
}
