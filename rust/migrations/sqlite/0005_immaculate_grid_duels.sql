CREATE TABLE core_immaculategridduelseries (
    invite_code VARCHAR(32) PRIMARY KEY NOT NULL,
    host_id BIGINT NOT NULL REFERENCES core_user(id) ON DELETE CASCADE,
    guest_id BIGINT REFERENCES core_user(id) ON DELETE CASCADE,
    mode VARCHAR(16) NOT NULL CHECK (mode IN ('race', 'points', 'penalty')),
    time_limit_seconds BIGINT,
    penalty_points BIGINT,
    penalty_interval_seconds BIGINT,
    round_number BIGINT NOT NULL DEFAULT 0,
    ready_id BIGINT,
    created_ms BIGINT NOT NULL,
    CHECK (host_id <> guest_id),
    CHECK (ready_id IS NULL OR (guest_id IS NOT NULL AND ready_id IN (host_id, guest_id))),
    CHECK (time_limit_seconds IS NULL OR (mode = 'points' AND time_limit_seconds BETWEEN 30 AND 3600)),
    CHECK ((mode = 'penalty' AND penalty_points IS NOT NULL AND penalty_points BETWEEN 1 AND 100
            AND penalty_interval_seconds IS NOT NULL AND penalty_interval_seconds BETWEEN 1 AND 600)
        OR (mode <> 'penalty' AND penalty_points IS NULL AND penalty_interval_seconds IS NULL))
);
CREATE INDEX grid_duel_host ON core_immaculategridduelseries(host_id, created_ms);
CREATE INDEX grid_duel_guest ON core_immaculategridduelseries(guest_id, created_ms);

CREATE TABLE core_immaculategridduelgame (
    invite_code VARCHAR(32) NOT NULL REFERENCES core_immaculategridduelseries(invite_code) ON DELETE CASCADE,
    round_number BIGINT NOT NULL,
    board TEXT NOT NULL CHECK (json_valid(board)),
    starts_ms BIGINT NOT NULL,
    ends_ms BIGINT CHECK (ends_ms >= starts_ms),
    PRIMARY KEY (invite_code, round_number)
);

CREATE TABLE core_immaculategridduelplay (
    invite_code VARCHAR(32) NOT NULL,
    round_number BIGINT NOT NULL,
    user_id BIGINT NOT NULL REFERENCES core_user(id) ON DELETE CASCADE,
    guesses TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(guesses)),
    moves BIGINT NOT NULL DEFAULT 0,
    solved BIGINT NOT NULL DEFAULT 0,
    score BIGINT NOT NULL DEFAULT 0,
    locked_ms BIGINT,
    PRIMARY KEY (invite_code, round_number, user_id),
    FOREIGN KEY (invite_code, round_number)
        REFERENCES core_immaculategridduelgame(invite_code, round_number) ON DELETE CASCADE
);
CREATE INDEX grid_duel_player ON core_immaculategridduelplay(user_id);
