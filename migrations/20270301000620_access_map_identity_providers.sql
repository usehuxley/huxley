-- The access map reads identity providers (sc-403, ADR-161): enterprise
-- apps, their grants, owners, credential expiry and sign-in activity from
-- Entra ID, and OAuth tokens and domain-wide delegation from Google
-- Workspace, through the organization's msgraph and googleworkspace
-- connections.

ALTER TABLE grc_access_nodes DROP CONSTRAINT grc_access_nodes_source_check;
ALTER TABLE grc_access_nodes ADD CONSTRAINT grc_access_nodes_source_check
    CHECK (source IN ('manual', 'huxley', 'connection', 'agent_device', 'vendor', 'asset', 'integration', 'device',
                      'entra', 'google_workspace'));

-- For `entra` and `google_workspace` nodes, source_ref is the connection
-- they were read through, and external_id the provider's record in it
-- (`tenant`, `sp:<service principal id>`, `client:<OAuth client id>`,
-- `dwd:<client id>`).
ALTER TABLE grc_access_nodes ADD COLUMN external_id text CHECK (length(external_id) BETWEEN 1 AND 300);
-- What the provider says about it, shown and not scored: app ID,
-- publisher, owners, credentials' names and dates (never their values),
-- consent, sign-in activity.
ALTER TABLE grc_access_nodes ADD COLUMN provider_details jsonb
    CHECK (provider_details IS NULL OR jsonb_typeof(provider_details) = 'object');

DROP INDEX grc_access_nodes_source;
CREATE UNIQUE INDEX grc_access_nodes_source ON grc_access_nodes
    (org_id, source, coalesce(source_ref, '00000000-0000-0000-0000-000000000000'::uuid), coalesce(external_id, ''))
    WHERE source <> 'manual';

-- The connection an identity-provider sync made an imported edge from;
-- NULL for Import From Huxley's own edges. Each sync only removes its own.
ALTER TABLE grc_access_edges ADD COLUMN source_ref uuid;
CREATE INDEX grc_access_edges_source_ref ON grc_access_edges (org_id, source_ref) WHERE imported;
