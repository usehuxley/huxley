-- Bounce reports matched to the send they're about (sc-337). Each campaign
-- send gets its own Message-ID and, when the mailer keeps the envelope
-- sender (SMTP), a VERP return path: bounces+<token>@domain. A report then
-- counts only if it names a send Huxley made: the token, or the
-- Message-ID in its returned headers.

ALTER TABLE marketing_email_sends
    -- Without angle brackets; random, so it can't be guessed.
    ADD COLUMN message_id        text,
    -- SHA-256 of the random VERP token in the send's return path; none
    -- when the message went out without one (Microsoft Graph, no bounce
    -- mailbox, or sent before this).
    ADD COLUMN bounce_token_hash bytea;

CREATE UNIQUE INDEX marketing_email_sends_message_id
    ON marketing_email_sends (message_id) WHERE message_id IS NOT NULL;
CREATE UNIQUE INDEX marketing_email_sends_bounce_token
    ON marketing_email_sends (bounce_token_hash) WHERE bounce_token_hash IS NOT NULL;

-- How a report was tied to sends: verp, message_id or recent_recipient
-- (the 30-day fallback, for sends without a VERP token); none if it wasn't.
ALTER TABLE marketing_bounce_reports
    ADD COLUMN matched_by text[] NOT NULL DEFAULT '{}';
