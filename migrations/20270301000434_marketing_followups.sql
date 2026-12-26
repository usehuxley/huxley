-- Marketing follow-ups (ADR-146 addendum, sc-330):
--
-- - A marketing sender: campaign email's From and Reply-To, apart from the
--   system mailer's, on a domain Huxley already sends or receives for (or
--   one an administrator adds).
-- - Bounce reports (RFC 3464 DSNs) read from a mailbox kept for them.
-- - Sign-up forms: public pages where people opt in, with what they agreed
--   to, when, and from where.

ALTER TABLE marketing_settings
    ADD COLUMN from_name        text CHECK (length(from_name) BETWEEN 1 AND 100),
    ADD COLUMN from_address     text CHECK (length(from_address) BETWEEN 3 AND 320),
    ADD COLUMN reply_to         text CHECK (length(reply_to) BETWEEN 3 AND 320),
    -- Domains campaign email may be sent from besides the system mailer's
    -- and the mailboxes' (lower-cased).
    ADD COLUMN sender_domains   text[] NOT NULL DEFAULT '{}',
    -- The mailbox bounce reports arrive in; its address is the envelope
    -- sender (Return-Path) of campaign email.
    ADD COLUMN bounce_mailbox_id uuid REFERENCES sd_mailboxes (id) ON DELETE SET NULL;

-- A mailbox may be kept for bounce reports: they never open tickets.
ALTER TABLE sd_mailboxes DROP CONSTRAINT sd_mailboxes_purpose_check;
ALTER TABLE sd_mailboxes ADD CONSTRAINT sd_mailboxes_purpose_check
    CHECK (purpose IN ('tickets', 'sales_log', 'marketing_bounces'));

-- Each message read from the bounce mailbox, once, and what it said.
CREATE TABLE marketing_bounce_reports (
    email_id     uuid PRIMARY KEY REFERENCES sd_inbound_emails (id) ON DELETE CASCADE,
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- bounced: a permanent failure matched to a campaign email; delayed: a
    -- temporary one; unmatched: no campaign email went to it; not_a_report:
    -- not a delivery status notification.
    outcome      text NOT NULL CHECK (outcome IN ('bounced', 'delayed', 'unmatched', 'not_a_report')),
    recipients   jsonb NOT NULL DEFAULT '[]',
    processed_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE marketing_signup_forms (
    id            uuid PRIMARY KEY,
    -- The provider organization running it: new contacts are made here.
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name          text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    -- In the public address: random, not a secret.
    slug          text NOT NULL UNIQUE CHECK (slug ~ '^[A-Za-z0-9_-]{16,64}$'),
    title         text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 200),
    intro         text NOT NULL DEFAULT '' CHECK (length(intro) <= 4000),
    -- What people agree to, shown by the box they tick and kept with each sign-up.
    consent_text  text NOT NULL CHECK (length(btrim(consent_text)) BETWEEN 1 AND 2000),
    ask_company   boolean NOT NULL DEFAULT true,
    -- A confirmation link is emailed first (double opt-in).
    confirm       boolean NOT NULL DEFAULT true,
    -- Where new sign-ups go: a static list, a campaign (as registered).
    list_id       uuid REFERENCES marketing_lists (id) ON DELETE SET NULL,
    campaign_id   uuid REFERENCES marketing_campaigns (id) ON DELETE SET NULL,
    thanks        text NOT NULL DEFAULT '' CHECK (length(thanks) <= 2000),
    active        boolean NOT NULL DEFAULT true,
    version       integer NOT NULL DEFAULT 1,
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX marketing_signup_forms_org ON marketing_signup_forms (org_id);

-- Every sign-up: the record of consent.
CREATE TABLE marketing_signups (
    id            uuid PRIMARY KEY,
    form_id       uuid NOT NULL REFERENCES marketing_signup_forms (id) ON DELETE CASCADE,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    email         text NOT NULL CHECK (length(email) <= 320),
    first_name    text NOT NULL DEFAULT '' CHECK (length(first_name) <= 100),
    last_name     text NOT NULL DEFAULT '' CHECK (length(last_name) <= 100),
    company       text NOT NULL DEFAULT '' CHECK (length(company) <= 200),
    -- The consent text as it was shown.
    consent_text  text NOT NULL,
    ip            text,
    user_agent    text CHECK (length(user_agent) <= 500),
    -- pending: waiting for the emailed confirmation; confirmed: consent recorded.
    status        text NOT NULL CHECK (status IN ('pending', 'confirmed', 'expired')),
    -- SHA-256 of the confirmation link's token, while pending.
    token_hash    bytea UNIQUE,
    contact_ids   uuid[] NOT NULL DEFAULT '{}',
    created_at    timestamptz NOT NULL DEFAULT now(),
    confirmed_at  timestamptz
);
CREATE INDEX marketing_signups_form ON marketing_signups (form_id, created_at DESC);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['marketing_bounce_reports', 'marketing_signup_forms', 'marketing_signups'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;
