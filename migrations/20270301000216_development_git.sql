-- Development (ADR-131): Git linking. A Git source is a GitHub or GitLab
-- webhook (a repository, group or organization) with its own URL token and
-- secret. Deliveries that mention dev-<n> link branches, pull requests and
-- commits to that story.

CREATE TYPE dev_git_provider AS ENUM ('github', 'gitlab');

CREATE TABLE dev_git_sources (
    id                uuid PRIMARY KEY,
    name              text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    provider          dev_git_provider NOT NULL,
    -- In the webhook URL: /hooks/dev/<token>.
    token             text NOT NULL UNIQUE,
    -- The webhook secret, encrypted (purpose dev_git_secret).
    secret_sealed     bytea NOT NULL,
    -- Move a story to done when a linked pull request is merged.
    move_on_merge     boolean NOT NULL DEFAULT true,
    last_delivery_at  timestamptz,
    last_error        text,
    version           integer NOT NULL DEFAULT 1,
    created_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now()
);

CREATE TYPE dev_git_kind AS ENUM ('branch', 'pull_request', 'commit');

CREATE TABLE dev_git_links (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    story_id    uuid NOT NULL REFERENCES dev_stories (id) ON DELETE CASCADE,
    source_id   uuid REFERENCES dev_git_sources (id) ON DELETE SET NULL,
    kind        dev_git_kind NOT NULL,
    -- owner/repo (GitHub) or group/project (GitLab).
    repository  text NOT NULL CHECK (length(repository) <= 300),
    -- The branch name, the pull request's number, or the commit's SHA.
    ref         text NOT NULL CHECK (length(ref) <= 300),
    title       text CHECK (title IS NULL OR length(title) <= 1000),
    url         text CHECK (url IS NULL OR length(url) <= 2000),
    -- Pull requests: open, merged or closed.
    state       text CHECK (state IS NULL OR state IN ('open', 'merged', 'closed')),
    author      text CHECK (author IS NULL OR length(author) <= 200),
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (story_id, kind, repository, ref)
);
CREATE INDEX dev_git_links_story ON dev_git_links (story_id, kind);
ALTER TABLE dev_git_links ENABLE ROW LEVEL SECURITY;
CREATE POLICY dev_git_links_all ON dev_git_links FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
