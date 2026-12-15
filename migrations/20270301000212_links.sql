-- Links (sc-113): bookmarks to the tools people use, shown under Home.
-- Each belongs to an organization (seen there and below, with link:read);
-- audience_teams narrows who sees it (empty: everyone who can).

CREATE TABLE links (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name            text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    description     text CHECK (description IS NULL OR length(description) <= 500),
    category        text CHECK (category IS NULL OR length(btrim(category)) BETWEEN 1 AND 50),
    url             text NOT NULL CHECK (length(url) <= 2000),
    -- A data: URL (PNG, JPEG, WebP or SVG), checked by the API.
    logo            text CHECK (logo IS NULL OR length(logo) <= 280000),
    audience_teams  uuid[] NOT NULL DEFAULT '{}',
    version         integer NOT NULL DEFAULT 1,
    created_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX links_org ON links (org_id);
ALTER TABLE links ENABLE ROW LEVEL SECURITY;
CREATE POLICY links_all ON links FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Technicians and read-only users see links.
UPDATE roles SET permissions = permissions || '{link:read}'
 WHERE key IN ('technician', 'read_only') AND is_system;
