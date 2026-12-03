ALTER TABLE threads ADD COLUMN control_version INTEGER NOT NULL DEFAULT 0;
ALTER TABLE threads ADD COLUMN control_last_seq INTEGER;
ALTER TABLE threads ADD COLUMN control_json TEXT NOT NULL DEFAULT '{}';

CREATE TABLE thread_grants (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    grant TEXT NOT NULL,
    first_seq INTEGER NOT NULL,
    first_live_seq INTEGER,
    PRIMARY KEY (thread_id, grant)
) STRICT, WITHOUT ROWID;

-- Requests wait here only until their answer or a turn boundary. Save the
-- offered Allow in thread option IDs even when the listing omits a request.
CREATE TABLE pending_thread_grants (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    request TEXT NOT NULL,
    grant TEXT NOT NULL,
    options TEXT NOT NULL,
    PRIMARY KEY (thread_id, request)
) STRICT, WITHOUT ROWID;

CREATE TABLE native_owners (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    session_scope INTEGER NOT NULL,
    native_id TEXT NOT NULL,
    first_turn INTEGER,
    has_gap INTEGER NOT NULL DEFAULT 0,
    active_since INTEGER,
    PRIMARY KEY (thread_id, session_scope, native_id)
) STRICT, WITHOUT ROWID;

CREATE INDEX active_native_owners ON native_owners(thread_id, active_since, native_id)
    WHERE active_since IS NOT NULL;

CREATE TABLE open_tools (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    native INTEGER NOT NULL,
    scope TEXT NOT NULL,
    tool_id TEXT NOT NULL,
    first_seq INTEGER NOT NULL,
    turn_order INTEGER,
    background_order INTEGER,
    restarted_in_turn INTEGER NOT NULL,
    is_open INTEGER NOT NULL,
    status TEXT NOT NULL,
    PRIMARY KEY (thread_id, native, scope, tool_id)
) STRICT, WITHOUT ROWID;

CREATE INDEX unfinished_tools ON open_tools(thread_id) WHERE is_open;

CREATE TABLE assignment_results (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    opening INTEGER NOT NULL,
    result_json TEXT NOT NULL,
    PRIMARY KEY (thread_id, opening)
) STRICT, WITHOUT ROWID;

CREATE TABLE delegation_refusals (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    delegation_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    error_json TEXT NOT NULL,
    PRIMARY KEY (thread_id, delegation_id)
) STRICT, WITHOUT ROWID;
