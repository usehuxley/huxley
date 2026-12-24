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
- Registered clients pile up at the vendor when connections are deleted; Huxley doesn't delete them (RFC 7592 is optional and rarely offered). The registration access token is kept so that could be added.
- A tool call on a reused session is one round trip instead of four.
- Workers hold a little memory per idle session, bounded by the pool's limits.
- Not done: signing in to a server whose authorization server needs a client ID metadata document (the MCP 2025-11-25 alternative to registration), and `resources/subscribe`.
