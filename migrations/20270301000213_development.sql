-- Development (ADR-131, sc-114): stories, epics and iterations for
-- software teams. States, labels and iterations are instance-wide (they
-- organize the development team); epics and stories belong to an
-- organization: the provider's own for internal work, a client's for work
-- done for them.

CREATE TYPE dev_state_category AS ENUM ('unstarted', 'started', 'done');

CREATE TABLE dev_states (
    id          uuid PRIMARY KEY,
    name        text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 40),
    category    dev_state_category NOT NULL,
    position    integer NOT NULL,
    version     integer NOT NULL DEFAULT 1,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX dev_states_name ON dev_states (lower(name));

INSERT INTO dev_states (id, name, category, position) VALUES
    ('01990000-0000-7000-8000-000000000001', 'Backlog', 'unstarted', 1),
    ('01990000-0000-7000-8000-000000000002', 'Ready', 'unstarted', 2),
    ('01990000-0000-7000-8000-000000000003', 'In Progress', 'started', 3),
    ('01990000-0000-7000-8000-000000000004', 'In Review', 'started', 4),
    ('01990000-0000-7000-8000-000000000005', 'Done', 'done', 5);

CREATE TABLE dev_labels (
    id          uuid PRIMARY KEY,
    name        text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 40),
    -- One of the categorical colours (blue, indigo, violet, …).
    color       text NOT NULL DEFAULT 'slate',
    version     integer NOT NULL DEFAULT 1,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX dev_labels_name ON dev_labels (lower(name));

CREATE TABLE dev_iterations (
    id           uuid PRIMARY KEY,
    name         text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    description  text CHECK (description IS NULL OR length(description) <= 2000),
    starts_on    date NOT NULL,
    ends_on      date NOT NULL CHECK (ends_on >= starts_on),
    version      integer NOT NULL DEFAULT 1,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TYPE dev_epic_state AS ENUM ('todo', 'in_progress', 'done');

CREATE TABLE dev_epics (
    id             uuid PRIMARY KEY,
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name           text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description    text NOT NULL DEFAULT '' CHECK (length(description) <= 100000),
    state          dev_epic_state NOT NULL DEFAULT 'todo',
    owner_user_id  uuid REFERENCES users (id) ON DELETE SET NULL,
    deadline       date,
    version        integer NOT NULL DEFAULT 1,
    created_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX dev_epics_org ON dev_epics (org_id);
ALTER TABLE dev_epics ENABLE ROW LEVEL SECURITY;
CREATE POLICY dev_epics_all ON dev_epics FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

CREATE TYPE dev_story_type AS ENUM ('feature', 'bug', 'chore');

CREATE SEQUENCE dev_story_number START 1;

CREATE TABLE dev_stories (
    id                 uuid PRIMARY KEY,
    org_id             uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    number             bigint NOT NULL UNIQUE DEFAULT nextval('dev_story_number'),
    story_type         dev_story_type NOT NULL DEFAULT 'feature',
    title              text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 300),
    description        text NOT NULL DEFAULT '' CHECK (length(description) <= 100000),
    state_id           uuid NOT NULL REFERENCES dev_states (id),
    epic_id            uuid REFERENCES dev_epics (id) ON DELETE SET NULL,
    iteration_id       uuid REFERENCES dev_iterations (id) ON DELETE SET NULL,
    owner_ids          uuid[] NOT NULL DEFAULT '{}',
    label_ids          uuid[] NOT NULL DEFAULT '{}',
    requester_user_id  uuid REFERENCES users (id) ON DELETE SET NULL,
    estimate           integer CHECK (estimate IS NULL OR estimate BETWEEN 0 AND 1000),
    deadline           date,
    -- Time logged on it is billed (only ever for a client's story).
    billable           boolean NOT NULL DEFAULT false,
    -- Its place in its state's column on the board (lower first).
    position           double precision NOT NULL DEFAULT 0,
    custom_fields      jsonb NOT NULL DEFAULT '{}',
    completed_at       timestamptz,
    archived_at        timestamptz,
    version            integer NOT NULL DEFAULT 1,
    created_by         uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX dev_stories_org ON dev_stories (org_id);
CREATE INDEX dev_stories_state ON dev_stories (state_id, position);
CREATE INDEX dev_stories_epic ON dev_stories (epic_id) WHERE epic_id IS NOT NULL;
CREATE INDEX dev_stories_iteration ON dev_stories (iteration_id) WHERE iteration_id IS NOT NULL;
CREATE INDEX dev_stories_owners ON dev_stories USING gin (owner_ids);
CREATE INDEX dev_stories_labels ON dev_stories USING gin (label_ids);
CREATE INDEX dev_stories_title_trgm ON dev_stories USING gin (title gin_trgm_ops);
ALTER TABLE dev_stories ENABLE ROW LEVEL SECURITY;
CREATE POLICY dev_stories_all ON dev_stories FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Technicians build; read-only users look.
UPDATE roles SET permissions = permissions || '{dev:read,dev:write}'
 WHERE key = 'technician' AND is_system;
UPDATE roles SET permissions = permissions || '{dev:read}'
 WHERE key = 'read_only' AND is_system;
