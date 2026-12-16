-- Reports (ADR-133): documents designed in Huxley and rendered as PDFs, from
-- analytics queries and records. Two engine item kinds like snippets
-- (ADR-122): reports, and report blocks that reports include. Each has an
-- editable draft (its spec, JSON) and immutable published versions; a
-- library at an organization is shared with the organizations below it.

CREATE TABLE reports (
    id               uuid PRIMARY KEY,
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    key              text NOT NULL CHECK (key ~ '^[a-z][a-z0-9-]{0,63}$'),
    name             text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description      text CHECK (length(description) <= 2000),
    -- The record kind it's the PDF of (from the draft's spec; none: a data report).
    record           text CHECK (record IN ('invoice', 'quote', 'purchase_order', 'business_review', 'ticket')),
    draft            jsonb NOT NULL CHECK (length(draft::text) <= 1048576),
    revision         integer NOT NULL DEFAULT 1,
    current_version  integer,
    archived         boolean NOT NULL DEFAULT false,
    folder_id        uuid REFERENCES folders (id) ON DELETE SET NULL,
    project_id       uuid,
    -- Installed from a built-in pack (kept in its System folder).
    system           boolean NOT NULL DEFAULT false,
    created_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, key),
    CONSTRAINT reports_project_fkey FOREIGN KEY (project_id, org_id)
        REFERENCES engine_projects (id, org_id) ON DELETE SET NULL (project_id)
);
CREATE INDEX reports_folder ON reports (folder_id);
CREATE INDEX reports_project ON reports (project_id) WHERE project_id IS NOT NULL;

CREATE TABLE report_versions (
    report_id   uuid NOT NULL REFERENCES reports (id) ON DELETE CASCADE,
    version     integer NOT NULL CHECK (version > 0),
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    spec        jsonb NOT NULL,
    notes       text CHECK (length(notes) <= 2000),
    pack        jsonb,
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (report_id, version)
);

CREATE TABLE report_blocks (
    id               uuid PRIMARY KEY,
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    key              text NOT NULL CHECK (key ~ '^[a-z][a-z0-9-]{0,63}$'),
    name             text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description      text CHECK (length(description) <= 2000),
    draft            jsonb NOT NULL CHECK (length(draft::text) <= 1048576),
    revision         integer NOT NULL DEFAULT 1,
    current_version  integer,
    archived         boolean NOT NULL DEFAULT false,
    folder_id        uuid REFERENCES folders (id) ON DELETE SET NULL,
    project_id       uuid,
    system           boolean NOT NULL DEFAULT false,
    created_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, key),
    CONSTRAINT report_blocks_project_fkey FOREIGN KEY (project_id, org_id)
        REFERENCES engine_projects (id, org_id) ON DELETE SET NULL (project_id)
);
CREATE INDEX report_blocks_folder ON report_blocks (folder_id);
CREATE INDEX report_blocks_project ON report_blocks (project_id) WHERE project_id IS NOT NULL;

CREATE TABLE report_block_versions (
    block_id    uuid NOT NULL REFERENCES report_blocks (id) ON DELETE CASCADE,
    version     integer NOT NULL CHECK (version > 0),
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    spec        jsonb NOT NULL,
    notes       text CHECK (length(notes) <= 2000),
    pack        jsonb,
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (block_id, version)
);

-- The report a record kind's PDF renders with at an organization (and the
-- organizations below it that set none). None anywhere up the tree: the
-- built-in report.
CREATE TABLE report_defaults (
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    record       text NOT NULL CHECK (record IN ('invoice', 'quote', 'purchase_order', 'business_review', 'ticket')),
    report_id    uuid NOT NULL,
    updated_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, record),
    -- The report is the organization's own or (checked on write) above it.
    FOREIGN KEY (report_id) REFERENCES reports (id) ON DELETE RESTRICT
);
CREATE INDEX report_defaults_report ON report_defaults (report_id);

ALTER TABLE reports ENABLE ROW LEVEL SECURITY;
CREATE POLICY reports_all ON reports FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE report_versions ENABLE ROW LEVEL SECURITY;
CREATE POLICY report_versions_all ON report_versions FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE report_blocks ENABLE ROW LEVEL SECURITY;
CREATE POLICY report_blocks_all ON report_blocks FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE report_block_versions ENABLE ROW LEVEL SECURITY;
CREATE POLICY report_block_versions_all ON report_block_versions FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE report_defaults ENABLE ROW LEVEL SECURITY;
CREATE POLICY report_defaults_all ON report_defaults FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Folders hold reports and report blocks too.
ALTER TABLE folders DROP CONSTRAINT folders_kind_check;
ALTER TABLE folders ADD CONSTRAINT folders_kind_check
    CHECK (kind IN ('workflow', 'form', 'script', 'dataset', 'snippet', 'report', 'report_block'));

-- Tags (entity types `report` and `report_block`), dropped with the item.
CREATE TRIGGER reports_drop_tags AFTER DELETE ON reports
    FOR EACH ROW EXECUTE FUNCTION huxley_drop_entity_tags('report');
CREATE TRIGGER report_blocks_drop_tags AFTER DELETE ON report_blocks
    FOR EACH ROW EXECUTE FUNCTION huxley_drop_entity_tags('report_block');

-- Like the other engine items: technicians and read-only users see and
-- render reports; owners and admins (`*`) manage them.
UPDATE roles SET permissions = permissions || '{report:read}'
 WHERE key IN ('technician', 'read_only') AND is_system;
