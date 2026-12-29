-- AI budget periods (sc-328): a budget counts tokens per day, per week or
-- per calendar month, in the time zone of the connection's organization
-- (weeks start on Monday). Budgets so far were monthly (in UTC).

ALTER TABLE ai_budgets RENAME COLUMN monthly_token_budget TO token_budget;
ALTER TABLE ai_budgets
    ADD COLUMN period text NOT NULL DEFAULT 'month' CHECK (period IN ('day', 'week', 'month'));

-- Alerts are once per level per period: `period_start` is the period's
-- first day in the organization's time zone, and `period` tells a day's
-- alerts from a month's that start on the same date.
ALTER TABLE ai_budget_alerts
    ADD COLUMN period text NOT NULL DEFAULT 'month' CHECK (period IN ('day', 'week', 'month'));
ALTER TABLE ai_budget_alerts DROP CONSTRAINT ai_budget_alerts_pkey;
ALTER TABLE ai_budget_alerts ADD PRIMARY KEY (connection_id, period, period_start, level);
