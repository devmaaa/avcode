-- Derived from the native timeline. Kind distinguishes a subagent from one
-- of its tools, including a tool whose harness uses an empty ID.
CREATE TABLE native_restart_work (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    scope TEXT NOT NULL,
    kind INTEGER NOT NULL CHECK (kind IN (0, 1)),
    tool_id TEXT NOT NULL,
    first_seq INTEGER NOT NULL,
    PRIMARY KEY (thread_id, scope, kind, tool_id)
) STRICT, WITHOUT ROWID;
