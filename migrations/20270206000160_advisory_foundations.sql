-- Advisory foundations (design doc §8.17, ADR-107, ADR-108): service tiers,
-- client profiles and stakeholders, the standards library, alignment with
-- automatic checks, alignment reviews, and the alignment score.

-- Service tiers: set review cadence (later) and which standards apply.
CREATE TABLE adv_tiers (
    id           uuid PRIMARY KEY,
    name         text NOT NULL UNIQUE CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    description  text CHECK (length(description) <= 2000),
    position     integer NOT NULL DEFAULT 0,
    created_at   timestamptz NOT NULL DEFAULT now()
);

-- One profile per client company.
CREATE TABLE adv_profiles (
    org_id              uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    tier_id             uuid REFERENCES adv_tiers (id) ON DELETE SET NULL,
    goals               text CHECK (length(goals) <= 10000),
    priorities          text CHECK (length(priorities) <= 10000),
    vcio_id             uuid REFERENCES users (id) ON DELETE SET NULL,
    vciso_id            uuid REFERENCES users (id) ON DELETE SET NULL,
    account_manager_id  uuid REFERENCES users (id) ON DELETE SET NULL,
    notes               text CHECK (length(notes) <= 10000),
    updated_at          timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX adv_profiles_advisors ON adv_profiles (vcio_id, vciso_id, account_manager_id);

CREATE TABLE adv_stakeholders (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    contact_id  uuid NOT NULL REFERENCES crm_contacts (id) ON DELETE CASCADE,
    role        text NOT NULL CHECK (role IN ('decision_maker', 'finance', 'technical', 'champion', 'other')),
    notes       text CHECK (length(notes) <= 2000),
    UNIQUE (org_id, contact_id, role)
);

-- The standards library: instance-wide, from a pack or written here.
CREATE TABLE adv_standards (
    id                    uuid PRIMARY KEY,
    -- Stable across pack versions, e.g. "identity.mfa-everyone".
    key                   text NOT NULL UNIQUE CHECK (key ~ '^[a-z0-9][a-z0-9._-]{0,99}$'),
    category              text NOT NULL CHECK (length(btrim(category)) BETWEEN 1 AND 100),
    question              text NOT NULL CHECK (length(btrim(question)) BETWEEN 1 AND 500),
    why                   text CHECK (length(why) <= 4000),
    how_to_check          text CHECK (length(how_to_check) <= 4000),
    remedy                text CHECK (length(remedy) <= 4000),
    priority              text NOT NULL DEFAULT 'medium' CHECK (priority IN ('low', 'medium', 'high', 'critical')),
    review_interval_days  integer NOT NULL DEFAULT 365 CHECK (review_interval_days BETWEEN 30 AND 1095),
    -- Only for clients on these tiers; empty means every client.
    tier_ids              uuid[] NOT NULL DEFAULT '{}',
    active                boolean NOT NULL DEFAULT true,
    -- The pack it came from; edits here are kept on reinstall.
    pack_key              text,
    edited                boolean NOT NULL DEFAULT false,
    created_at            timestamptz NOT NULL DEFAULT now(),
    updated_at            timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX adv_standards_category ON adv_standards (category, key);

-- Each client's current alignment with each standard.
CREATE TABLE adv_alignments (
    org_id             uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    standard_id        uuid NOT NULL REFERENCES adv_standards (id) ON DELETE CASCADE,
    status             text NOT NULL DEFAULT 'not_reviewed'
                         CHECK (status IN ('aligned', 'misaligned', 'not_applicable', 'not_reviewed')),
    notes              text CHECK (length(notes) <= 10000),
    reviewed_at        timestamptz,
    reviewed_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    next_review_on     date,
    -- The automatic check: the workflow that last recorded one, and what it found.
    check_workflow_id  uuid REFERENCES workflows (id) ON DELETE SET NULL,
    check_aligned      boolean,
    check_summary      text CHECK (length(check_summary) <= 20000),
    check_data         jsonb,
    check_run_id       uuid,
    checked_at         timestamptz,
    PRIMARY KEY (org_id, standard_id)
);

-- A review of a client against the standards, assigned with a due date.
CREATE TABLE adv_alignment_reviews (
    id            uuid PRIMARY KEY,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    title         text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 200),
    status        text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'completed', 'cancelled')),
    assignee_id   uuid REFERENCES users (id) ON DELETE SET NULL,
    due_on        date,
    -- Score when completed.
    score         numeric(5, 1),
    completed_at  timestamptz,
    completed_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX adv_alignment_reviews_org ON adv_alignment_reviews (org_id, created_at DESC);
CREATE INDEX adv_alignment_reviews_assignee ON adv_alignment_reviews (assignee_id) WHERE status = 'open';

-- The review's answers; completing it makes them the client's alignment.
CREATE TABLE adv_alignment_review_items (
    review_id    uuid NOT NULL REFERENCES adv_alignment_reviews (id) ON DELETE CASCADE,
    standard_id  uuid NOT NULL REFERENCES adv_standards (id) ON DELETE CASCADE,
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    status       text NOT NULL DEFAULT 'not_reviewed'
                   CHECK (status IN ('aligned', 'misaligned', 'not_applicable', 'not_reviewed')),
    notes        text CHECK (length(notes) <= 10000),
    -- Filled from the automatic check when the review started.
    prefilled    boolean NOT NULL DEFAULT false,
    answered_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    answered_at  timestamptz,
    PRIMARY KEY (review_id, standard_id)
);

-- The score each day it changed, for the trend.
CREATE TABLE adv_alignment_scores (
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    day          date NOT NULL,
    score        numeric(5, 1),
    by_category  jsonb NOT NULL DEFAULT '{}',
    PRIMARY KEY (org_id, day)
);

ALTER TABLE adv_profiles ENABLE ROW LEVEL SECURITY;
ALTER TABLE adv_stakeholders ENABLE ROW LEVEL SECURITY;
ALTER TABLE adv_alignments ENABLE ROW LEVEL SECURITY;
ALTER TABLE adv_alignment_reviews ENABLE ROW LEVEL SECURITY;
ALTER TABLE adv_alignment_review_items ENABLE ROW LEVEL SECURITY;
ALTER TABLE adv_alignment_scores ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['adv_profiles', 'adv_stakeholders', 'adv_alignments', 'adv_alignment_reviews',
                             'adv_alignment_review_items', 'adv_alignment_scores'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;

-- Technicians and sales advise; read-only users see it.
UPDATE roles SET permissions = permissions || '{advisory:read,advisory:advise}'
 WHERE key IN ('technician', 'sales') AND is_system;
UPDATE roles SET permissions = permissions || '{advisory:read}'
 WHERE key = 'read_only' AND is_system;
