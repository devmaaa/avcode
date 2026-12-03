//! A bounded permission read runs beside the owning thread task.

use std::{future::pending, time::Duration};

use avcode_events::{PermissionId, RequestId, Seq, ThreadId, ThreadLogEntry};
use tokio::task::JoinHandle;

use super::permission_review::Scan;
use crate::thread_log::LogError;
use crate::thread_store::ThreadStore;

const SCAN_PAGES: usize = 512;
const SCAN_TIME: Duration = Duration::from_secs(2);

pub(super) struct Read {
    pub(super) id: PermissionId,
    pub(super) seq: Seq,
    pub(super) request: RequestId,
    pub(super) revision: Seq,
    task: JoinHandle<Outcome>,
}

pub(super) enum Outcome {
    Scanned(Box<Scan>),
    Evidence(Evidence),
    Interrupted,
}

pub(super) struct Evidence {
    pub(super) entries: Vec<ThreadLogEntry>,
    pub(super) version: Option<Seq>,
    pub(super) other_waiting: usize,
}

impl Read {
    #[cfg(test)]
    pub(super) fn held_for_test() -> Self {
        Self {
            id: PermissionId::new("held"),
            seq: Seq::FIRST,
            request: RequestId(97),
            revision: Seq::FIRST,
            task: tokio::spawn(pending()),
        }
    }

    pub(super) fn new(
        (id, seq, request, revision): (PermissionId, Seq, RequestId, Seq),
        store: ThreadStore,
        thread: ThreadId,
        plan: Plan,
    ) -> Self {
        let task = tokio::spawn(async move {
            match plan {
                Plan::Scan { scan, through } => scan_sources(&store, thread, *scan, through)
                    .await
                    .map_or(Outcome::Interrupted, |scan| {
                        Outcome::Scanned(Box::new(scan))
                    }),
                Plan::Exact {
                    addresses,
                    version,
                    other_waiting,
                } => match read_evidence(&store, thread, addresses, version, other_waiting).await {
                    Ok(evidence) => Outcome::Evidence(evidence),
                    Err(error) => {
                        log::debug!("could not read permission evidence: {error}");
                        Outcome::Interrupted
                    }
                },
            }
        });
        Self {
            id,
            seq,
            request,
            revision,
            task,
        }
    }

    pub(super) async fn wait(read: Option<&mut Self>) -> Outcome {
        match read {
            Some(read) => (&mut read.task).await.unwrap_or(Outcome::Interrupted),
            None => pending().await,
        }
    }
}

impl Drop for Read {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(super) enum Plan {
    Scan {
        scan: Box<Scan>,
        through: Seq,
    },
    Exact {
        addresses: Vec<Seq>,
        version: Option<Seq>,
        other_waiting: usize,
    },
}

async fn scan_sources(
    store: &ThreadStore,
    thread: ThreadId,
    mut scan: Scan,
    through: Seq,
) -> Option<Scan> {
    let mut after = Seq(scan.since.0.saturating_sub(1));
    let started = tokio::time::Instant::now();
    for _ in 0..SCAN_PAGES {
        let remaining = SCAN_TIME.checked_sub(started.elapsed())?;
        let page = tokio::time::timeout(
            remaining,
            store.read_permission_scan(thread.clone(), after, through),
        )
        .await
        .ok()?
        .ok()?;
        for entry in &page.entries {
            scan.observe(entry);
        }
        for gap in &page.gaps {
            scan.gap(gap.last);
        }
        after = page
            .entries
            .last()
            .map(|entry| entry.seq)
            .max(page.gaps.last().map(|gap| gap.last))?;
        if after >= through {
            return Some(scan);
        }
        tokio::task::yield_now().await;
    }
    None
}

async fn read_evidence(
    store: &ThreadStore,
    thread: ThreadId,
    addresses: Vec<Seq>,
    version: Option<Seq>,
    other_waiting: usize,
) -> Result<Evidence, LogError> {
    let entries = store.read_permission_entries(thread, addresses).await?;
    Ok(Evidence {
        entries,
        version,
        other_waiting,
    })
}
