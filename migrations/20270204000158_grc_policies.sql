-- Policies and attestations (design doc §8.18, ADR-105): an
-- organization's policies, versioned with approval, published to its
-- people, and acknowledged (attested) by client contacts and staff.

CREATE TABLE grc_policies (
    id                    uuid PRIMARY KEY,
    org_id                uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    program_id            uuid REFERENCES grc_programs (id) ON DELETE SET NULL,
    title                 text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 200),
    category              text CHECK (length(category) <= 100),
    owner_id              uuid REFERENCES users (id) ON DELETE SET NULL,
    status                text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'published', 'retired')),
    -- The version people read and attest.
    published_version     integer,
    review_interval_days  integer NOT NULL DEFAULT 365 CHECK (review_interval_days BETWEEN 30 AND 1095),
    next_review_on        date,
    review_notified_for   date,
    created_by            uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at            timestamptz NOT NULL DEFAULT now(),
    updated_at            timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_policies_org ON grc_policies (org_id, status);

CREATE TABLE grc_policy_versions (
    policy_id     uuid NOT NULL REFERENCES grc_policies (id) ON DELETE CASCADE,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    version       integer NOT NULL,
    -- Markdown.
    body          text NOT NULL CHECK (length(body) BETWEEN 1 AND 200000),
    changes       text CHECK (length(changes) <= 2000),
    status        text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'approved', 'published', 'superseded')),
    approved_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    approved_at   timestamptz,
    published_at  timestamptz,
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (policy_id, version)
);

CREATE TABLE grc_policy_controls (
    policy_id   uuid NOT NULL REFERENCES grc_policies (id) ON DELETE CASCADE,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    control_id  uuid NOT NULL REFERENCES grc_controls (id) ON DELETE CASCADE,
    PRIMARY KEY (policy_id, control_id)
);

-- Someone asked to read a version, and when they did.
CREATE TABLE grc_policy_attestations (
    id            uuid PRIMARY KEY,
    policy_id     uuid NOT NULL REFERENCES grc_policies (id) ON DELETE CASCADE,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    version       integer NOT NULL,
    -- A client contact (in the portal) or a staff user.
    contact_id    uuid REFERENCES crm_contacts (id) ON DELETE CASCADE,
    user_id       uuid REFERENCES users (id) ON DELETE CASCADE,
    requested_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    requested_at  timestamptz NOT NULL DEFAULT now(),
    attested_at   timestamptz,
    signer_name   text CHECK (length(signer_name) <= 200),
    account_id    uuid,
    ip            text,
    CHECK ((contact_id IS NULL) <> (user_id IS NULL))
);
CREATE UNIQUE INDEX grc_policy_attestations_contact ON grc_policy_attestations (policy_id, version, contact_id)
    WHERE contact_id IS NOT NULL;
CREATE UNIQUE INDEX grc_policy_attestations_user ON grc_policy_attestations (policy_id, version, user_id)
    WHERE user_id IS NOT NULL;

ALTER TABLE grc_policies ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_policy_versions ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_policy_controls ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_policy_attestations ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['grc_policies', 'grc_policy_versions', 'grc_policy_controls', 'grc_policy_attestations'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;
