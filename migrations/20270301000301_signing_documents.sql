-- Signing Huxley's own documents (ADR-136, slice 4).
--
-- Quotes: clients can be asked to accept a quote by signing it (a PDF of
-- the quote with a signature page) instead of the drawn signature of
-- ADR-065. The acceptance then points at the envelope.

ALTER TABLE sign_settings
    ADD COLUMN quote_signature boolean NOT NULL DEFAULT false;

ALTER TABLE sales_quote_signatures
    ADD COLUMN envelope_id uuid REFERENCES sign_envelopes (id) ON DELETE SET NULL;

