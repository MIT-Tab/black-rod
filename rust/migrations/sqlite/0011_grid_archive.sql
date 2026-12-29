-- The reason belongs to the board, not its players. Keep historical scores,
-- attempts, share keys and the frozen board itself intact. Only boards which
-- pass the saved-board rules have six keys to recheck against new results.
ALTER TABLE core_immaculategridboard ADD COLUMN archive_reason TEXT;
ALTER TABLE core_immaculategridboard ADD COLUMN archive_clues TEXT;
ALTER TABLE core_immaculategridinfiniteplay ADD COLUMN archive_reason TEXT;
ALTER TABLE core_immaculategridinfiniteplay ADD COLUMN archive_clues TEXT;
ALTER TABLE core_immaculategridduelgame ADD COLUMN archive_reason TEXT;
ALTER TABLE core_immaculategridduelgame ADD COLUMN archive_clues TEXT;

CREATE INDEX grid_archived_best ON core_immaculategridinfiniteplay(score)
    WHERE finished AND archive_reason IS NOT NULL;
CREATE INDEX grid_archived_personal ON core_immaculategridinfiniteplay(user_id, score)
    WHERE finished AND archive_reason IS NOT NULL;
