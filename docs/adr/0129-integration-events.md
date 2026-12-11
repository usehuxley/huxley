# ADR-129: Integration events: vendor callbacks on a connection's URL

- **Status:** Accepted
- **Date:** 2026-12-10

## Context

Integrations only went one way: workflows called vendors' APIs (ADR-023), and a `poll` trigger asked a list action for what's new at an interval. Vendors that can call back (an RMM saying a device went offline, ConnectWise Manage saying a ticket changed, Microsoft Graph saying a user was updated) needed a plain `webhook` trigger per workflow. Each workflow author then set up verification by hand, every workflow had its own URL to register with the vendor, and the run's organization was the workflow's, not the client's whose tenant sent the event (sc-69).

The product owner decided (sc-69): start with ConnectWise Manage and Microsoft Graph; register with the vendor automatically; events always go through workflows, never straight into datasets; and ship the event inbox in the first version.

## Decision

**Declarations on the integration.** An integration declares its events in its overlay (`events`) or in its spec (`x-huxley-events`; the overlay's wins), so packs ship them and admins can add them to imported integrations. The Rust types are in `huxley_integrations::events`; the JSON Schema is generated from them (`schemas/integration-events/v1.json`). A declaration says:
- **how to verify** a callback: an HMAC of the raw body (algorithm, header, prefix, optional signed timestamp, and `hashKey` for keys that are the secret's SHA-256), a shared secret in a header, or a secret echoed in every event (`client_state`). The secret is generated per connection, a connection secret field, or fetched from a URL the callback names (`keyUrl`, restricted to `https` on the connection's host or listed hosts);
- an optional **handshake** (a query parameter echoed as `text/plain`);
- where the **batch**, each event's **type** and its **dedupe id** are: dotted paths into `{ body, headers, query, item }` or expressions; and the known types;
- optionally, the **subscription**: which actions subscribe, renew and unsubscribe, with mappings for what to send and where the vendor's id and expiry are in the answers.

**One URL per connection**, `/hooks/c/<connection id>/<token>`, under the existing `/hooks/*` routing (Caddy, Helm, Terraform already send it to the API). The token is 192 random bits, made with the generated secret the first time either is needed. A callback is rate-limited per connection (600 a minute, through the shared `rate_limit_hits` table), answered if it's a handshake, verified, split, deduplicated per connection on the declared id, recorded in the **event inbox** (`integration_events`) and answered `202` at once. Refused callbacks are recorded without their payload. The org of every event is the connection's.

**Dispatch through workers.** Any number of workers poll the inbox for pending events (`FOR UPDATE SKIP LOCKED`, one event per transaction), the way domain events are dispatched. An event starts a run of each published workflow with a matching, switched-on `integration_event` trigger in the connection's organization or an ancestor, **in the connection's organization**. Only events after the trigger was first published count. The trigger is `{ integration, event (one, a list, prefix.* or *), connection?, filter? }`; `event` in the filter (and `trigger` in the run) holds `type`, `payload`, `connection`, `integration`, `id` and `received_at`. Workflows that need inputs are skipped, as for polls.

**Replay** dispatches a recorded event again, to the triggers that match now (including ones published since). It needs **`workflow:run`** in the connection's organization, not `integration:manage`: it starts runs there, which is exactly what `workflow:run` grants, while `integration:manage` is about defining APIs and would let integration admins start any workflow. Viewing the inbox needs `connection:read`. Seeing the generated secret needs `connection:manage` and is audited.

**Automatic subscriptions.** For integrations that declare a subscription, a scheduler task keeps the vendor subscriptions the published triggers need (`integration_subscriptions`): one per connection, or one per distinct set of type parameters (`per: type`). It subscribes when a workflow with a matching trigger is published or switched on, unsubscribes when the last one is unpublished, switched off or archived, renews before expiry (Graph's subscriptions last days), and renews or subscribes again on declared lifecycle events (Graph's `reauthorizationRequired`, `subscriptionRemoved`). Failures are kept on the row with a backoff and shown on the connection's page. The task never returns before shutdown. Without a subscription, the connection's page shows the URL and secret to paste into the vendor.

**Retention** follows run retention: the sweep removes events (and their spilled payloads) older than the run retention.

The plain `webhook` trigger is unchanged.

## Consequences

- A migration adds `connections.events_token` and `events_secret_sealed`, `integration_events` and `integration_subscriptions`, with row-level security by organization.
- The API process's engine now takes the configured engine settings (egress, payload spill), since it fetches signing keys and spills large payloads.
- ConnectWise Manage callbacks carry no unique delivery id, so they can't be deduplicated; its declaration leaves `dedupe` out. Microsoft Graph notifications have an `id`.
- Per-organization connections (a shared partner connection resolving a tenant per client) receive events as the connection's own organization; one URL can't tell the clients apart. Per-client connections work.
- Deleting a connection deletes its inbox and subscription rows without calling the vendor; Graph subscriptions then expire on their own.
- Huxley's packs need to declare events: the Microsoft Graph pack needs the `/subscriptions` operations and an overlay `events` block, and a ConnectWise Manage pack is needed (see docs/pack-authoring.md for both).
