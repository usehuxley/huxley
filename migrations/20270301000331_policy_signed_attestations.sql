-- A policy signed as a document (ADR-136) records the signers' attestations:
-- how each was given, and the envelope that holds the signed copy.

ALTER TABLE grc_policy_attestations
    ADD COLUMN attested_via text CHECK (attested_via IN ('read', 'signature')),
    ADD COLUMN envelope_id  uuid REFERENCES sign_envelopes (id) ON DELETE SET NULL;
UPDATE grc_policy_attestations SET attested_via = 'read' WHERE attested_at IS NOT NULL;
CREATE INDEX grc_policy_attestations_envelope ON grc_policy_attestations (envelope_id)
    WHERE envelope_id IS NOT NULL;
