-- Integration events (ADR-129): callbacks from an integration's vendor,
-- received on a connection's own URL (/hooks/c/<connection id>/<token>),
-- verified, kept in an inbox and dispatched to workflows with an
-- `integration_event` trigger; and the vendor subscriptions Huxley keeps
-- for them.

-- The token in the connection's inbound URL, and the verification secret
-- Huxley generated for it (encrypted with the org's data key). Both are
-- made the first time they're needed.
ALTER TABLE connections
    ADD COLUMN events_token text UNIQUE,
    ADD COLUMN events_secret_sealed bytea;

CREATE TYPE integration_event_status AS ENUM ('pending', 'dispatched', 'rejected');

-- The event inbox. Rows belong to the connection's organization, which is
-- also where the runs they start happen. Kept as long as runs are.
CREATE TABLE integration_events (
    id               uuid PRIMARY KEY,
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    connection_id    uuid NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    integration_key  text NOT NULL,
    -- NULL when the declaration's type path found nothing.
    event_type       text,
    -- The event, or a spill marker with the object's key in payload_ref.
    -- NULL for refused requests: what failed verification isn't kept.
    payload          jsonb,
    payload_ref      text,
    -- Request headers, with credentials redacted.
    headers          jsonb NOT NULL DEFAULT '{}',
    received_at      timestamptz NOT NULL DEFAULT now(),
    verified         boolean NOT NULL,
    -- How it was verified (hmac, header, client_state), or why it wasn't.
    verification     text NOT NULL,
    dedupe_key       text,
    status           integration_event_status NOT NULL,
    dispatched_at    timestamptz,
    -- Runs it started, replays included (runs are partitioned: no FK).
    run_ids          uuid[] NOT NULL DEFAULT '{}',
    replays          integer NOT NULL DEFAULT 0,
    -- Why dispatching failed, if it did.
    last_error       text,
    UNIQUE (connection_id, dedupe_key)
);

CREATE INDEX integration_events_connection ON integration_events (connection_id, received_at DESC);
CREATE INDEX integration_events_received ON integration_events (received_at);
CREATE INDEX integration_events_pending ON integration_events (received_at) WHERE status = 'pending';

ALTER TABLE integration_events ENABLE ROW LEVEL SECURITY;
CREATE POLICY integration_events_all ON integration_events FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Vendor subscriptions Huxley made for a connection's events: one per
-- connection, or one per event type (`scope` is then the type).
CREATE TABLE integration_subscriptions (
    id               uuid PRIMARY KEY,
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    connection_id    uuid NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    scope            text NOT NULL DEFAULT '',
    event_types      text[] NOT NULL DEFAULT '{}',
    vendor_id        text,
    expires_at       timestamptz,
    -- pending: to subscribe; active; error: the last call failed (retried
    -- later); removing: to unsubscribe, then the row goes.
    status           text NOT NULL DEFAULT 'pending'
                     CHECK (status IN ('pending', 'active', 'error', 'removing')),
    last_error       text,
    attempts         integer NOT NULL DEFAULT 0,
    -- When the keeper next looks at it (subscribe, retry or renew).
    next_check_at    timestamptz NOT NULL DEFAULT now(),
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (connection_id, scope)
);

CREATE INDEX integration_subscriptions_due ON integration_subscriptions (next_check_at);

ALTER TABLE integration_subscriptions ENABLE ROW LEVEL SECURITY;
CREATE POLICY integration_subscriptions_all ON integration_subscriptions FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
