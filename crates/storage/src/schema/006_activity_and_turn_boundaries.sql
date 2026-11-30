ALTER TABLE threads ADD COLUMN activity_order INTEGER NOT NULL DEFAULT 0;
WITH ordered AS MATERIALIZED (
    SELECT id, row_number() OVER (
        ORDER BY coalesce(summary_updated_at_ms, created_at_ms), id DESC
    ) AS position FROM threads
)
UPDATE threads SET activity_order = (SELECT position FROM ordered WHERE ordered.id = threads.id);
CREATE INDEX thread_activity_order ON threads (activity_order DESC, id);

CREATE INDEX thread_turn_starts ON thread_log (thread_id, seq)
WHERE CASE WHEN json_valid(event_json)
    THEN json_extract(event_json, '$.type') IN ('user_message', 'engine_message')
         AND json_type(event_json, '$.text') = 'text'
    ELSE 0 END;
CREATE INDEX thread_turn_ends ON thread_log (thread_id, seq)
WHERE CASE WHEN json_valid(event_json)
    THEN json_extract(event_json, '$.type') = 'turn_end'
         AND json_type(event_json, '$.reason') = 'text'
    ELSE 0 END;
