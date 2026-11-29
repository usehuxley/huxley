-- The client's sign-off of a compliance program's shared responsibility
-- matrix (design doc §8.18, ADR-098): who signed, when, and exactly what
-- the matrix said, so a later change shows it needs signing again.

ALTER TABLE grc_programs ADD COLUMN signoff_requested_at timestamptz;

CREATE TABLE grc_matrix_signoffs (
    id           uuid PRIMARY KEY,
    program_id   uuid NOT NULL REFERENCES grc_programs (id) ON DELETE CASCADE,
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    contact_id   uuid REFERENCES crm_contacts (id) ON DELETE SET NULL,
    account_id   uuid,
    -- The name they typed as their signature.
    signer_name  text NOT NULL CHECK (length(btrim(signer_name)) BETWEEN 1 AND 200),
    -- SHA-256 of the matrix as signed, and the matrix itself.
    digest       text NOT NULL,
    matrix       jsonb NOT NULL,
    ip           text,
    signed_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_matrix_signoffs_program ON grc_matrix_signoffs (program_id, signed_at DESC);

ALTER TABLE grc_matrix_signoffs ENABLE ROW LEVEL SECURITY;
CREATE POLICY grc_matrix_signoffs_all ON grc_matrix_signoffs FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
