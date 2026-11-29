-- Governance, risk and compliance (design doc §8.18, ADR-096), part 1:
-- frameworks and the control set.
--
-- A framework (NIST CSF, SP 800-53, HIPAA…) has versions; a version's
-- requirements never change once imported. The control set is what the
-- MSP does, instance-wide, each control mapped to requirements in any
-- number of framework versions.

CREATE TABLE grc_frameworks (
    id           uuid PRIMARY KEY,
    key          text NOT NULL UNIQUE CHECK (key ~ '^[a-z0-9][a-z0-9-]{0,62}[a-z0-9]$'),
    name         text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    publisher    text CHECK (length(publisher) <= 200),
    description  text CHECK (length(description) <= 4000),
    url          text CHECK (length(url) <= 2000),
    licence      text CHECK (length(licence) <= 1000),
    builtin      boolean NOT NULL DEFAULT false,
    created_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE grc_framework_versions (
    id                 uuid PRIMARY KEY,
    framework_id       uuid NOT NULL REFERENCES grc_frameworks (id) ON DELETE CASCADE,
    version            text NOT NULL CHECK (length(btrim(version)) BETWEEN 1 AND 40),
    -- The one new programs use; older ones stay for the programs on them.
    current            boolean NOT NULL DEFAULT false,
    source             text NOT NULL CHECK (source IN ('builtin', 'import', 'pack')),
    -- SHA-256 of the requirements as imported, so a repeat import is a no-op.
    digest             text NOT NULL,
    requirement_count  integer NOT NULL DEFAULT 0,
    imported_at        timestamptz NOT NULL DEFAULT now(),
    imported_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    UNIQUE (framework_id, version)
);
CREATE UNIQUE INDEX grc_framework_versions_current
    ON grc_framework_versions (framework_id) WHERE current;

CREATE TABLE grc_requirements (
    id          uuid PRIMARY KEY,
    version_id  uuid NOT NULL REFERENCES grc_framework_versions (id) ON DELETE CASCADE,
    parent_id   uuid REFERENCES grc_requirements (id) ON DELETE CASCADE,
    ref         text NOT NULL CHECK (length(ref) BETWEEN 1 AND 100),
    title       text CHECK (length(title) <= 500),
    kind        text CHECK (length(kind) <= 100),
    statement   text CHECK (length(statement) <= 20000),
    guidance    text CHECK (length(guidance) <= 50000),
    -- Something to implement and assess, not a heading.
    assessable  boolean NOT NULL DEFAULT true,
    depth       smallint NOT NULL DEFAULT 0,
    -- Document order.
    position    integer NOT NULL,
    UNIQUE (version_id, ref),
    UNIQUE (version_id, position)
);
CREATE INDEX grc_requirements_parent ON grc_requirements (parent_id) WHERE parent_id IS NOT NULL;

-- Baselines, levels, tiers: named selections of a version's requirements.
CREATE TABLE grc_profiles (
    id           uuid PRIMARY KEY,
    version_id   uuid NOT NULL REFERENCES grc_framework_versions (id) ON DELETE CASCADE,
    key          text NOT NULL,
    name         text NOT NULL,
    description  text,
    UNIQUE (version_id, key)
);
CREATE TABLE grc_profile_requirements (
    profile_id      uuid NOT NULL REFERENCES grc_profiles (id) ON DELETE CASCADE,
    requirement_id  uuid NOT NULL REFERENCES grc_requirements (id) ON DELETE CASCADE,
    PRIMARY KEY (profile_id, requirement_id)
);

CREATE TABLE grc_controls (
    id           uuid PRIMARY KEY,
    -- The MSP's own identifier, e.g. IAM-01.
    ref          text NOT NULL CHECK (length(btrim(ref)) BETWEEN 1 AND 40),
    name         text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description  text CHECK (length(description) <= 10000),
    category     text CHECK (length(category) <= 100),
    active       boolean NOT NULL DEFAULT true,
    version      integer NOT NULL DEFAULT 1,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX grc_controls_ref ON grc_controls (lower(ref));

CREATE TABLE grc_control_mappings (
    control_id      uuid NOT NULL REFERENCES grc_controls (id) ON DELETE CASCADE,
    requirement_id  uuid NOT NULL REFERENCES grc_requirements (id) ON DELETE CASCADE,
    created_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (control_id, requirement_id)
);
CREATE INDEX grc_control_mappings_requirement ON grc_control_mappings (requirement_id);

-- Technicians and read-only users can see the compliance work; owners
-- already hold everything.
UPDATE roles SET permissions = permissions || '{grc:read}'
 WHERE key IN ('technician', 'read_only') AND is_system;
