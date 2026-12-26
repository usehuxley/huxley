-- Campaign email (ADR-146): emails written for a campaign, and who each
-- went to. Sent by the worker through the system mailer.

CREATE TABLE marketing_emails (
    id           uuid PRIMARY KEY,
    campaign_id  uuid NOT NULL REFERENCES marketing_campaigns (id) ON DELETE CASCADE,
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    subject      text NOT NULL CHECK (length(subject) BETWEEN 1 AND 300),
    body         text NOT NULL DEFAULT '' CHECK (length(body) <= 100000),
    -- Member statuses it goes to; empty: everyone not unsubscribed or bounced.
    statuses     text[] NOT NULL DEFAULT '{}',
    status       text NOT NULL DEFAULT 'draft'
                 CHECK (status IN ('draft', 'scheduled', 'sending', 'sent', 'cancelled')),
    scheduled_at timestamptz,
    started_at   timestamptz,
    finished_at  timestamptz,
    -- Copied from the settings when it's scheduled.
    track_opens  boolean NOT NULL DEFAULT false,
    track_clicks boolean NOT NULL DEFAULT false,
    created_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    sent_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    version      integer NOT NULL DEFAULT 1,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX marketing_emails_campaign ON marketing_emails (campaign_id, created_at DESC);
CREATE INDEX marketing_emails_due ON marketing_emails (scheduled_at) WHERE status = 'scheduled';

CREATE TABLE marketing_email_sends (
    email_id    uuid NOT NULL REFERENCES marketing_emails (id) ON DELETE CASCADE,
    contact_id  uuid NOT NULL REFERENCES crm_contacts (id) ON DELETE CASCADE,
    -- The campaign's org, for row-level security.
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    address     text,
    status      text NOT NULL CHECK (status IN ('pending', 'sent', 'failed', 'skipped', 'bounced')),
    skip_reason text,
    attempts    integer NOT NULL DEFAULT 0,
    next_at     timestamptz,
    error       text,
    -- SHA-256 of the recipient's random token (unsubscribe and tracking).
    token_hash  bytea UNIQUE,
    sent_at     timestamptz,
    opened_at   timestamptz,
    clicked_at  timestamptz,
    PRIMARY KEY (email_id, contact_id)
);
CREATE INDEX marketing_email_sends_due ON marketing_email_sends (next_at) WHERE status = 'pending';

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['marketing_emails', 'marketing_email_sends'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_scope', t);
    END LOOP;
END $$;
