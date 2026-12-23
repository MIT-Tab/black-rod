-- Schools that hosted a tournament together with its main host, which stays in host_id.
CREATE TABLE core_tournament_co_hosts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tournament_id BIGINT NOT NULL REFERENCES core_tournament(id) DEFERRABLE INITIALLY DEFERRED,
    school_id BIGINT NOT NULL REFERENCES core_school(id) DEFERRABLE INITIALLY DEFERRED,
    UNIQUE (tournament_id, school_id)
);
CREATE INDEX core_tournament_co_hosts_school ON core_tournament_co_hosts(school_id);
