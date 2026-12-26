# ADR-141: MCP servers: OAuth discovery and client registration, reused sessions, resources and prompts

- **Status:** Accepted
- **Date:** 2026-12-24
- **Extends:** [ADR-137](0137-mcp-call-step.md)

## Context

ADR-137 added MCP servers as integrations and the `mcp.call` step, and left these follow-ups (sc-273):

1. OAuth endpoints had to be typed in, and a client registered with the vendor by hand, although MCP servers publish where they sign in (RFC 9728 protected resource metadata) and most authorization servers let clients register themselves (RFC 7591).
2. Each call was a session of its own: `initialize`, `notifications/initialized`, the call, `DELETE`. Four round trips for one tool call.
3. Only tools could be used. MCP servers also offer **resources** (documents read by URI) and **prompts** (message templates).
4. The workflow editor's expression autocomplete knew nothing of a tool's result, though tools may describe it (`outputSchema`).

## Decision

### Finding how a server signs in (RFC 9728, RFC 8414)

**Find Sign-In Settings** in Add MCP Server (`POST /api/v1/integrations/mcp/discover`, `integration:manage` where the server would go) asks the server:

1. A `POST` of `initialize` without credentials. A `401`'s `WWW-Authenticate: Bearer` may name `resource_metadata` and `scope`.
2. The protected resource metadata: the URL from the 401, else `/.well-known/oauth-protected-resource/<path>`, else `/.well-known/oauth-protected-resource` at the origin.
3. The first authorization server it names: `/.well-known/oauth-authorization-server/<path>`, then the OpenID Connect discovery URLs (both forms for an issuer with a path).
4. Servers without protected resource metadata (MCP 2025-03-26): the endpoint's origin is taken as the authorization server, with a note saying so.

What's found fills the form: authorization URL, token URL, scopes (the 401's `scope`, else the resource's `scopes_supported`) and the registration URL. People can still change them; nothing is saved until **Add MCP Server**.

**Checks.** Metadata from the network isn't trusted as it comes:

- The protected resource metadata's `resource` must be the server's URL, or above it on the same origin (a server may describe its whole origin). Otherwise discovery fails: metadata about another resource could send sign-ins elsewhere.
- The authorization server's `issuer` must be the one the resource named (RFC 8414 §3.3).
- Every URL used (metadata, authorization, token, registration) must be `https`, or `http` to a loopback address for local servers. The egress policy (`[engine.egress]`) applies to every request as for steps, so loopback still only works where it's allowed.
- If the server lists `code_challenge_methods_supported`, it must include `S256` (MCP requires PKCE). If it lists `response_types_supported`, it must include `code`.
- Documents are read up to 256 KB, with a 15 second timeout per request.

The registration URL is kept in the MCP server document as `x-huxley-registration-url` on the `authorizationCode` flow (any OpenAPI spec may use it too):

```yaml
mcp:
  url: https://mcp.example.com/mcp
  auth:
    oauth:
      type: oauth2
      flows:
        authorizationCode:
          authorizationUrl: https://auth.example.com/authorize
          tokenUrl: https://auth.example.com/token
          x-huxley-registration-url: https://auth.example.com/register
          scopes: { tickets:read: "" }
```

Discovery runs when someone adds the server, not before every sign-in: the document is versioned like any spec, so a change of endpoints shows up as a new version with its diff.

### Registering a client (RFC 7591)

When an auth scheme has a registration URL, a connection's **Client ID** and **Client secret** are optional. Leave them empty and Huxley registers itself when someone first clicks **Sign In** on the connection:

- **One client per connection.** Two connections to the same server, in the same organization or not, register two clients. A client (and its secret) is never shared between connections or organizations, so revoking one doesn't affect the others and one organization's sign-in can't be used for another's.
- The request asks for `authorization_code` and `refresh_token`, `response_types: [code]`, Huxley's own redirect URI (`auth.public_url` + `/integrations/oauth/callback`), the connection's scopes, and `token_endpoint_auth_method: client_secret_post`. A server that refuses that (`invalid_client_metadata`) is asked again for a public client (`none`, PKCE only).
- The answer must have a `client_id` and, if it lists `redirect_uris`, include Huxley's.
- **Storage:** `connection_client_registrations` (migration 380), one row per connection, under the organization's row-level security. The client ID is plain (it's in every authorization URL). The client secret and registration access token are sealed with the organization's data key, bound to the connection, like the connection's other secrets; they're never shown or returned by the API.
- **Registering again** happens on the next sign-in when the registration URL or the redirect URI changed, or the secret expires within five minutes (`client_secret_expires_at`). Concurrent sign-ins hold the connection's row lock, so they register once.
- A client ID typed on the connection always wins; nothing is registered then.
- Registering is audited as `connection.client_registered` (the registration URL, client ID and redirect URI; no secrets).

Token requests no longer send an empty `client_secret`: public clients send none.

### Deleting registered clients (RFC 7592)

Added in sc-301. The registration answer's `registration_client_uri` is kept (migration 400; its `registration_access_token` was already sealed). Huxley asks the provider to delete a client (`DELETE` that URI with `Authorization: Bearer <registration access token>`) when:

- **The connection registers again** (new registration URL or redirect URI, an expiring secret, or a switch to the client ID metadata document): after the new client is stored, the old one is deleted.
- **The connection is deleted:** the registration is read before the row goes (it cascades), and the delete is sent after the transaction commits.

It's best effort: the URI must pass the same `https`-or-loopback check and egress policy as the other OAuth URLs, the request has the 15 second timeout, and `204`, `401` or `404` (already gone) count as done. Anything else is logged as a warning and recorded in the audit log as `connection.client_delete_failed` (the client ID, registration URL, `registration_client_uri` and the reason; never the token), so an admin can delete the client at the vendor (sc-307). It changes nothing else; the connection is deleted, or the new client used, either way. Providers that don't give a `registration_client_uri` (RFC 7592 is optional) keep their clients, as before.

### Client ID metadata documents (MCP 2025-11-25)

Also sc-301. An authorization server that says `client_id_metadata_document_supported: true` takes a URL as the client ID, and fetches the client's metadata from it instead of having clients register.

- **The document:** `GET /api/v1/connections/oauth-client` under `auth.public_url` (the address `/api/*` is routed to the API at, as for the redirect URI's origin). It's public, since the provider fetches it without credentials, and cacheable for five minutes. It describes a public client: `client_id` (its own URL), `client_name: Huxley`, `redirect_uris` (the one callback), `grant_types` (`authorization_code`, `refresh_token`), `response_types: [code]`, `token_endpoint_auth_method: none` (PKCE only, no secret). It answers 404 until `auth.public_url` is `https`: the spec requires an https client ID, and a provider couldn't fetch a local address anyway.
- **Discovery** reads the flag; it's kept on the flow as `x-huxley-client-id-metadata-document: true` (an Add MCP Server checkbox, filled in by **Find Sign-In Settings**).
- **Choosing a client** at **Sign In**: a client ID typed on the connection still wins. Otherwise the metadata document when the scheme accepts one and Huxley's address is https (the spec's order: it's preferred over registration), else dynamic registration, else the connection needs a client ID. A scheme that only takes the document fails Sign In with a message saying `auth.public_url` must be https.
- **Storage:** a `connection_client_registrations` row with `kind = metadata_document`, the document's URL as both `registration_url` and `client_id`, no secrets. Sign-in and token refresh find the client ID the same way as for a registered client (`Registration::fits`). A change of public URL or redirect URI writes a new row on the next sign-in.
- **Trade-off:** unlike dynamic registration, every connection (in every organization) of one Huxley install has the same client ID at a provider using documents. That's inherent to the mechanism: the client is "this Huxley", identified by its address. Tokens are still per connection, sign-ins still carry a per-attempt `state` and PKCE verifier, and the redirect URI is still Huxley's own callback, so one organization's sign-in can't complete another's. Revoking the client at the provider affects every connection of the install to it.

### `resources/subscribe` (not built)

MCP servers that list `resources.subscribe` let a client subscribe to a resource URI and then send `notifications/resources/updated` when it changes. Those notifications arrive only on a long-lived stream: an open `GET` to the MCP endpoint (Streamable HTTP's server-to-client SSE stream) on the session that subscribed. Huxley's engine has no such long-lived connections: steps and polls make bounded requests, sessions are pooled per worker in memory, idle ones are closed after five minutes, and a restart forgets them.

A trigger built on it would need, roughly:

1. **A subscriber process** (on the scheduler leader, like polls), holding one session and one SSE stream per (connection, organization, resource) a published workflow subscribes to, re-subscribing after reconnects, restarts and leader changes, and with credentials refreshed in the stream's lifetime.
2. **Durable state:** which subscriptions exist (rows like `poll_items`, keyed by trigger), and the session id, so a reconnect can resume with `Last-Event-ID`.
3. **The trigger:** `type: mcp_resource` (server, connection, resource URI) starting a run with the URI on each `notifications/resources/updated`, then the workflow reads the resource with `mcp.call`. Notifications carry no content and may be coalesced or missed while disconnected, so the subscriber would also read the resource after each reconnect and compare a hash, as polls do.

That's a new kind of always-on process for one optional MCP feature few servers implement, so it's left out. The practical alternative today is a **Schedule** trigger with an `mcp.call` that reads the resource and compares it with what a dataset kept from the last run. If it's wanted, a cheaper first step is a poll-style trigger that reads the resource at an interval and fires when its hash changes, reusing the poll machinery without long-lived connections.

**Built in sc-307:** a `poll` trigger with `server` (the MCP server's integration key) and `resource` (its URI), and optionally `connection`, in place of `action` or `feed`. Each check reads the resource with `resources/read` on a pooled session, resolving the server and connection as an `mcp.call` step in that workflow would (a pack's connection aliases included). The result, `{uri, contents, text}`, is one poll item keyed on the URI; its SHA-256 is kept in `poll_items` and compared as `on: new_or_changed` does, so the first check is a baseline and each later change starts one run with the resource in `trigger.item` and `trigger.change: changed`. A failed read is the trigger's `last_error`. `with`, `headers`, `items`, `item_id` and `on` don't apply and are refused. Content the server changes on every read (a timestamp) starts a run at every check; that's the server's to fix, or use a Schedule trigger and compare the part that matters. In the editor (sc-326), the trigger card picks the server and connection from the ones the workflow can call and the resource from the server's `resources/list`, through the same cached list the `mcp.call` step uses (`GET /api/v1/integrations/mcp/tools`: `workflow:read` for the cached list, `workflow:write` to ask the server); a URI can still be typed.

### Reusing sessions

`mcp.call` steps and tool lists reuse open sessions instead of opening one per call:

- A session is kept only when the server gave it an id (`Mcp-Session-Id`); a server without sessions keeps no state worth reusing.
- **What a session is keyed by:** the connection, the organization the call is made for (a run's organization), the endpoint URL, and a hash of the credentials sent. Sessions are never shared between connections or organizations, and a refreshed token starts a new session.
- A session is used by one call at a time: taken from the pool, used, and put back. Concurrent calls open more sessions (at most four idle ones are kept per key, 256 in all).
- An idle session is dropped after five minutes (and `DELETE`d, best effort).
- A reused session the server has forgotten (`404` for a request with its id) is replaced by a new one and the request sent again, once. A session that failed in transport (network error, timeout, a `5xx`) isn't put back.
- Sessions live in the process's memory: each worker has its own pool, and a restart forgets them (the servers expire them).

ADR-137 chose a session per call to keep steps independent. Reuse keeps the per-call properties that mattered: a step's result still depends only on its arguments as far as Huxley is concerned, retries still send a whole new request, and a server that keeps state per session only ever sees one connection's and one organization's calls in it.

### Resources and prompts

`mcp.call` takes exactly one of `tool`, `resource` or `prompt`:

```yaml
- id: readme
  type: mcp.call
  server: vendor-docs
  resource: "docs://guides/{{ inputs.guide }}"   # a URI; expressions allowed
- id: triage
  type: mcp.call
  server: vendor-docs
  prompt: triage_ticket                            # fixed, as for tool
  with: { subject: "{{ trigger.subject }}" }       # the prompt's arguments
```

- `resource` is a URI and may be an expression (URIs often carry ids). It takes no `with`. Output: `{ contents, text }`: the `contents` as the server sent them, and the text of the text ones joined with newlines.
- `prompt` is the prompt's name, fixed like `tool`. `with` holds its arguments; MCP prompt arguments are strings, so other values are sent as JSON text. Output: `{ description, messages, text }`, `text` being the text of the messages joined with newlines.
- A JSON-RPC error fails the step with kind `mcp`, as for tools.

Listing also asks for `resources/list`, `resources/templates/list` and `prompts/list` when the server says it has them (its `capabilities`), cached with the tools (migration 381). The editor's step panel picks a tool, a resource (or types a URI, with the server's templates offered) or a prompt, and shows a prompt's arguments as fields.

The step is renamed **Call an MCP Server** in the editor, since it isn't only tools now. The type stays `mcp.call`.

### Autocomplete from `outputSchema`

When a tool lists an `outputSchema`, expressions in later steps are offered `steps.<id>.output.structured.<field>` for its properties (two levels deep, with their descriptions), as well as the outputs every MCP step has (`text`, `content`, `structured`; `contents` for resources; `messages` and `description` for prompts). The editor uses the cached tool lists for this and never calls a server just to autocomplete.

## Consequences

- Adding an MCP server that publishes its metadata and allows registration needs only its URL: no app to register with the vendor, no client ID to copy.
- Registered clients are deleted at the vendor when a connection is deleted or registers again, where the vendor offers RFC 7592 (sc-301); elsewhere they still pile up.
- A tool call on a reused session is one round trip instead of four.
- Workers hold a little memory per idle session, bounded by the pool's limits.
- Servers that take client ID metadata documents need neither a client ID nor registration, when Huxley's address is https (sc-301).
- Not done: `resources/subscribe` (see above); resource changes are polled instead (sc-307).
