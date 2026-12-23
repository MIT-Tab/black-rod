-- Recovered records were rebuilt from an archive of old results. Unlike synthetic
-- records they are real, so nothing hides them. They carry a label until confirmed.
ALTER TABLE core_tournament ADD COLUMN recovered BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE core_tournament ADD COLUMN source_url VARCHAR(500) NOT NULL DEFAULT '';
ALTER TABLE core_debater ADD COLUMN recovered BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE core_school ADD COLUMN recovered BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE core_team ADD COLUMN recovered BOOLEAN NOT NULL DEFAULT FALSE;
