ALTER TABLE core_immaculategridboard ADD COLUMN score_explanations JSONB NOT NULL DEFAULT '[]'::jsonb;
