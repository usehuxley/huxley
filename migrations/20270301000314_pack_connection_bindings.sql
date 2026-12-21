-- Packs declare the connections their workflows need (sc-196): a workflow
-- names one by an alias, and each install binds the alias to one of the
-- organization's connections to the integration. Runs resolve the alias
-- through the binding, so a connection's key no longer has to match what
-- the pack's workflows say. Bindings belong to the install, never to the
-- pack: exporting or syncing to git leaves them out.
CREATE TABLE pack_connection_bindings (
    install_id       uuid NOT NULL REFERENCES pack_installs (id) ON DELETE CASCADE,
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    alias            text NOT NULL CHECK (alias ~ '^[a-z][a-z0-9-]{0,63}$'),
    integration_key  text NOT NULL,
    description      text NOT NULL DEFAULT '',
    -- NULL until one is chosen; runs then use the only usable connection
    -- to the integration, if there's exactly one.
    connection_id    uuid REFERENCES connections (id) ON DELETE SET NULL,
    updated_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at       timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (install_id, alias)
);

CREATE INDEX pack_connection_bindings_org ON pack_connection_bindings (org_id);
CREATE INDEX pack_connection_bindings_connection ON pack_connection_bindings (connection_id)
    WHERE connection_id IS NOT NULL;

ALTER TABLE pack_connection_bindings ENABLE ROW LEVEL SECURITY;
CREATE POLICY pack_connection_bindings_all ON pack_connection_bindings FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Huxley's own packs that named their connection by key before they
-- declared it: their installs keep working, bound to the connection whose
-- key matched (the install's organization's own, else the nearest shared
-- one above), or left to the only usable one.
INSERT INTO pack_connection_bindings (install_id, org_id, alias, integration_key, connection_id)
SELECT pi.id, pi.org_id, known.alias, known.integration,
       (SELECT c.id FROM connections c
          JOIN integrations i ON i.id = c.integration_id
          JOIN organizations o ON o.id = c.org_id
         WHERE i.key = known.integration AND c.key = known.alias
           AND (c.org_id = pi.org_id OR (c.shared AND
                o.path @> (SELECT path FROM organizations WHERE id = pi.org_id)))
         ORDER BY nlevel(o.path) DESC LIMIT 1)
  FROM pack_installs pi
  JOIN (VALUES ('huxley/quickbooks', 'quickbooks', 'quickbooks'),
               ('huxley/xero', 'xero', 'xero'),
               ('huxley/cwautomate', 'automate', 'cwautomate'),
               ('huxley/immybot', 'immybot', 'immybot'))
       AS known (pack_key, alias, integration) ON known.pack_key = pi.pack_key
ON CONFLICT DO NOTHING;
