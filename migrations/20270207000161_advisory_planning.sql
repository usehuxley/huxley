-- Advisory planning (design doc §8.17, ADR-109): recommendations grouped
-- into initiatives, decided by the client, laid out on a quarterly
-- roadmap, and turned into an opportunity, a project or tickets.

CREATE TABLE adv_initiatives (
    id             uuid PRIMARY KEY,
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    title          text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 200),
    description    text CHECK (length(description) <= 10000),
    status         text NOT NULL DEFAULT 'proposed'
                     CHECK (status IN ('proposed', 'approved', 'in_progress', 'done', 'deferred', 'declined')),
    -- Quarters as YYYY-Qn.
    start_quarter  text CHECK (start_quarter ~ '^[0-9]{4}-Q[1-4]$'),
    end_quarter    text CHECK (end_quarter ~ '^[0-9]{4}-Q[1-4]$'),
    depends_on     uuid[] NOT NULL DEFAULT '{}',
    owner_id       uuid REFERENCES users (id) ON DELETE SET NULL,
    opportunity_id uuid REFERENCES sales_opportunities (id) ON DELETE SET NULL,
    project_id     uuid REFERENCES prj_projects (id) ON DELETE SET NULL,
    created_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now(),
    CHECK (end_quarter IS NULL OR start_quarter IS NOT NULL AND end_quarter >= start_quarter)
);
CREATE INDEX adv_initiatives_org ON adv_initiatives (org_id, start_quarter);

CREATE TABLE adv_recommendations (
    id                     uuid PRIMARY KEY,
    org_id                 uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    initiative_id          uuid REFERENCES adv_initiatives (id) ON DELETE SET NULL,
    title                  text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 300),
    -- In business language: what and why.
    description            text CHECK (length(description) <= 10000),
    category               text CHECK (length(category) <= 100),
    source                 text NOT NULL DEFAULT 'manual'
                             CHECK (source IN ('manual', 'standard', 'risk', 'asset', 'ticket_trend')),
    standard_id            uuid REFERENCES adv_standards (id) ON DELETE SET NULL,
    risk_id                uuid REFERENCES grc_risks (id) ON DELETE SET NULL,
    asset_id               uuid,
    priority               text NOT NULL DEFAULT 'medium' CHECK (priority IN ('low', 'medium', 'high', 'critical')),
    one_time_cost          numeric(14, 2) NOT NULL DEFAULT 0 CHECK (one_time_cost >= 0),
    -- Per month.
    recurring_cost         numeric(14, 2) NOT NULL DEFAULT 0 CHECK (recurring_cost >= 0),
    currency               text NOT NULL DEFAULT 'USD' CHECK (currency ~ '^[A-Z]{3}$'),
    effort                 text CHECK (effort IN ('small', 'medium', 'large')),
    target_quarter         text CHECK (target_quarter ~ '^[0-9]{4}-Q[1-4]$'),
    -- draft: staff only; proposed: shown to the client for a decision.
    status                 text NOT NULL DEFAULT 'draft'
                             CHECK (status IN ('draft', 'proposed', 'approved', 'deferred', 'declined', 'done')),
    decided_at             timestamptz,
    decided_by_user_id     uuid REFERENCES users (id) ON DELETE SET NULL,
    decided_by_contact_id  uuid REFERENCES crm_contacts (id) ON DELETE SET NULL,
    decided_by_name        text CHECK (length(decided_by_name) <= 200),
    decision_note          text CHECK (length(decision_note) <= 4000),
    opportunity_id         uuid REFERENCES sales_opportunities (id) ON DELETE SET NULL,
    project_id             uuid REFERENCES prj_projects (id) ON DELETE SET NULL,
    ticket_id              uuid REFERENCES sd_tickets (id) ON DELETE SET NULL,
    created_by             uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at             timestamptz NOT NULL DEFAULT now(),
    updated_at             timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX adv_recommendations_org ON adv_recommendations (org_id, status);
CREATE INDEX adv_recommendations_initiative ON adv_recommendations (initiative_id);
-- One open recommendation per standard or risk, so suggesting again doesn't repeat them.
CREATE UNIQUE INDEX adv_recommendations_open_standard ON adv_recommendations (org_id, standard_id)
    WHERE standard_id IS NOT NULL AND status IN ('draft', 'proposed', 'approved', 'deferred');
CREATE UNIQUE INDEX adv_recommendations_open_risk ON adv_recommendations (org_id, risk_id)
    WHERE risk_id IS NOT NULL AND status IN ('draft', 'proposed', 'approved', 'deferred');

ALTER TABLE adv_initiatives ENABLE ROW LEVEL SECURITY;
ALTER TABLE adv_recommendations ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['adv_initiatives', 'adv_recommendations'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;
