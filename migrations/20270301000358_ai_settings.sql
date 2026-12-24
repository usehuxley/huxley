-- Settings → AI (ADR-140): the AI model choice the platform uses without a
-- workflow, per organization and use, inherited down the tree. Integration
-- and connection are keys, resolved from the organization using them.
CREATE TABLE ai_settings (
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    purpose      text NOT NULL CHECK (purpose IN ('chat', 'embeddings')),
    integration  text NOT NULL,
    connection   text,
    -- The model, as chosen (the integration's default filled in).
    model        text NOT NULL,
    updated_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, purpose)
);

ALTER TABLE ai_settings ENABLE ROW LEVEL SECURITY;
CREATE POLICY ai_settings_all ON ai_settings FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
