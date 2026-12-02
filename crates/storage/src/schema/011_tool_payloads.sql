CREATE TABLE tool_payloads (
    thread_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    event_json TEXT NOT NULL CHECK (json_valid(event_json)),
    PRIMARY KEY (thread_id, seq),
    FOREIGN KEY (thread_id, seq) REFERENCES thread_log(thread_id, seq) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
