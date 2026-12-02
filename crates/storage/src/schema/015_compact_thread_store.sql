CREATE TABLE thread_log_new (
    thread_id TEXT NOT NULL REFERENCES threads(id),
    seq INTEGER NOT NULL CHECK (seq > 0),
    time_ms INTEGER NOT NULL CHECK (time_ms >= 0),
    event_json ANY NOT NULL,
    codec INTEGER NOT NULL DEFAULT 0,
    decoded_bytes INTEGER,
    read_class INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (thread_id, seq)
) STRICT;

CREATE TABLE tool_payloads_new (
    thread_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    event_json ANY NOT NULL,
    codec INTEGER NOT NULL DEFAULT 0,
    decoded_bytes INTEGER,
    PRIMARY KEY (thread_id, seq),
    FOREIGN KEY (thread_id, seq) REFERENCES thread_log_new(thread_id, seq) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TABLE thread_tool_titles (
    thread_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    scope TEXT,
    tool_id TEXT NOT NULL,
    title TEXT NOT NULL,
    terminal INTEGER NOT NULL,
    PRIMARY KEY (thread_id, seq),
    FOREIGN KEY (thread_id, seq) REFERENCES thread_log_new(thread_id, seq) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- One pending compaction can survive an upgrade with too little free disk.
CREATE TABLE thread_store_maintenance (
    pending_compaction INTEGER PRIMARY KEY CHECK (pending_compaction = 1)
) STRICT;
