-- Daily standings are shared across all players. Keep the nullable columns
-- for compatibility with the previous app while the release switches over.
UPDATE core_immaculategridboard SET archive_reason = NULL, archive_clues = NULL
WHERE archive_reason IS NOT NULL OR archive_clues IS NOT NULL;
