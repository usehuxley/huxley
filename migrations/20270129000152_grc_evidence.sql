-- Compliance evidence and automated control tests (design doc §8.18,
-- ADR-099).
--
-- Evidence is kept against a control in a program: a file, a link, a
-- note, or a test result. It isn't edited once collected; newer evidence
-- supersedes it. Each piece can be valid until a date.
--
-- A control test is a workflow that checks a control (on its own
-- schedule) and records the result with `core.grc.record_test`.

CREATE TABLE grc_control_tests (
    id             uuid PRIMARY KEY,
    program_id     uuid NOT NULL REFERENCES grc_programs (id) ON DELETE CASCADE,
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    control_id     uuid NOT NULL REFERENCES grc_controls (id) ON DELETE CASCADE,
    name           text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description    text CHECK (length(description) <= 4000),
    -- The workflow that runs the check.
    workflow_id    uuid REFERENCES workflows (id) ON DELETE SET NULL,
    -- How long a passing result counts as evidence.
    validity_days  integer NOT NULL DEFAULT 30 CHECK (validity_days BETWEEN 1 AND 730),
    active         boolean NOT NULL DEFAULT true,
    last_result    text CHECK (last_result IN ('pass', 'fail')),
    last_run_at    timestamptz,
    created_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_control_tests_program ON grc_control_tests (program_id, control_id);

CREATE TABLE grc_evidence (
    id                  uuid PRIMARY KEY,
    program_id          uuid NOT NULL REFERENCES grc_programs (id) ON DELETE CASCADE,
    org_id              uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    control_id          uuid NOT NULL REFERENCES grc_controls (id) ON DELETE CASCADE,
    kind                text NOT NULL CHECK (kind IN ('file', 'link', 'note', 'test')),
    title               text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 300),
    body                text CHECK (length(body) <= 20000),
    url                 text CHECK (length(url) <= 2000),
    storage_key         text,
    file_name           text CHECK (length(file_name) <= 255),
    content_type        text CHECK (length(content_type) <= 100),
    size_bytes          bigint,
    -- A test result: whether it passed, and the data behind it.
    test_id             uuid REFERENCES grc_control_tests (id) ON DELETE SET NULL,
    passed              boolean,
    data                jsonb,
    -- Who or what collected it.
    source              text NOT NULL DEFAULT 'staff' CHECK (source IN ('staff', 'portal', 'workflow')),
    collected_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    collected_at        timestamptz NOT NULL DEFAULT now(),
    valid_until         date,
    superseded_by       uuid REFERENCES grc_evidence (id) ON DELETE SET NULL,
    expiry_notified_at  timestamptz,
    CHECK (kind <> 'link' OR url IS NOT NULL),
    CHECK (kind <> 'file' OR storage_key IS NOT NULL),
    CHECK (kind <> 'test' OR passed IS NOT NULL)
);
CREATE INDEX grc_evidence_control ON grc_evidence (program_id, control_id, collected_at DESC);
CREATE INDEX grc_evidence_expiring ON grc_evidence (valid_until)
    WHERE superseded_by IS NULL AND expiry_notified_at IS NULL AND valid_until IS NOT NULL;

ALTER TABLE grc_control_tests ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_evidence ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['grc_control_tests', 'grc_evidence'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;

-- Evidence files are scanned like other uploads (ADR-094).
ALTER TABLE file_scans DROP CONSTRAINT file_scans_source_check;
ALTER TABLE file_scans ADD CONSTRAINT file_scans_source_check
    CHECK (source IN ('attachment', 'receipt', 'evidence'));
