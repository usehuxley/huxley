-- Secret requests (sc-325, ADR-148 amendment): the reverse of a secret
-- link. Staff send a client a link to a portal page where they type a
-- password or pick a small file; the browser encrypts it to the request's
-- one-time P-256 public key (ECDH, HKDF-SHA256, AES-256-GCM), and the
-- person who asked reveals it, or saves it to the vault, from Huxley.
--
-- The private key is sealed with the organization's data key (purpose
-- secret_request_key, bound to the row); the answer is kept as the browser
-- encrypted it, sealed again (purpose secret_request_payload). Ending a
-- request (no answer in time, closed by hand, saved to the vault, or kept
-- 30 days after it came) deletes both: they're set to NULL, not flagged.
-- Only the SHA-256 of the link's token is kept.

CREATE TABLE secret_requests (
    id                          uuid PRIMARY KEY,
    org_id                      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    token_hash                  bytea NOT NULL UNIQUE CHECK (length(token_hash) = 32),
    -- For staff only: what it's for. Never shown on the request's page.
    label                       text NOT NULL DEFAULT '' CHECK (length(label) <= 200),
    -- Shown to the client: what to send.
    message                     text NOT NULL DEFAULT '' CHECK (length(message) <= 1000),
    allow_file                  boolean NOT NULL DEFAULT false,
    -- Only this contact, signed in to the portal, may answer.
    contact_id                  uuid REFERENCES crm_contacts (id) ON DELETE CASCADE,
    ticket_id                   uuid REFERENCES sd_tickets (id) ON DELETE SET NULL,
    -- The vault item it's for: saving the answer replaces its secret.
    vault_item_id               uuid REFERENCES vault_items (id) ON DELETE SET NULL,
    -- The one-time key pair: the public key (an uncompressed P-256 point)
    -- for the page, the private key sealed until the request ends.
    public_key                  bytea NOT NULL CHECK (length(public_key) = 65),
    private_key_sealed          bytea,
    -- The answer: the browser's ephemeral public key, and the ciphertext
    -- sealed again.
    ephemeral_key               bytea CHECK (length(ephemeral_key) = 65),
    payload_sealed              bytea,
    payload_bytes               integer CHECK (payload_bytes > 0),
    has_file                    boolean NOT NULL DEFAULT false,
    expires_at                  timestamptz NOT NULL,
    received_at                 timestamptz,
    received_ip                 inet,
    received_user_agent         text CHECK (length(received_user_agent) <= 500),
    received_portal_account_id  uuid REFERENCES portal_accounts (id) ON DELETE SET NULL,
    closed_at                   timestamptz,
    closed_reason               text CHECK (closed_reason IN ('time', 'manual', 'saved', 'purged')),
    saved_vault_item_id         uuid REFERENCES vault_items (id) ON DELETE SET NULL,
    created_by                  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at                  timestamptz NOT NULL DEFAULT now(),
    -- An ended request has no key and no answer.
    CHECK ((closed_at IS NULL) = (private_key_sealed IS NOT NULL)),
    CHECK ((closed_at IS NULL) = (closed_reason IS NULL)),
    CHECK ((payload_sealed IS NULL) = (ephemeral_key IS NULL)),
    CHECK (payload_sealed IS NULL OR (received_at IS NOT NULL AND closed_at IS NULL))
);
CREATE INDEX secret_requests_org ON secret_requests (org_id, created_at DESC);
CREATE INDEX secret_requests_creator ON secret_requests (created_by, created_at DESC);
CREATE INDEX secret_requests_ticket ON secret_requests (ticket_id) WHERE ticket_id IS NOT NULL;
CREATE INDEX secret_requests_vault_item ON secret_requests (vault_item_id) WHERE vault_item_id IS NOT NULL;
CREATE INDEX secret_requests_open ON secret_requests (expires_at) WHERE closed_at IS NULL;

ALTER TABLE secret_requests ENABLE ROW LEVEL SECURITY;
CREATE POLICY secret_requests_all ON secret_requests FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
