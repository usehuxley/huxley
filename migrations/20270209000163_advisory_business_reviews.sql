-- Business reviews (design doc §8.17, ADR-111): QBRs, EBRs and security
-- reviews from templates, on a cadence per service tier, assembled from
-- live data and frozen at delivery, with attendees, decisions and action
-- items that carry into the next review.

CREATE TABLE adv_review_templates (
    id          uuid PRIMARY KEY,
    key         text NOT NULL UNIQUE CHECK (key ~ '^[a-z0-9][a-z0-9._-]{0,99}$'),
    name        text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    audience    text NOT NULL CHECK (audience IN ('qbr', 'ebr', 'security')),
    description text CHECK (length(description) <= 2000),
    -- [{ "kind": "service_summary" | ..., "title": "...", "body": "..." }]
    sections    jsonb NOT NULL CHECK (jsonb_typeof(sections) = 'array'),
    active      boolean NOT NULL DEFAULT true,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);

INSERT INTO adv_review_templates (id, key, name, audience, description, sections) VALUES
    (gen_random_uuid(), 'qbr', 'Quarterly business review', 'qbr',
     'Service, health, alignment, the roadmap and decisions, with operational detail.',
     '[{"kind":"summary","title":"Summary"},{"kind":"service","title":"Service this period"},{"kind":"health","title":"Client health"},{"kind":"alignment","title":"Alignment with our standards"},{"kind":"security","title":"Security and compliance"},{"kind":"roadmap","title":"Roadmap and budget"},{"kind":"recommendations","title":"For your decision"},{"kind":"actions","title":"Action items"}]'),
    (gen_random_uuid(), 'ebr', 'Executive business review', 'ebr',
     'Short and business-level: outcomes, risk, the plan and what needs deciding.',
     '[{"kind":"summary","title":"Summary"},{"kind":"health","title":"How the partnership is going"},{"kind":"security","title":"Risk"},{"kind":"roadmap","title":"The plan and budget"},{"kind":"recommendations","title":"Decisions"},{"kind":"actions","title":"Next steps"}]'),
    (gen_random_uuid(), 'security-review', 'Security review', 'security',
     'For the vCISO: posture by framework, controls, risks and acceptances, and alignment.',
     '[{"kind":"summary","title":"Summary"},{"kind":"security","title":"Posture and risks"},{"kind":"alignment","title":"Security standards"},{"kind":"recommendations","title":"Recommended changes"},{"kind":"actions","title":"Action items"}]');

-- How often each tier gets each kind of review.
CREATE TABLE adv_tier_cadences (
    tier_id       uuid NOT NULL REFERENCES adv_tiers (id) ON DELETE CASCADE,
    template_id   uuid NOT NULL REFERENCES adv_review_templates (id) ON DELETE CASCADE,
    every_months  integer NOT NULL CHECK (every_months BETWEEN 1 AND 24),
    -- Raise review.due this many days before.
    lead_days     integer NOT NULL DEFAULT 21 CHECK (lead_days BETWEEN 0 AND 90),
    PRIMARY KEY (tier_id, template_id)
);

CREATE TABLE adv_business_reviews (
    id             uuid PRIMARY KEY,
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    template_id    uuid NOT NULL REFERENCES adv_review_templates (id) ON DELETE RESTRICT,
    title          text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 200),
    period_start   date NOT NULL,
    period_end     date NOT NULL CHECK (period_end >= period_start),
    status         text NOT NULL DEFAULT 'preparing'
                     CHECK (status IN ('preparing', 'ready', 'delivered', 'cancelled')),
    owner_id       uuid REFERENCES users (id) ON DELETE SET NULL,
    -- Due by (from the cadence), and when it's held.
    due_on         date,
    meeting_at     timestamptz,
    location       text CHECK (length(location) <= 500),
    -- What it was assembled from, as shown; frozen once delivered.
    snapshot       jsonb NOT NULL DEFAULT '{}',
    assembled_at   timestamptz,
    summary        text CHECK (length(summary) <= 20000),
    talking_points text CHECK (length(talking_points) <= 20000),
    notes          text CHECK (length(notes) <= 50000),
    delivered_at   timestamptz,
    -- Shown to the client in the portal once delivered.
    shared         boolean NOT NULL DEFAULT true,
    created_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX adv_business_reviews_org ON adv_business_reviews (org_id, period_end DESC);
CREATE INDEX adv_business_reviews_owner ON adv_business_reviews (owner_id) WHERE status IN ('preparing', 'ready');

CREATE TABLE adv_review_attendees (
    id          uuid PRIMARY KEY,
    review_id   uuid NOT NULL REFERENCES adv_business_reviews (id) ON DELETE CASCADE,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    user_id     uuid REFERENCES users (id) ON DELETE CASCADE,
    contact_id  uuid REFERENCES crm_contacts (id) ON DELETE CASCADE,
    attended    boolean,
    CHECK ((user_id IS NULL) <> (contact_id IS NULL)),
    UNIQUE (review_id, user_id),
    UNIQUE (review_id, contact_id)
);

CREATE TABLE adv_action_items (
    id                uuid PRIMARY KEY,
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- The review it was agreed in.
    review_id         uuid REFERENCES adv_business_reviews (id) ON DELETE SET NULL,
    title             text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 300),
    -- Who's doing it: the MSP or the client.
    side              text NOT NULL CHECK (side IN ('msp', 'client')),
    owner_user_id     uuid REFERENCES users (id) ON DELETE SET NULL,
    owner_contact_id  uuid REFERENCES crm_contacts (id) ON DELETE SET NULL,
    due_on            date,
    status            text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'done', 'cancelled')),
    done_at           timestamptz,
    overdue_notified  boolean NOT NULL DEFAULT false,
    created_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX adv_action_items_org ON adv_action_items (org_id, status);

-- The review a decision was made in.
ALTER TABLE adv_recommendations ADD COLUMN decided_in_review_id uuid REFERENCES adv_business_reviews (id) ON DELETE SET NULL;

ALTER TABLE adv_business_reviews ENABLE ROW LEVEL SECURITY;
ALTER TABLE adv_review_attendees ENABLE ROW LEVEL SECURITY;
ALTER TABLE adv_action_items ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['adv_business_reviews', 'adv_review_attendees', 'adv_action_items'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;
