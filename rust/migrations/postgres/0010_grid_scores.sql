-- Keep each game's score beside its guesses, so leaderboards read only the best games.
-- A trigger sets it, so every way of saving a game agrees with scoring::breakdown.
ALTER TABLE core_immaculategridinfiniteplay
    ADD COLUMN score BIGINT, ADD COLUMN finished BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE core_immaculategridplay
    ADD COLUMN score BIGINT, ADD COLUMN finished BOOLEAN NOT NULL DEFAULT FALSE;
CREATE INDEX grid_infinite_best ON core_immaculategridinfiniteplay(score) WHERE finished;
CREATE INDEX grid_infinite_personal ON core_immaculategridinfiniteplay(user_id, score) WHERE finished;
CREATE INDEX grid_daily_best ON core_immaculategridplay(score) WHERE finished;

-- A miss costs 5, a revealed square scores 0, and the last answer in a square counts.
CREATE FUNCTION grid_play_score() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    SELECT SUM(CASE WHEN g.score IS NULL THEN -5 WHEN g.newest = 1 AND g.score > 0 THEN g.score ELSE 0 END),
           COUNT(CASE WHEN g.score IS NOT NULL AND g.newest = 1 THEN 1 END) = 9
    INTO NEW.score, NEW.finished
    FROM (
        SELECT CAST(value->>'score' AS BIGINT) AS score,
               ROW_NUMBER() OVER (PARTITION BY value->'cell', value->>'score' IS NULL ORDER BY n DESC) AS newest
        FROM jsonb_array_elements(NEW.guesses) WITH ORDINALITY AS guess(value, n)
    ) g;
    RETURN NEW;
END
$$;
CREATE TRIGGER grid_infinite_score BEFORE INSERT OR UPDATE OF guesses ON core_immaculategridinfiniteplay
    FOR EACH ROW EXECUTE FUNCTION grid_play_score();
CREATE TRIGGER grid_daily_score BEFORE INSERT OR UPDATE OF guesses ON core_immaculategridplay
    FOR EACH ROW EXECUTE FUNCTION grid_play_score();

-- Score the games saved so far.
UPDATE core_immaculategridinfiniteplay SET guesses = guesses;
UPDATE core_immaculategridplay SET guesses = guesses;
