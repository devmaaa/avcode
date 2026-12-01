CREATE TABLE delegation_ledgers (
    parent_id TEXT PRIMARY KEY NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    ledger_json TEXT NOT NULL
) STRICT;

ALTER TABLE threads ADD COLUMN delegations_json TEXT;
ALTER TABLE threads ADD COLUMN delegated_harness_json TEXT;
