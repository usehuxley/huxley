-- AI providers as integrations (ADR-140): budgets and model lists per
-- connection, and calls counted against the connection they went through.

-- A connection to an AI provider may have a monthly token budget, counted
-- across every organization and feature that calls through it.
CREATE TABLE ai_budgets (
    connection_id         uuid PRIMARY KEY REFERENCES connections (id) ON DELETE CASCADE,
    -- The connection's organization.
    org_id                uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    monthly_token_budget  bigint NOT NULL CHECK (monthly_token_budget > 0),
    updated_by            uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at            timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE ai_budgets ENABLE ROW LEVEL SECURITY;
CREATE POLICY ai_budgets_all ON ai_budgets FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The models a provider lists through a connection, as last fetched: for
-- pickers only. Runs never read it.
CREATE TABLE ai_model_lists (
    connection_id  uuid PRIMARY KEY REFERENCES connections (id) ON DELETE CASCADE,
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- [{id, use, label}]
    models         jsonb NOT NULL DEFAULT '[]',
    fetched_at     timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE ai_model_lists ENABLE ROW LEVEL SECURITY;
CREATE POLICY ai_model_lists_all ON ai_model_lists FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

ALTER TABLE ai_calls
    ADD COLUMN integration_id uuid REFERENCES integrations (id) ON DELETE SET NULL,
    ADD COLUMN connection_id  uuid REFERENCES connections (id) ON DELETE SET NULL;

CREATE INDEX ai_calls_connection_month ON ai_calls (connection_id, created_at)
    WHERE connection_id IS NOT NULL;
