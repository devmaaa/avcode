CREATE TABLE threads (
    id TEXT PRIMARY KEY,
    parent_id TEXT REFERENCES threads(id) CHECK (parent_id <> id),
    driver_json TEXT NOT NULL CHECK (json_valid(driver_json)),
    harness_session_id TEXT,
    title TEXT NOT NULL,
    model TEXT,
    working_directory TEXT,
    created_at_ms INTEGER NOT NULL CHECK (created_at_ms >= 0),
    updated_at_ms INTEGER NOT NULL CHECK (updated_at_ms >= created_at_ms)
) STRICT, WITHOUT ROWID;

CREATE TABLE thread_log (
    thread_id TEXT NOT NULL REFERENCES threads(id),
    seq INTEGER NOT NULL CHECK (seq > 0),
    time_ms INTEGER NOT NULL CHECK (time_ms >= 0),
    event_json TEXT NOT NULL CHECK (json_valid(event_json)),
    PRIMARY KEY (thread_id, seq)
) STRICT, WITHOUT ROWID;
