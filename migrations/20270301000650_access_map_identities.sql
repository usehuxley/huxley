-- The access map's identity-provider sync reads identities too (sc-415,
-- ADR-161): privileged users, admin roles and the groups holding them,
-- from Entra ID and Google Workspace. Roles and groups are node kinds of
-- their own; users are `identity` nodes. And Google's OAuth tokens are read
-- a slice of users a night for big domains, resuming where the last run
-- stopped.

ALTER TABLE grc_access_nodes DROP CONSTRAINT grc_access_nodes_kind_check;
ALTER TABLE grc_access_nodes ADD CONSTRAINT grc_access_nodes_kind_check
    CHECK (kind IN ('identity', 'app', 'connection', 'agent', 'tenant', 'system', 'data_store', 'role', 'group'));

-- Where a provider connection's read of its users goes on from: Google's
-- listUsers page token for the next run, and when the pass over every
-- user began (token rows read before it are of users gone since, and are
-- dropped when the pass ends). No row, or a NULL cursor: start over.
CREATE TABLE grc_access_provider_cursors (
    connection_id  uuid PRIMARY KEY REFERENCES connections (id) ON DELETE CASCADE,
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    user_cursor    text CHECK (length(user_cursor) <= 2000),
    pass_started   timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_access_provider_cursors_org ON grc_access_provider_cursors (org_id);

-- The OAuth tokens each Google user has granted, as last read: the map's
-- OAuth clients are built from every user's, not only this run's slice.
-- Metadata only: the client, its name and scopes (Google never returns a
-- token's value).
CREATE TABLE grc_access_provider_tokens (
    connection_id  uuid NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    user_key       text NOT NULL CHECK (length(user_key) BETWEEN 1 AND 320),
    client_id      text NOT NULL CHECK (length(client_id) BETWEEN 1 AND 300),
    display_text   text CHECK (length(display_text) <= 200),
    scopes         text[] NOT NULL DEFAULT '{}' CHECK (cardinality(scopes) <= 200),
    native_app     boolean NOT NULL DEFAULT false,
    anonymous      boolean NOT NULL DEFAULT false,
    read_at        timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (connection_id, user_key, client_id)
);
CREATE INDEX grc_access_provider_tokens_org ON grc_access_provider_tokens (org_id);

ALTER TABLE grc_access_provider_cursors ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_access_provider_tokens ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['grc_access_provider_cursors', 'grc_access_provider_tokens'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;
