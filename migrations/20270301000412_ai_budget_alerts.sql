-- AI budget alerts (sc-312): tell people when a connection's monthly
-- token use reaches set percentages of its budget, and when it's exceeded.
-- A budget may now be only for alerts: `stop_at_budget` refuses calls once
-- it's used up, as every budget did before (existing budgets keep that).

ALTER TABLE ai_budgets
    ADD COLUMN alert_percents smallint[] NOT NULL DEFAULT '{50,80,100}'
        CHECK (cardinality(alert_percents) <= 10
               AND 1 <= ALL (alert_percents) AND 100 >= ALL (alert_percents)),
    ADD COLUMN alert_exceeded boolean NOT NULL DEFAULT true,
    ADD COLUMN stop_at_budget boolean NOT NULL DEFAULT false;

UPDATE ai_budgets SET stop_at_budget = true;

-- The alerts sent, one per connection, month and level: a level is a
-- percentage ('50', '80', '100') or 'exceeded'. The primary key is what
-- keeps two calls finishing at once from both alerting.
CREATE TABLE ai_budget_alerts (
    connection_id  uuid NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    -- The connection's organization.
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- The first day of the (UTC) month counted.
    period_start   date NOT NULL,
    level          text NOT NULL CHECK (level ~ '^([1-9][0-9]?|100|exceeded)$'),
    used           bigint NOT NULL,
    budget         bigint NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (connection_id, period_start, level)
);

ALTER TABLE ai_budget_alerts ENABLE ROW LEVEL SECURITY;
CREATE POLICY ai_budget_alerts_all ON ai_budget_alerts FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
