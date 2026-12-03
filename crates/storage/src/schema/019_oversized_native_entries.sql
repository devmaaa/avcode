-- Restart gets tool states from native_restart_work. Leave these legacy
-- bodies available to history readers without loading them during repair.
CREATE TABLE oversized_native_entries (
    thread_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    PRIMARY KEY (thread_id, seq),
    FOREIGN KEY (thread_id, seq) REFERENCES thread_log(thread_id, seq) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
