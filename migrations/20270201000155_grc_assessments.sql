-- Assessments and findings (design doc §8.18, ADR-102): a point-in-time
-- evaluation of a program against one of its framework versions, and the
-- findings it raises, tracked as a plan of action and milestones (POA&M).

CREATE TABLE grc_assessments (
    id             uuid PRIMARY KEY,
    program_id     uuid NOT NULL REFERENCES grc_programs (id) ON DELETE CASCADE,
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    version_id     uuid NOT NULL REFERENCES grc_framework_versions (id) ON DELETE RESTRICT,
    name           text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    kind           text NOT NULL DEFAULT 'self'
                     CHECK (kind IN ('self', 'internal_audit', 'readiness', 'external_audit')),
    status         text NOT NULL DEFAULT 'in_progress' CHECK (status IN ('in_progress', 'completed')),
    -- Who assessed: a user, or (for external audits) a name.
    assessor_id    uuid REFERENCES users (id) ON DELETE SET NULL,
    assessor_name  text CHECK (length(assessor_name) <= 200),
    started_on     date NOT NULL DEFAULT current_date,
    completed_at   timestamptz,
    -- Frozen when it's completed.
    score          integer,
    counts         jsonb,
    created_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_assessments_program ON grc_assessments (program_id, created_at DESC);

CREATE TABLE grc_assessment_results (
    assessment_id   uuid NOT NULL REFERENCES grc_assessments (id) ON DELETE CASCADE,
    org_id          uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    requirement_id  uuid NOT NULL REFERENCES grc_requirements (id) ON DELETE CASCADE,
    result          text CHECK (result IN ('met', 'partially_met', 'not_met', 'not_applicable')),
    -- What the program's controls suggested when the assessment began.
    suggested       text CHECK (suggested IN ('met', 'partially_met', 'not_met', 'not_applicable')),
    notes           text CHECK (length(notes) <= 10000),
    answered_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    answered_at     timestamptz,
    PRIMARY KEY (assessment_id, requirement_id)
);

CREATE TABLE grc_findings (
    id              uuid PRIMARY KEY,
    program_id      uuid NOT NULL REFERENCES grc_programs (id) ON DELETE CASCADE,
    org_id          uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    assessment_id   uuid REFERENCES grc_assessments (id) ON DELETE SET NULL,
    requirement_id  uuid REFERENCES grc_requirements (id) ON DELETE SET NULL,
    control_id      uuid REFERENCES grc_controls (id) ON DELETE SET NULL,
    title           text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 300),
    description     text CHECK (length(description) <= 10000),
    severity        text NOT NULL DEFAULT 'moderate' CHECK (severity IN ('low', 'moderate', 'high', 'critical')),
    status          text NOT NULL DEFAULT 'open'
                      CHECK (status IN ('open', 'in_progress', 'resolved', 'risk_accepted')),
    owner_id        uuid REFERENCES users (id) ON DELETE SET NULL,
    due_on          date,
    -- [{ "title": "…", "dueOn": "YYYY-MM-DD", "done": false }]
    milestones      jsonb NOT NULL DEFAULT '[]',
    ticket_id       uuid REFERENCES sd_tickets (id) ON DELETE SET NULL,
    risk_id         uuid REFERENCES grc_risks (id) ON DELETE SET NULL,
    resolution      text CHECK (length(resolution) <= 4000),
    resolved_at     timestamptz,
    version         integer NOT NULL DEFAULT 1,
    created_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_findings_program ON grc_findings (program_id, status);

ALTER TABLE grc_assessments ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_assessment_results ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_findings ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['grc_assessments', 'grc_assessment_results', 'grc_findings'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;
