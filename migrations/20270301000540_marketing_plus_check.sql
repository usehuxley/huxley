-- Marketing bounce follow-ups (sc-376, ADR-157 addendum).
--
-- - A send's bounce token now also goes in an X-Huxley-Bounce-Token header,
--   so sends through Microsoft Graph (which can't carry a VERP return path)
--   get one too. `verp` says whether it was also in the return path: only
--   those sends are kept out of the 30-day recipient fallback.
-- - The plus-addressing check: a probe sent to <bounce mailbox>+<token>@
--   <domain>, and whether it arrived in the bounce mailbox.

ALTER TABLE marketing_email_sends
    ADD COLUMN verp boolean NOT NULL DEFAULT false;
-- Until now a token was only ever made for a VERP return path.
UPDATE marketing_email_sends SET verp = true WHERE bounce_token_hash IS NOT NULL;

CREATE TABLE marketing_bounce_probes (
    id          uuid PRIMARY KEY,
    -- The bounce mailbox it was sent to.
    mailbox_id  uuid NOT NULL REFERENCES sd_mailboxes (id) ON DELETE CASCADE,
    -- <local part>+<token>@<domain>.
    address     text NOT NULL CHECK (length(address) <= 320),
    -- The random token in the address (40 hex digits, like a send's).
    token       text NOT NULL CHECK (token ~ '^[0-9a-f]{40}$'),
    -- The probe's own Message-ID, without angle brackets: found in the
    -- mailbox's mail when it arrives.
    message_id  text NOT NULL UNIQUE CHECK (length(message_id) <= 500),
    sent_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    sent_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX marketing_bounce_probes_sent ON marketing_bounce_probes (sent_at DESC);

-- Instance-wide, like the marketing settings: system scope only.
ALTER TABLE marketing_bounce_probes ENABLE ROW LEVEL SECURITY;
CREATE POLICY marketing_bounce_probes_system ON marketing_bounce_probes FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all())) WITH CHECK ((SELECT huxley_scope_all()));
