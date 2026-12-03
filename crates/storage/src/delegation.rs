//! Transactions joining delegation records to their thread log entries.

use avcode_events::{
    Delegate, DelegationOverview, DelegationReply, DelegationRequest, DelegationStatus,
    DelegationWake, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ThreadSummary, TurnId,
};
use rusqlite::types::ValueRef;
use rusqlite::{Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::thread_log::{append_entries, last_seq};
use crate::{StorageError, Store, ThreadRecord};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationLedger {
    pub requests: Vec<DelegationReceipt>,
    pub cohorts: Vec<DelegationCohort>,
    pub wakes: Vec<DelegationWake>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationReceipt {
    pub turn: TurnId,
    pub args: Delegate,
    pub reply: Option<DelegationReply>,
    pub assignment: Option<DelegationAssignment>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationAssignment {
    pub request: DelegationRequest,
    pub status: DelegationStatus,
    pub child_turn: Option<TurnId>,
    pub permission_at_request: avcode_events::PermissionMode,
    pub reported: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegationCohort {
    pub turn: TurnId,
    pub automatic_wakes: u8,
    pub manual_delivery: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_reason: Option<avcode_events::WakeDeferral>,
}

const LEDGER_VERSION: u32 = 2;

#[derive(Serialize)]
struct StoredLedger<'a> {
    schema_version: u32,
    #[serde(flatten)]
    ledger: &'a DelegationLedger,
}

#[derive(Deserialize)]
struct LedgerVersion {
    #[serde(default = "legacy_ledger_version")]
    schema_version: u32,
}

fn legacy_ledger_version() -> u32 {
    1
}

#[derive(Debug)]
pub enum SavedDelegationLedger {
    Available(DelegationLedger),
    Legacy(DelegationLedger),
    NewerVersion(u32),
    Unreadable,
}

impl SavedDelegationLedger {
    fn decode(json: &[u8]) -> Result<Self, serde_json::Error> {
        let value: serde_json::Value = serde_json::from_slice(json)?;
        let version = LedgerVersion::deserialize(&value)?.schema_version;
        if version > LEDGER_VERSION {
            return Ok(Self::NewerVersion(version));
        }
        let ledger = serde_json::from_value(value)?;
        Ok(if version < LEDGER_VERSION {
            Self::Legacy(ledger)
        } else {
            Self::Available(ledger)
        })
    }
}

#[derive(Clone, Debug)]
pub struct DelegationWrite {
    pub ledger: DelegationLedger,
    pub overview: DelegationOverview,
    pub child: Option<(ThreadRecord, Vec<ThreadLogEntry>)>,
}

impl Store {
    pub fn delegation_ledgers(
        &self,
    ) -> Result<Vec<(ThreadId, SavedDelegationLedger)>, StorageError> {
        let mut statement = self
            .connection
            .prepare("SELECT parent_id, ledger_json FROM delegation_ledgers ORDER BY parent_id")?;
        let mut rows = statement.query([])?;
        let mut ledgers = Vec::new();
        while let Some(row) = rows.next()? {
            let ledger = match row.get_ref(1)? {
                ValueRef::Text(json) => {
                    SavedDelegationLedger::decode(json).unwrap_or(SavedDelegationLedger::Unreadable)
                }
                _ => SavedDelegationLedger::Unreadable,
            };
            ledgers.push((ThreadId(row.get(0)?), ledger));
        }
        Ok(ledgers)
    }

    pub fn write_delegation(
        &mut self,
        parent: &ThreadId,
        entries: &[ThreadLogEntry],
        write: &DelegationWrite,
    ) -> Result<Option<ThreadSummary>, StorageError> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let child = commit_delegation(&tx, parent, entries, write)?;
        tx.commit()?;
        Ok(child)
    }

    /// Number and append entries for a parent with no running thread task.
    pub fn append_delegation(
        &mut self,
        parent: &ThreadId,
        events: &[ThreadEvent],
        time_ms: u64,
        write: &DelegationWrite,
    ) -> Result<(Vec<ThreadLogEntry>, Option<ThreadSummary>), StorageError> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut seq = last_seq(&tx, parent)?.map_or(Seq::FIRST, Seq::next);
        let entries = events
            .iter()
            .map(|event| {
                let entry = ThreadLogEntry {
                    seq,
                    time_ms,
                    event: event.clone(),
                };
                seq = seq.next();
                entry
            })
            .collect::<Vec<_>>();
        let child = commit_delegation(&tx, parent, &entries, write)?;
        tx.commit()?;
        Ok((entries, child))
    }
}

fn commit_delegation(
    tx: &Transaction<'_>,
    parent: &ThreadId,
    entries: &[ThreadLogEntry],
    write: &DelegationWrite,
) -> Result<Option<ThreadSummary>, StorageError> {
    let ledger = StoredLedger {
        schema_version: LEDGER_VERSION,
        ledger: &write.ledger,
    };
    tx.execute(
        "INSERT INTO delegation_ledgers (parent_id, ledger_json) VALUES (?1, ?2)
             ON CONFLICT (parent_id) DO UPDATE SET ledger_json = excluded.ledger_json",
        params![parent.as_str(), serde_json::to_string(&ledger)?],
    )?;
    tx.execute(
        "UPDATE threads SET delegations_json = ?2 WHERE id = ?1",
        params![parent.as_str(), serde_json::to_string(&write.overview)?],
    )?;
    let parent_entries: Vec<_> = entries.iter().map(|entry| (parent, entry)).collect();
    append_entries(tx, &parent_entries)?;
    write
        .child
        .as_ref()
        .map(|(record, entries)| Store::create_thread_entries(tx, record, entries))
        .transpose()
}
