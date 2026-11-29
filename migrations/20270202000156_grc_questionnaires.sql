-- Questionnaires (design doc §8.18, ADR-103): cyber-insurance
-- applications and customer or vendor security questionnaires an
-- organization has to answer, pre-filled from its compliance program.

CREATE TABLE grc_questionnaires (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- Answers are suggested from this program's controls and evidence.
    program_id  uuid REFERENCES grc_programs (id) ON DELETE SET NULL,
    name        text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    -- Who's asking: an insurer, a customer.
    requester   text CHECK (length(requester) <= 200),
    due_on      date,
    status      text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'submitted')),
    submitted_at timestamptz,
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_questionnaires_org ON grc_questionnaires (org_id, created_at DESC);

CREATE TABLE grc_questionnaire_items (
    id                uuid PRIMARY KEY,
    questionnaire_id  uuid NOT NULL REFERENCES grc_questionnaires (id) ON DELETE CASCADE,
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    position          integer NOT NULL,
    section           text CHECK (length(section) <= 200),
    question          text NOT NULL CHECK (length(btrim(question)) BETWEEN 1 AND 4000),
    answer            text CHECK (length(answer) <= 10000),
    -- The controls the answer rests on.
    control_ids       uuid[] NOT NULL DEFAULT '{}',
    -- A suggestion from the controls, until someone answers.
    suggested         text CHECK (length(suggested) <= 10000),
    status            text NOT NULL DEFAULT 'unanswered' CHECK (status IN ('unanswered', 'suggested', 'answered')),
    answered_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    answered_at       timestamptz,
    UNIQUE (questionnaire_id, position)
);

ALTER TABLE grc_questionnaires ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_questionnaire_items ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['grc_questionnaires', 'grc_questionnaire_items'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;
