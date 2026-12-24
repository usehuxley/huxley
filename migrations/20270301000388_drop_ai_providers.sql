-- ADR-140: the AI providers of ADR-031 were converted to AI provider
-- integrations on startup (each row deleted as it was converted), so the
-- table is empty. The call log's link to it goes too.
ALTER TABLE ai_calls DROP COLUMN provider_id;
DROP TABLE ai_providers;
