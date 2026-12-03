DROP TABLE assignment_results;
DROP TABLE delegation_refusals;
DROP TABLE open_tools;
DROP TABLE native_owners;
DROP TABLE pending_thread_grants;
DROP TABLE thread_grants;
ALTER TABLE threads DROP COLUMN control_json;
ALTER TABLE threads DROP COLUMN control_last_seq;
ALTER TABLE threads DROP COLUMN control_version;
