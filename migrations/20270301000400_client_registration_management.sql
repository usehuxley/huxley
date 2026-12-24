-- Managing the clients Huxley registered for connections (ADR-141, sc-301):
-- where to delete a dynamically registered client again (RFC 7592's
-- registration_client_uri; its registration access token is already
-- sealed with the secrets), and which kind of client a row is: one
-- registered with the provider (`dynamic`), or Huxley's client ID
-- metadata document (`metadata_document`), where `registration_url` and
-- `client_id` are both the document's URL.
ALTER TABLE connection_client_registrations
    ADD COLUMN registration_client_uri text,
    ADD COLUMN kind text NOT NULL DEFAULT 'dynamic'
        CHECK (kind IN ('dynamic', 'metadata_document'));
