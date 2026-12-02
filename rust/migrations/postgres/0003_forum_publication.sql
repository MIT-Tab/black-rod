ALTER TABLE core_tournament ADD COLUMN forum_publication_id VARCHAR(32);
ALTER TABLE core_tournament ADD COLUMN forum_tab_cards_synced BOOLEAN NOT NULL DEFAULT FALSE;
CREATE UNIQUE INDEX core_tournament_forum_publication_id ON core_tournament(forum_publication_id);
