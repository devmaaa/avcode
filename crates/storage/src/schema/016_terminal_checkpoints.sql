CREATE TABLE terminal_checkpoints (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    scope TEXT NOT NULL,
    tool_id TEXT NOT NULL,
    before_seq INTEGER NOT NULL,
    content TEXT NOT NULL,
    PRIMARY KEY (thread_id, scope, tool_id)
) WITHOUT ROWID;
