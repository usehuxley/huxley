# ADR-137: Calling external MCP servers from workflows (`mcp.call`)

- **Status:** Accepted
- **Date:** 2026-12-23

## Context

Huxley has its own MCP server (ADR-030, ADR-032): AI clients call Huxley's tools. The other direction was a post-1.0 candidate in the design doc (§6.2) and the plan: an `mcp.call` step that calls a tool on someone else's MCP server. The product owner asked for it (sc-239). More and more vendors publish MCP servers next to (or instead of) an OpenAPI spec: documentation search, RMM and PSA tools, internal tools built by the MSP itself.

A workflow can already call an HTTP API three ways: `http.request` (any URL), `graphql.request`, and `integration.action` (an imported API through a **connection**, which holds the credentials, signs in with OAuth 2.0, and can be shared with the organizations below). MCP servers need the same things a connection gives: a URL, credentials kept in the vault's encryption, OAuth sign-in, per-client or shared credentials, pack bindings. They don't fit `http.request`: MCP is JSON-RPC over a session (initialize first), and answers may come as a server-sent event stream.

## Decision

### An MCP server is an integration

An MCP server is registered as an **integration** whose source document is an MCP server document instead of an OpenAPI spec. Its versions carry `source_format: mcp`. Everything built for integrations then applies unchanged:

- **Connections** hold the credentials: none, a bearer token, an API key in a header, or OAuth 2.0. Secrets are sealed with the organization's data key and never shown again. A connection can be shared with the organizations below, or each client gets its own.
- **Organizations:** the integration lives in an organization, and the ones below use it. A step finds the nearest connection the run's organization may use, as `integration.action` does.
- **Versions:** changing the URL or how it authenticates is a new version of the document, with the usual preview and rollback.
- **Packs and Git sync** carry the document like any integration spec; a pack's workflows can name a connection alias that the install binds (sc-196).
- **Integrations page:** MCP servers are listed with the other integrations (kind **MCP server**), with the same health, connections and "used by".

A new silo (an `mcp_servers` table with its own credentials) was considered and rejected: it would duplicate sealing, sign-in, sharing, pack bindings and the Integrations page, and drift from them.

The document (JSON or YAML):

```yaml
mcp:
  url: https://mcp.example.com/mcp      # the Streamable HTTP endpoint
  title: Example Docs
  description: Search the vendor's documentation
  auth:                                 # optional: OpenAPI security schemes
    token: { type: http, scheme: bearer }
```

`auth` takes OpenAPI security schemes (`apiKey` in a header, `http` bearer or basic, `oauth2` with an authorization code flow, plus Huxley's `x-huxley-headers`), so the importer, the connection form and the sign-in flow need nothing new. The importer turns it into a `Definition` with one server, those auth schemes and **no actions**: `integration.action` can't call an MCP server, and the action picker doesn't list it.

**Add MCP Server** on the Integrations page asks for a name, the URL and how it authenticates (None, Bearer token, API key in a header, OAuth 2.0), and writes the document (`POST /api/v1/integrations/mcp`). People who prefer files can import the document like a spec.

Only **Streamable HTTP** is supported. `stdio` servers would mean running programs on the Huxley server; that's what runners are for, and it's out of scope. The older HTTP+SSE transport (2024-11-05) isn't supported either.

### The `mcp.call` step

```yaml
- id: search
  type: mcp.call
  server: vendor-docs          # the integration's key
  connection: acme             # optional: a connection key (or a pack's alias)
  tool: search_docs
  with:                        # the tool's arguments; expressions allowed
    query: "{{ trigger.subject }}"
  timeout: 30s
```

- `server` and `tool` are fixed (not expressions), so publishing can check that the server exists, and the editor can show the tool's inputs. `connection` is optional and fixed, as for `integration.action`.
- `with` is the arguments object. Expressions render first, as for every step.
- The step's common fields apply: `timeout` (default as for other steps), `retry`, `continue_on_error`, `if`, `trust_ai`.

**Output:** `{ content, structured, text }`: the tool result's `content` blocks as the server sent them, its `structuredContent` (or `null`), and the text of its text blocks joined with newlines, for the common case.

**Failures** (each an error `kind`, so `retry.on` and `try`/`catch` can match):

| Kind | When |
|---|---|
| `tool` | The result has `isError: true`. The error carries `content` and `text`. |
| `mcp` | A JSON-RPC error (unknown tool, bad arguments): `code` and `message`. Or the answer isn't MCP. |
| `http` | The server answered 4xx/5xx (`status`). |
| `auth` | The connection needs someone to sign in. |
| `connection` | No connection the run's organization can use. |
| `egress`, `network`, `timeout`, `limit` | As for `http.request`. |
| `definition` | `server` isn't an MCP server here or above. |

`continue_on_error` records the error as the step's output, as for any step.

### How a call is made

Each call is its own short session (2025-06-18 protocol, accepting 2025-03-26 and 2024-11-05 answers): `initialize`, the `notifications/initialized` notification, `tools/call`, then `DELETE` of the session if the server gave one (`Mcp-Session-Id`). Requests send `Accept: application/json, text/event-stream` and, after initializing, `MCP-Protocol-Version`. A JSON answer or an event stream are both read; in a stream, events are read until the response with the request's id arrives (server requests and notifications in between are ignored). Reusing sessions across calls can come later; a session per call keeps steps independent and retries safe.

All traffic goes through the engine's egress client and policy (`[engine.egress]`), exactly as `http.request`: public addresses only unless allowed, link-local never, every redirect checked, the response size limit per answer. The connection's auth is applied as for `integration.action` (bearer, API key header, basic, OAuth 2.0 access tokens refreshed as needed).

**OAuth 2.0** uses the connections' existing authorization code flow with PKCE. For MCP servers, the authorization and token requests also send `resource` (RFC 8707) with the server's URL, as the MCP authorization spec requires. The client ID (and secret, if any) are entered on the connection. Dynamic client registration (RFC 7591) and discovering the endpoints from the server's protected resource metadata (RFC 9728) are follow-ups.

### Tools for the editor (cached)

`tools/list` (following `nextCursor`, at most 20 pages) is fetched through a connection and **cached per connection** in `mcp_tool_lists` (migration 340): the tools (name, title, description, input and output schemas, annotations), the server's name and version, and when they were fetched. The cache is for people only; runs never read it, so a stale cache can't break a run.

- `GET /api/v1/integrations/mcp/servers?orgId=` lists the MCP servers an organization's workflows can call (nearest with each key, as for actions) with their usable connections. Needs `workflow:read` there.
- `GET /api/v1/integrations/mcp/tools?orgId=&server=&connection=&refresh=` returns the cached tools for the connection a step would use; `refresh=true` (or no cache yet) fetches them first, which needs `workflow:write` at the organization (it calls the server with the connection's credentials, as a test run could).

In the workflow editor, the **Call an MCP tool** step's panel has a server picker, a tool picker (with Refresh), and the tool's input schema rendered as fields (strings, numbers, booleans and enums as inputs that take expressions; anything else as JSON), with the raw arguments JSON beside them. The integration's own page shows its tools instead of actions.

### Permissions, audit and tests

- No new permissions. Registering a server is `integration:manage`; its connections are `connection:manage`; a workflow that calls it is published like any other. A run calls with the connection the run's organization may use, and the connection's "last used" is updated.
- Calls are journaled like every step (the arguments and result in the run's history, secrets redacted). Integration and connection changes are audited as before (`integration.created`, `connection.created`, …).
- `mcp.call` acts on what it's given: under the `trust_ai` rules (ADR-095) it needs an approval (or `trust_ai`) when its arguments come from `ai.prompt` or `ai.extract`.
- Test runs mock it like any step (`mocks: { search: {...} }` in `test_workflow_document`).
- Pack reviews list the MCP servers a pack's integrations point at, as they list API hosts.

## Consequences

- Workflows can use any Streamable HTTP MCP server with the credentials, sharing and sign-in integrations already have.
- `Definition` gains no new fields; MCP servers are told apart by `source_format`. Code that walks actions sees none for them.
- A call costs three or four round trips (initialize, initialized, call, close). Fine for automation; session reuse is a possible optimization.
- Follow-ups, done in [ADR-141](0141-mcp-client-oauth-sessions-resources.md): OAuth dynamic client registration and metadata discovery; MCP resources and prompts; session reuse; a tool's `outputSchema` in expression autocomplete.
