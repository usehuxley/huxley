-- Escalations made by workflow steps (sc-193): `core.ticket.escalate` is
-- keyed on the run's step, so a step that runs again (a worker that died
-- after committing, or a retry policy) doesn't move the ticket up a second
-- tier: the repeat returns what the first run of the step did.

CREATE TABLE sd_escalation_steps (
    run_id     uuid NOT NULL REFERENCES runs (id) ON DELETE CASCADE,
    step_key   text NOT NULL,
    ticket_id  uuid NOT NULL REFERENCES sd_tickets (id) ON DELETE CASCADE,
    org_id     uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- The step's output the first time it ran.
    output     jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (run_id, step_key)
);
CREATE INDEX sd_escalation_steps_ticket ON sd_escalation_steps (ticket_id);

ALTER TABLE sd_escalation_steps ENABLE ROW LEVEL SECURITY;
CREATE POLICY sd_escalation_steps_all ON sd_escalation_steps FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
