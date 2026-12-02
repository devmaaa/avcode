-- How the last turn ended: its stop reason and origin. Rows written
-- before this read as unknown until a rebuild from the log fills them.
ALTER TABLE threads ADD COLUMN last_turn_end_json TEXT;
