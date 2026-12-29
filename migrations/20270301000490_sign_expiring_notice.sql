-- When `envelope.expiring` was raised for the envelope: once, three days
-- before a sent envelope expires (sc-333).
ALTER TABLE sign_envelopes ADD COLUMN expiring_notified_at timestamptz;
