-- How the last turn ended, for threads saved before avcode kept it (rows
-- that migration 012 left empty), from each thread's log: its last turn end,
-- unless a turn began after it. A row whose log has no such end stays
-- unknown. The conditions match the turn indexes of migration 006.
UPDATE threads SET last_turn_end_json = (
    SELECT json_object(
        'reason', CASE
            -- Older logs wrote the engine's repair as a cancellation.
            WHEN json_extract(log.event_json, '$.reason') = 'cancelled'
                 AND json_extract(log.event_json, '$.detail')
                     = 'The previous turn was interrupted before it could finish.'
            THEN 'interrupted'
            ELSE json_extract(log.event_json, '$.reason')
        END,
        'origin', json_extract(log.event_json, '$.stop_origin')
    )
    FROM thread_log AS log
    WHERE log.thread_id = threads.id
      AND CASE WHEN json_valid(log.event_json)
          THEN json_extract(log.event_json, '$.type') = 'turn_end'
               AND json_type(log.event_json, '$.reason') = 'text'
          ELSE 0 END
    ORDER BY log.seq DESC
    LIMIT 1
)
WHERE last_turn_end_json IS NULL
  AND coalesce((
      SELECT max(seq) FROM thread_log
      WHERE thread_id = threads.id
        AND CASE WHEN json_valid(event_json)
            THEN json_extract(event_json, '$.type') = 'turn_end'
                 AND json_type(event_json, '$.reason') = 'text'
            ELSE 0 END
  ), -1) > coalesce((
      SELECT max(seq) FROM thread_log
      WHERE thread_id = threads.id
        AND CASE WHEN json_valid(event_json)
            THEN json_extract(event_json, '$.type') IN ('user_message', 'engine_message')
                 AND json_type(event_json, '$.text') = 'text'
            ELSE 0 END
  ), -1);
