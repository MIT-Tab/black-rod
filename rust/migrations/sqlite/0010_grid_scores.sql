-- Keep each game's score beside its guesses, so leaderboards read only the best games.
-- A trigger sets it, so every way of saving a game agrees with scoring::breakdown.
ALTER TABLE core_immaculategridinfiniteplay ADD COLUMN score BIGINT;
ALTER TABLE core_immaculategridinfiniteplay ADD COLUMN finished BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE core_immaculategridplay ADD COLUMN score BIGINT;
ALTER TABLE core_immaculategridplay ADD COLUMN finished BOOLEAN NOT NULL DEFAULT FALSE;
CREATE INDEX grid_infinite_best ON core_immaculategridinfiniteplay(score) WHERE finished;
CREATE INDEX grid_infinite_personal ON core_immaculategridinfiniteplay(user_id, score) WHERE finished;
CREATE INDEX grid_daily_best ON core_immaculategridplay(score) WHERE finished;

-- A miss costs 5, a revealed square scores 0, and the last answer in a square counts.
CREATE TRIGGER grid_infinite_score_new AFTER INSERT ON core_immaculategridinfiniteplay BEGIN
    UPDATE core_immaculategridinfiniteplay SET (score, finished) = (
        SELECT SUM(CASE WHEN g.score IS NULL THEN -5 WHEN g.newest = 1 AND g.score > 0 THEN g.score ELSE 0 END),
               COUNT(CASE WHEN g.score IS NOT NULL AND g.newest = 1 THEN 1 END) = 9
        FROM (
            SELECT json_extract(value, '$.score') AS score,
                   ROW_NUMBER() OVER (PARTITION BY json_extract(value, '$.cell'),
                       json_extract(value, '$.score') IS NULL ORDER BY key DESC) AS newest
            FROM json_each(NEW.guesses)
        ) g
    ) WHERE id = NEW.id;
END;
CREATE TRIGGER grid_infinite_score_changed AFTER UPDATE OF guesses ON core_immaculategridinfiniteplay BEGIN
    UPDATE core_immaculategridinfiniteplay SET (score, finished) = (
        SELECT SUM(CASE WHEN g.score IS NULL THEN -5 WHEN g.newest = 1 AND g.score > 0 THEN g.score ELSE 0 END),
               COUNT(CASE WHEN g.score IS NOT NULL AND g.newest = 1 THEN 1 END) = 9
        FROM (
            SELECT json_extract(value, '$.score') AS score,
                   ROW_NUMBER() OVER (PARTITION BY json_extract(value, '$.cell'),
                       json_extract(value, '$.score') IS NULL ORDER BY key DESC) AS newest
            FROM json_each(NEW.guesses)
        ) g
    ) WHERE id = NEW.id;
END;
CREATE TRIGGER grid_daily_score_new AFTER INSERT ON core_immaculategridplay BEGIN
    UPDATE core_immaculategridplay SET (score, finished) = (
        SELECT SUM(CASE WHEN g.score IS NULL THEN -5 WHEN g.newest = 1 AND g.score > 0 THEN g.score ELSE 0 END),
               COUNT(CASE WHEN g.score IS NOT NULL AND g.newest = 1 THEN 1 END) = 9
        FROM (
            SELECT json_extract(value, '$.score') AS score,
                   ROW_NUMBER() OVER (PARTITION BY json_extract(value, '$.cell'),
                       json_extract(value, '$.score') IS NULL ORDER BY key DESC) AS newest
            FROM json_each(NEW.guesses)
        ) g
    ) WHERE id = NEW.id;
END;
CREATE TRIGGER grid_daily_score_changed AFTER UPDATE OF guesses ON core_immaculategridplay BEGIN
    UPDATE core_immaculategridplay SET (score, finished) = (
        SELECT SUM(CASE WHEN g.score IS NULL THEN -5 WHEN g.newest = 1 AND g.score > 0 THEN g.score ELSE 0 END),
               COUNT(CASE WHEN g.score IS NOT NULL AND g.newest = 1 THEN 1 END) = 9
        FROM (
            SELECT json_extract(value, '$.score') AS score,
                   ROW_NUMBER() OVER (PARTITION BY json_extract(value, '$.cell'),
                       json_extract(value, '$.score') IS NULL ORDER BY key DESC) AS newest
            FROM json_each(NEW.guesses)
        ) g
    ) WHERE id = NEW.id;
END;

-- Score the games saved so far.
UPDATE core_immaculategridinfiniteplay SET guesses = guesses;
UPDATE core_immaculategridplay SET guesses = guesses;
