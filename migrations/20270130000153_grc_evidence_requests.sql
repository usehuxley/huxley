-- Evidence requested from client contacts (design doc §8.18, ADR-100):
-- the MSP asks for evidence of a control, the client uploads it in the
-- portal, and it becomes evidence only once the MSP accepts it.

CREATE TABLE grc_evidence_requests (
    id            uuid PRIMARY KEY,
    program_id    uuid NOT NULL REFERENCES grc_programs (id) ON DELETE CASCADE,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    control_id    uuid NOT NULL REFERENCES grc_controls (id) ON DELETE CASCADE,
    title         text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 300),
    instructions  text CHECK (length(instructions) <= 4000),
    -- Who's asked; any of the company's approvers and admins when null.
    contact_id    uuid REFERENCES crm_contacts (id) ON DELETE SET NULL,
    due_on        date,
    status        text NOT NULL DEFAULT 'open'
                    CHECK (status IN ('open', 'submitted', 'accepted', 'cancelled')),
    requested_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    -- What the client sent (until it's accepted, it isn't evidence).
    response      text CHECK (length(response) <= 10000),
    storage_key   text,
    file_name     text CHECK (length(file_name) <= 255),
    content_type  text CHECK (length(content_type) <= 100),
    size_bytes    bigint,
    submitted_by_contact uuid REFERENCES crm_contacts (id) ON DELETE SET NULL,
    submitted_at  timestamptz,
    -- Staff's answer: back to open with a note, or accepted as evidence.
    review_note   text CHECK (length(review_note) <= 2000),
    evidence_id   uuid REFERENCES grc_evidence (id) ON DELETE SET NULL,
    decided_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    decided_at    timestamptz
);
CREATE INDEX grc_evidence_requests_program ON grc_evidence_requests (program_id, status);
CREATE INDEX grc_evidence_requests_org ON grc_evidence_requests (org_id, status);

ALTER TABLE grc_evidence_requests ENABLE ROW LEVEL SECURITY;
CREATE POLICY grc_evidence_requests_all ON grc_evidence_requests FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

ALTER TABLE file_scans DROP CONSTRAINT file_scans_source_check;
ALTER TABLE file_scans ADD CONSTRAINT file_scans_source_check
    CHECK (source IN ('attachment', 'receipt', 'evidence', 'evidence_request'));
