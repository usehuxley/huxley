-- Git sync (ADR-116): an organization's published items are committed to a
-- GitHub or GitLab repository. Each connection remembers what it wrote, so
-- it only commits what changed and only touches files it wrote.

CREATE TABLE git_connections (
    id               uuid PRIMARY KEY,
    -- One per organization; it covers items owned there.
    org_id           uuid NOT NULL UNIQUE REFERENCES organizations (id) ON DELETE CASCADE,
    provider         text NOT NULL CHECK (provider IN ('github', 'gitlab')),
    -- The provider's API address: https://api.github.com, a GitHub
    -- Enterprise Server's /api/v3, https://gitlab.com or a self-managed one.
    api_url          text NOT NULL CHECK (api_url ~ '^https?://'),
    -- owner/name (GitHub) or the project's full path (GitLab).
    repository       text NOT NULL CHECK (length(repository) BETWEEN 3 AND 300),
    branch           text NOT NULL CHECK (length(branch) BETWEEN 1 AND 200),
    -- Where in the repository the files go ('' for the top).
    folder           text NOT NULL DEFAULT '' CHECK (length(folder) <= 200),
    -- direct: commit to the branch; pull_request: commit to huxley/sync and
    -- keep a pull/merge request open into the branch.
    mode             text NOT NULL DEFAULT 'direct' CHECK (mode IN ('direct', 'pull_request')),
    include_system   boolean NOT NULL DEFAULT false,
    -- The access token, encrypted (bound to the connection's id).
    token_sealed     bytea NOT NULL,
    enabled          boolean NOT NULL DEFAULT true,
    -- Rewrite every item on the next pass (Sync everything).
    resync           boolean NOT NULL DEFAULT true,
    -- The open pull/merge request, in pull_request mode.
    change_url       text,
    last_commit_url  text,
    last_synced_at   timestamptz,
    failures         integer NOT NULL DEFAULT 0,
    last_error       text,
    next_attempt_at  timestamptz NOT NULL DEFAULT now(),
    created_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now()
);

-- The file each item was last written to, and the version written.
CREATE TABLE git_sync_files (
    connection_id  uuid NOT NULL REFERENCES git_connections (id) ON DELETE CASCADE,
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    kind           text NOT NULL,
    item_id        uuid NOT NULL,
    key            text NOT NULL,
    path           text NOT NULL,
    -- What was written: a version number, or a change time for kinds that
    -- aren't versioned.
    marker         text NOT NULL,
    synced_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (connection_id, kind, item_id)
);

-- Each commit made, or attempt that failed.
CREATE TABLE git_sync_log (
    id             uuid PRIMARY KEY,
    connection_id  uuid NOT NULL REFERENCES git_connections (id) ON DELETE CASCADE,
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    at             timestamptz NOT NULL DEFAULT now(),
    -- [{ kind, key, path, action: added|changed|moved|removed, version }]
    changes        jsonb NOT NULL DEFAULT '[]',
    commit_sha     text,
    commit_url     text,
    change_url     text,
    error          text
);
CREATE INDEX git_sync_log_recent ON git_sync_log (connection_id, at DESC);

ALTER TABLE git_connections ENABLE ROW LEVEL SECURITY;
CREATE POLICY git_connections_all ON git_connections FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE git_sync_files ENABLE ROW LEVEL SECURITY;
CREATE POLICY git_sync_files_all ON git_sync_files FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE git_sync_log ENABLE ROW LEVEL SECURITY;
CREATE POLICY git_sync_log_all ON git_sync_log FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
