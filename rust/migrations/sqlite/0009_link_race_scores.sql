-- Pick once, even if results change later in the day.
CREATE TABLE core_linkracedaily (
    day VARCHAR(10) NOT NULL PRIMARY KEY,
    start_id BIGINT NOT NULL,
    goal_id BIGINT NOT NULL,
    CHECK (start_id <> goal_id)
);
ALTER TABLE core_linkrace ADD COLUMN daily_day VARCHAR(10) REFERENCES core_linkracedaily(day);
CREATE UNIQUE INDEX link_race_daily_player ON core_linkrace(host_id, daily_day);

-- One qualifying finish per round. Only duels need a snapshot, since the
-- next round overwrites their room. Existing unranked rooms stay private.
CREATE TABLE core_linkraceresult (
    code VARCHAR(32) NOT NULL REFERENCES core_linkrace(code) ON DELETE CASCADE,
    round_number BIGINT NOT NULL,
    player_id BIGINT NOT NULL REFERENCES core_user(id) ON DELETE CASCADE,
    category VARCHAR(10) NOT NULL CHECK (category IN ('daily', 'infinite', '1v1')),
    mode VARCHAR(5) NOT NULL CHECK (mode IN ('time', 'links', 'both')),
    day VARCHAR(10) NOT NULL,
    elapsed_ms BIGINT NOT NULL CHECK (elapsed_ms >= 0),
    links BIGINT NOT NULL CHECK (links > 0),
    duel TEXT,
    PRIMARY KEY (code, round_number)
);
CREATE INDEX link_race_scores ON core_linkraceresult(category, mode, day);
CREATE INDEX link_race_personal ON core_linkraceresult(player_id, category, day);
