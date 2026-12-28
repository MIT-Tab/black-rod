-- One private solo run or 1v1 invitation. Rematches reuse the invitation.
CREATE TABLE core_linkrace (
    code VARCHAR(32) NOT NULL PRIMARY KEY,
    host_id BIGINT NOT NULL REFERENCES core_user(id) ON DELETE CASCADE,
    guest_id BIGINT REFERENCES core_user(id) ON DELETE CASCADE,
    updated_ms BIGINT NOT NULL,
    game TEXT NOT NULL CHECK (json_valid(game)),
    CHECK (host_id <> guest_id)
);
CREATE INDEX link_race_host ON core_linkrace(host_id, updated_ms);
CREATE INDEX link_race_guest ON core_linkrace(guest_id, updated_ms);
