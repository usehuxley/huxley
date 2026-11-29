-- Compliance programs (design doc §8.18, ADR-097): an organization's
-- compliance against chosen framework versions. Which requirements apply,
-- and how each control in scope is implemented, by whom, and whose
-- responsibility it is (the shared responsibility matrix).

CREATE TABLE grc_programs (
    id           uuid PRIMARY KEY,
    -- A client (the vCISO service) or the MSP itself.
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name         text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description  text CHECK (length(description) <= 4000),
    -- The systems, sites and data it covers.
    scope        text CHECK (length(scope) <= 4000),
    owner_id     uuid REFERENCES users (id) ON DELETE SET NULL,
    status       text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'archived')),
    version      integer NOT NULL DEFAULT 1,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_programs_org ON grc_programs (org_id);

-- The framework versions in scope. A version programs use can't be
-- removed (the framework can't be deleted).
CREATE TABLE grc_program_frameworks (
    program_id  uuid NOT NULL REFERENCES grc_programs (id) ON DELETE CASCADE,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    version_id  uuid NOT NULL REFERENCES grc_framework_versions (id) ON DELETE RESTRICT,
    -- A baseline or level: requirements outside it don't apply unless
    -- marked otherwise.
    profile_id  uuid REFERENCES grc_profiles (id) ON DELETE SET NULL,
    added_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (program_id, version_id)
);

-- Applicability decisions that differ from the default (in the profile,
-- or every requirement when there's no profile).
CREATE TABLE grc_applicability (
    program_id      uuid NOT NULL REFERENCES grc_programs (id) ON DELETE CASCADE,
    org_id          uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    requirement_id  uuid NOT NULL REFERENCES grc_requirements (id) ON DELETE CASCADE,
    applicable      boolean NOT NULL,
    justification   text CHECK (length(justification) <= 2000),
    decided_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    decided_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (program_id, requirement_id)
);

-- How a control is implemented in a program. A control in scope with no
-- row hasn't been started.
CREATE TABLE grc_control_implementations (
    program_id      uuid NOT NULL REFERENCES grc_programs (id) ON DELETE CASCADE,
    org_id          uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    control_id      uuid NOT NULL REFERENCES grc_controls (id) ON DELETE RESTRICT,
    status          text NOT NULL DEFAULT 'not_started'
                      CHECK (status IN ('not_started', 'planned', 'partial', 'implemented', 'not_applicable')),
    responsibility  text NOT NULL DEFAULT 'msp'
                      CHECK (responsibility IN ('msp', 'client', 'shared', 'third_party')),
    -- Who, when the responsibility is a third party's.
    third_party     text CHECK (length(third_party) <= 200),
    owner_id        uuid REFERENCES users (id) ON DELETE SET NULL,
    notes           text CHECK (length(notes) <= 10000),
    target_date     date,
    version         integer NOT NULL DEFAULT 1,
    updated_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (program_id, control_id)
);
CREATE INDEX grc_control_implementations_control ON grc_control_implementations (control_id);

ALTER TABLE grc_programs ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_program_frameworks ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_applicability ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_control_implementations ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['grc_programs', 'grc_program_frameworks', 'grc_applicability', 'grc_control_implementations'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;

-- Technicians record implementation and evidence; read-only users see it.
UPDATE roles SET permissions = permissions || '{grc:assess}'
 WHERE key = 'technician' AND is_system;
