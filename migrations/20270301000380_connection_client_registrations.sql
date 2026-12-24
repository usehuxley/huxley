-- OAuth clients Huxley registered for itself with a provider (dynamic
-- client registration, RFC 7591; ADR-141): one per connection, used when
-- the connection has no client ID of its own. Each connection registers
-- its own client, so no client is shared between connections or
-- organizations. The secret parts are sealed with the organization's key.
CREATE TABLE connection_client_registrations (
    connection_id     uuid PRIMARY KEY REFERENCES connections (id) ON DELETE CASCADE,
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- Where it was registered, and the redirect URI registered: a change
    -- of either means registering again.
    registration_url  text NOT NULL,
    redirect_uri      text NOT NULL,
    client_id         text NOT NULL,
    -- {client_secret, registration_access_token} as sealed JSON; none for
    -- a public client.
    secrets_sealed    bytea,
    -- When the provider said the secret stops working (client_secret_expires_at).
    expires_at        timestamptz,
    registered_at     timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE connection_client_registrations ENABLE ROW LEVEL SECURITY;
CREATE POLICY connection_client_registrations_all ON connection_client_registrations FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
