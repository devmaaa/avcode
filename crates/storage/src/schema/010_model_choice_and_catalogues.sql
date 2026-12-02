ALTER TABLE threads ADD COLUMN reasoning_level TEXT;
ALTER TABLE threads ADD COLUMN model_choice_json TEXT;
CREATE TABLE harness_catalogues (
    key_json TEXT PRIMARY KEY NOT NULL,
    catalogue_json TEXT NOT NULL
) STRICT;
