-- Keep the log position known at deletion. Older deletions have no saved position.
ALTER TABLE used_thread_ids ADD COLUMN deleted_through_seq INTEGER
    CHECK (deleted_through_seq >= 0);

INSERT OR IGNORE INTO used_thread_ids (id) SELECT id FROM threads;
