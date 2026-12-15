-- Development (ADR-131): comments with @mentions, checklist tasks and links
-- between stories. Each row carries its story's org_id for row security.

CREATE TABLE dev_story_comments (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    story_id        uuid NOT NULL REFERENCES dev_stories (id) ON DELETE CASCADE,
    -- A reply: the comment it answers (one level deep).
    parent_id       uuid REFERENCES dev_story_comments (id) ON DELETE CASCADE,
    author_user_id  uuid REFERENCES users (id) ON DELETE SET NULL,
    body            text NOT NULL CHECK (length(btrim(body)) BETWEEN 1 AND 10000),
    mentions        uuid[] NOT NULL DEFAULT '{}',
    created_at      timestamptz NOT NULL DEFAULT now(),
    edited_at       timestamptz
);
CREATE INDEX dev_story_comments_story ON dev_story_comments (story_id, created_at);
ALTER TABLE dev_story_comments ENABLE ROW LEVEL SECURITY;
CREATE POLICY dev_story_comments_all ON dev_story_comments FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

CREATE TABLE dev_story_tasks (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    story_id    uuid NOT NULL REFERENCES dev_stories (id) ON DELETE CASCADE,
    text        text NOT NULL CHECK (length(btrim(text)) BETWEEN 1 AND 500),
    done        boolean NOT NULL DEFAULT false,
    position    integer NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX dev_story_tasks_story ON dev_story_tasks (story_id, position);
ALTER TABLE dev_story_tasks ENABLE ROW LEVEL SECURITY;
CREATE POLICY dev_story_tasks_all ON dev_story_tasks FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

CREATE TYPE dev_link_verb AS ENUM ('blocks', 'relates_to', 'duplicates');

-- "subject <verb> object", e.g. DEV-1 blocks DEV-2. Stored once; each
-- story shows it from its side.
CREATE TABLE dev_story_links (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    subject_id  uuid NOT NULL REFERENCES dev_stories (id) ON DELETE CASCADE,
    verb        dev_link_verb NOT NULL,
    object_id   uuid NOT NULL REFERENCES dev_stories (id) ON DELETE CASCADE,
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    CHECK (subject_id <> object_id),
    UNIQUE (subject_id, verb, object_id)
);
CREATE INDEX dev_story_links_object ON dev_story_links (object_id);
ALTER TABLE dev_story_links ENABLE ROW LEVEL SECURITY;
CREATE POLICY dev_story_links_all ON dev_story_links FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
