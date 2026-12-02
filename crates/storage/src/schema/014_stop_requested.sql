-- Whether a stop was requested for the running turn: 1 while the engine
-- has signalled a stop and the turn has not ended. Rows written before this
-- read as not requested.
ALTER TABLE threads ADD COLUMN stop_requested INTEGER NOT NULL DEFAULT 0;
