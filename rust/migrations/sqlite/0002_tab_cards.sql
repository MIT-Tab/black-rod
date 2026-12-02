ALTER TABLE core_tournamentimport ADD COLUMN tab_cards TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(tab_cards));
CREATE TABLE core_judge (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name VARCHAR(128) NOT NULL,
    source_key VARCHAR(133) NOT NULL,
    source_tournament_id BIGINT REFERENCES core_tournament(id) DEFERRABLE INITIALLY DEFERRED,
    UNIQUE (source_tournament_id, source_key)
);
ALTER TABLE core_importedroundjudge ADD COLUMN judge_id BIGINT REFERENCES core_judge(id) DEFERRABLE INITIALLY DEFERRED;
CREATE INDEX core_importedroundjudge_judge ON core_importedroundjudge(judge_id);
INSERT INTO django_content_type (app_label, model) VALUES ('core','judge')
ON CONFLICT (app_label,model) DO NOTHING;
INSERT INTO auth_permission (name, content_type_id, codename)
SELECT 'Can ' || action || ' judge', (SELECT id FROM django_content_type WHERE app_label='core' AND model='judge'), action || '_judge'
FROM (SELECT 'add' AS action UNION ALL SELECT 'change' UNION ALL SELECT 'delete' UNION ALL SELECT 'view') actions
WHERE TRUE
ON CONFLICT (content_type_id,codename) DO NOTHING;
