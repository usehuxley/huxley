-- Support tiers and ticket escalation (sc-183, docs/servicedesk.md).
--
-- An organization (usually the MSP, like its queues) keeps ordered support
-- tiers, each mapped to a queue and/or a team. Tickets use the tiers of the
-- nearest organization at or above theirs that has any. Escalating moves a
-- ticket up one tier; people without `ticket:escalate` ask for it with an
-- escalation request, which someone holding it approves or declines.

CREATE TABLE sd_support_tiers (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name        text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    description text NOT NULL DEFAULT '' CHECK (length(description) <= 2000),
    -- Where an escalated ticket goes: its queue, and the team it's assigned to.
    queue_id    uuid REFERENCES sd_queues (id) ON DELETE SET NULL,
    team_id     uuid REFERENCES teams (id) ON DELETE SET NULL,
    -- Lowest first: Tier 1 is the first.
    position    integer NOT NULL DEFAULT 0,
    version     integer NOT NULL DEFAULT 1,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX sd_support_tiers_name ON sd_support_tiers (org_id, lower(name));
CREATE INDEX sd_support_tiers_org ON sd_support_tiers (org_id, position);
CREATE INDEX sd_support_tiers_queue ON sd_support_tiers (queue_id) WHERE queue_id IS NOT NULL;
CREATE INDEX sd_support_tiers_team ON sd_support_tiers (team_id) WHERE team_id IS NOT NULL;

-- The tier a ticket was escalated to. Without one, a ticket is at the tier
-- its queue is mapped to (if any); moving it to another queue by hand
-- clears it.
ALTER TABLE sd_tickets
    ADD COLUMN tier_id uuid REFERENCES sd_support_tiers (id) ON DELETE SET NULL;
CREATE INDEX sd_tickets_tier ON sd_tickets (tier_id) WHERE tier_id IS NOT NULL;

CREATE TABLE sd_escalation_requests (
    id            uuid PRIMARY KEY,
    ticket_id     uuid NOT NULL REFERENCES sd_tickets (id) ON DELETE CASCADE,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    requested_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    reason        text NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 2000),
    status        text NOT NULL DEFAULT 'pending'
                  CHECK (status IN ('pending', 'approved', 'declined', 'withdrawn')),
    decided_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    decided_at    timestamptz,
    decision_note text CHECK (decision_note IS NULL OR length(decision_note) <= 2000),
    created_at    timestamptz NOT NULL DEFAULT now()
);
-- One pending request per ticket.
CREATE UNIQUE INDEX sd_escalation_requests_pending ON sd_escalation_requests (ticket_id)
    WHERE status = 'pending';
CREATE INDEX sd_escalation_requests_ticket ON sd_escalation_requests (ticket_id, created_at);

ALTER TABLE sd_support_tiers ENABLE ROW LEVEL SECURITY;
CREATE POLICY sd_support_tiers_all ON sd_support_tiers FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE sd_escalation_requests ENABLE ROW LEVEL SECURITY;
CREATE POLICY sd_escalation_requests_all ON sd_escalation_requests FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
