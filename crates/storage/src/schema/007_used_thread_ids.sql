CREATE TABLE used_thread_ids (
    id TEXT PRIMARY KEY
) STRICT, WITHOUT ROWID;

INSERT INTO used_thread_ids (id) SELECT id FROM threads;
