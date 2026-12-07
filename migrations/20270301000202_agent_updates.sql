-- Agent updates (design §6.10.6): each provider's rollout settings, and
-- when each release was first offered. The gateway serves the release
-- repository (TUF) from a directory; devices check every signature
-- themselves, so these only decide which version a device should move to.
CREATE TABLE agent_update_settings (
    org_id          uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    -- Stay on this version (devices never downgrade to reach it).
    pinned_version  text CHECK (pinned_version ~ '^[0-9]+\.[0-9]+\.[0-9]+$'),
    -- The share of devices that get a new version first.
    canary_percent  integer NOT NULL DEFAULT 10 CHECK (canary_percent BETWEEN 0 AND 100),
    -- How long everyone else waits after a version first appears.
    delay_hours     integer NOT NULL DEFAULT 24 CHECK (delay_hours BETWEEN 0 AND 720),
    paused          boolean NOT NULL DEFAULT false,
    updated_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE agent_update_releases (
    version        text NOT NULL,
    platform       text NOT NULL,
    first_seen_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (version, platform)
);

ALTER TABLE agent_update_settings ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_update_settings_scope ON agent_update_settings FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
GRANT SELECT ON agent_update_settings TO huxley_agent_gateway;
CREATE POLICY agent_update_settings_gateway ON agent_update_settings FOR SELECT TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Not per organization: the same releases for everyone.
GRANT SELECT, INSERT ON agent_update_releases TO huxley_agent_gateway;
