-- Marketing (ADR-146, sc-314): campaigns, their members and responses,
-- static and dynamic lists of contacts, marketing consent, a global
-- suppression list by address, and campaign attribution on leads and
-- opportunities.
--
-- Campaigns and lists belong to the provider organization running them;
-- members carry the campaign's (or list's) organization, so row-level
-- security follows the campaign. Consent follows the contact.

CREATE TABLE marketing_campaigns (
    id                uuid PRIMARY KEY,
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    number            bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    name              text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    kind              text NOT NULL DEFAULT 'email'
                      CHECK (kind IN ('email', 'event', 'webinar', 'advertising', 'content', 'other')),
    status            text NOT NULL DEFAULT 'planned'
                      CHECK (status IN ('planned', 'active', 'completed', 'cancelled')),
    starts_on         date,
    ends_on           date,
    owner_id          uuid REFERENCES users (id) ON DELETE SET NULL,
    description       text NOT NULL DEFAULT '' CHECK (length(description) <= 8000),
    budget            numeric(18,4) NOT NULL DEFAULT 0 CHECK (budget >= 0),
    actual_cost       numeric(18,4) NOT NULL DEFAULT 0 CHECK (actual_cost >= 0),
    expected_revenue  numeric(18,4) NOT NULL DEFAULT 0 CHECK (expected_revenue >= 0),
    currency          text NOT NULL DEFAULT 'USD' CHECK (currency ~ '^[A-Z]{3}$'),
    version           integer NOT NULL DEFAULT 1,
    created_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    CHECK (ends_on IS NULL OR starts_on IS NULL OR ends_on >= starts_on)
);
CREATE INDEX marketing_campaigns_org ON marketing_campaigns (org_id, status);
CREATE INDEX marketing_campaigns_name ON marketing_campaigns USING gin (name gin_trgm_ops);

CREATE TABLE marketing_lists (
    id           uuid PRIMARY KEY,
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name         text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description  text NOT NULL DEFAULT '' CHECK (length(description) <= 2000),
    -- static: members added by hand; dynamic: `filter`, resolved when used.
    kind         text NOT NULL CHECK (kind IN ('static', 'dynamic')),
    filter       jsonb NOT NULL DEFAULT '{}'::jsonb,
    version      integer NOT NULL DEFAULT 1,
    created_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX marketing_lists_org ON marketing_lists (org_id);

CREATE TABLE marketing_list_members (
    list_id     uuid NOT NULL REFERENCES marketing_lists (id) ON DELETE CASCADE,
    contact_id  uuid NOT NULL REFERENCES crm_contacts (id) ON DELETE CASCADE,
    -- The list's organization.
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    added_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    added_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (list_id, contact_id)
);
CREATE INDEX marketing_list_members_contact ON marketing_list_members (contact_id);

CREATE TABLE marketing_campaign_members (
    campaign_id   uuid NOT NULL REFERENCES marketing_campaigns (id) ON DELETE CASCADE,
    contact_id    uuid NOT NULL REFERENCES crm_contacts (id) ON DELETE CASCADE,
    -- The campaign's organization.
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    status        text NOT NULL DEFAULT 'targeted'
                  CHECK (status IN ('targeted', 'sent', 'responded', 'registered', 'attended',
                                    'no_show', 'converted', 'unsubscribed', 'bounced')),
    -- The list they were added from, if any.
    list_id       uuid REFERENCES marketing_lists (id) ON DELETE SET NULL,
    note          text CHECK (length(note) <= 2000),
    responded_at  timestamptz,
    added_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    added_at      timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (campaign_id, contact_id)
);
CREATE INDEX marketing_campaign_members_contact ON marketing_campaign_members (contact_id);
CREATE INDEX marketing_campaign_members_status ON marketing_campaign_members (campaign_id, status);

-- A contact's marketing consent now. No row: not recorded.
CREATE TABLE marketing_consents (
    contact_id  uuid PRIMARY KEY REFERENCES crm_contacts (id) ON DELETE CASCADE,
    -- The contact's organization.
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    status      text NOT NULL CHECK (status IN ('opted_in', 'opted_out')),
    source      text NOT NULL CHECK (source IN ('manual', 'import', 'form', 'api', 'workflow',
                                                'email_link', 'one_click')),
    note        text CHECK (length(note) <= 500),
    changed_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    changed_at  timestamptz NOT NULL DEFAULT now()
);

-- Every change of consent, newest last.
CREATE TABLE marketing_consent_history (
    id          uuid PRIMARY KEY,
    contact_id  uuid NOT NULL REFERENCES crm_contacts (id) ON DELETE CASCADE,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    status      text CHECK (status IN ('opted_in', 'opted_out')),
    source      text NOT NULL,
    note        text CHECK (length(note) <= 500),
    changed_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    changed_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX marketing_consent_history_contact ON marketing_consent_history (contact_id, changed_at);

-- Addresses campaign email never goes to, whoever they belong to. Only
-- readable in system scope: staff see a contact's, not the list.
CREATE TABLE marketing_suppressions (
    -- Lower-cased.
    email       text PRIMARY KEY CHECK (email = lower(email) AND length(email) <= 320),
    reason      text NOT NULL CHECK (reason IN ('unsubscribed', 'bounced', 'complaint', 'manual')),
    detail      text CHECK (length(detail) <= 1000),
    created_at  timestamptz NOT NULL DEFAULT now()
);

-- Instance-wide settings: one row.
CREATE TABLE marketing_settings (
    id                  boolean PRIMARY KEY DEFAULT true CHECK (id),
    -- opt_out: email anyone who hasn't opted out; opt_in: only those who opted in.
    consent_mode        text NOT NULL DEFAULT 'opt_out' CHECK (consent_mode IN ('opt_out', 'opt_in')),
    -- Campaign emails sent per minute, at most.
    send_rate           integer NOT NULL DEFAULT 60 CHECK (send_rate BETWEEN 1 AND 6000),
    track_opens         boolean NOT NULL DEFAULT false,
    track_clicks        boolean NOT NULL DEFAULT false,
    -- A postal address or similar for the footer of every campaign email.
    footer              text NOT NULL DEFAULT '' CHECK (length(footer) <= 1000),
    version             integer NOT NULL DEFAULT 1,
    updated_by          uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at          timestamptz NOT NULL DEFAULT now()
);
INSERT INTO marketing_settings DEFAULT VALUES;

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['marketing_campaigns', 'marketing_lists', 'marketing_list_members',
                             'marketing_campaign_members', 'marketing_consents',
                             'marketing_consent_history'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;

ALTER TABLE marketing_suppressions ENABLE ROW LEVEL SECURITY;
CREATE POLICY marketing_suppressions_system ON marketing_suppressions FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all())) WITH CHECK ((SELECT huxley_scope_all()));

-- Why an address is suppressed, if it is: for showing a contact's, and
-- checking it, in the caller's scope. A definer: the list itself is only
-- readable in system scope.
CREATE FUNCTION marketing_suppression_reason(address text) RETURNS text
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT reason FROM marketing_suppressions WHERE email = lower(btrim(address))
$$;

-- The person subscribed again: lifts their own unsubscribe (not a bounce
-- or a complaint).
CREATE FUNCTION marketing_unsuppress(address text) RETURNS void
LANGUAGE sql VOLATILE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    DELETE FROM marketing_suppressions WHERE email = lower(btrim(address)) AND reason = 'unsubscribed'
$$;

-- Source campaign of leads and opportunities.
ALTER TABLE sales_leads
    ADD COLUMN campaign_id uuid REFERENCES marketing_campaigns (id) ON DELETE SET NULL;
ALTER TABLE sales_opportunities
    ADD COLUMN campaign_id uuid REFERENCES marketing_campaigns (id) ON DELETE SET NULL;
CREATE INDEX sales_leads_campaign ON sales_leads (campaign_id) WHERE campaign_id IS NOT NULL;
CREATE INDEX sales_opportunities_campaign ON sales_opportunities (campaign_id)
    WHERE campaign_id IS NOT NULL;

-- A Marketing role; Sales and Read-only can look.
INSERT INTO roles (id, key, name, description, permissions, is_system)
VALUES (gen_random_uuid(), 'marketing', 'Marketing',
        'Runs marketing campaigns and lists, and sends campaign email.',
        '{marketing:read,marketing:manage,crm:read,org:read}', true)
ON CONFLICT (key) DO NOTHING;
UPDATE roles SET permissions = permissions || '{marketing:read}'
 WHERE key IN ('sales', 'read_only') AND is_system;
