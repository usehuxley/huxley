# ADR-159: GraphQL APIs are integrations; `graphql.request` names one

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

`graphql.request` sent a query to any `with.url`, with credentials typed into `with.headers` (usually from a secret). The product owner asked for GraphQL to be a first-class integration type (sc-356). Many vendors' main API is GraphQL: GitHub, Shopify, Linear, Monday.com and several PSA/RMM tools. A workflow then needs the same things a connection gives an OpenAPI integration or an MCP server: credentials sealed in the vault's encryption, OAuth sign-in, per-client or shared credentials, pack bindings, and the Integrations page's health and "used by".

## Decision

### A GraphQL API is an integration

A GraphQL API is an **integration** whose source document is a short GraphQL document instead of an OpenAPI spec, as MCP servers are (ADR-137). Its versions carry `source_format: graphql` and no actions:

```yaml
graphql:
  url: https://api.example.com/graphql
  title: Helpdesk
  description: Tickets and contacts
  auth:                                   # optional: how connections sign in
    token: { type: http, scheme: bearer }
```

`auth` takes the OpenAPI security schemes the importer already understands: a bearer token, an API key in a header, HTTP basic, OAuth 2.0 client credentials or authorization code. **Add a GraphQL API** on the Integrations page (and `POST /api/v1/integrations/graphql`) writes the document from a form. No new table or migration: connections, sharing, versions, packs and Git sync carry it unchanged.

### The step names the API, never a URL with it

`graphql.request` gains two step-level fields, like `mcp.call`'s `server` and the SQL steps' `database`:

- `api`: the integration's key, found from the run's organization up.
- `connection`: which of its connections; the nearest one otherwise.

With `api`, the step must leave `with.url` out: the URL comes from the integration, so a connection's credentials are only ever sent to the address the integration's managers set, never to one a workflow (or an expression in it) chose. The connection's credential headers replace any of the same name in `with.headers`. Without `api` the step works as before.

Everything else is the same request: the egress policy (SSRF guard, allow and deny lists, redirects), the response size limit, `errors` failing the step unless `allow_errors` (then `data` and `errors` both come back), and `paginate` with `style: relay` over `pageInfo`, each page through the same connection.

### Introspection, on demand and never cached

The editor's **Browse Operations** asks the API for its schema (`GET /api/v1/integrations/graphql/schema`) through the connection the step would use, and lists its queries and mutations with a ready-made query for each: arguments as variables, a selection of scalar fields, and Relay `nodes`/`pageInfo` for connections. Choosing one fills in the query and variables (and paging for a Relay connection).

- It calls the API with a connection's credentials, so it needs `workflow:write` in that organization, like listing an MCP server's tools.
- It goes through the egress policy like a run. Its response limit is larger (at least 8 MiB) since schemas are big; it's capped at 2,000 operations.
- **Nothing is kept.** Two organizations sharing an API can see different schemas (per-client credentials, role-based schemas), so a cached copy could show one client's schema to another. Each browse asks again. Runs never use it.
- An API with introspection turned off says so; the query can still be written by hand.

## Consequences

- GraphQL vendors get connections, OAuth and sharing like any integration; `with.headers` secrets are only needed for one-off endpoints.
- `api`/`connection` are additions to the HWF model: older documents stay valid, and the schema only grows.
- Usage, dependency lists, pack bindings and Git sync see the API like an integration an action step names.
- Not done, as options: subscriptions (GraphQL over WebSocket), persisted queries, a cached schema for autocomplete, per-operation actions generated from the schema, and a test button on the integration page.

## Addendum (sc-375, 2026-12-28): follow-ups

### Test Connection

The API's page has **Test Connection** (`POST /api/v1/integrations/graphql/test`). It sends `{ __typename }`, which every GraphQL server answers without a schema, through the connection a workflow in the organization would use. It takes the same path as a `graphql.request` step with `api`: the connection's credentials, the egress policy, and persisted queries when they're on. It calls the API with the connection's credentials, so it needs `workflow:write` or `connection:manage` there, like the database test (ADR-143).

### Automatic persisted queries, per integration

A GraphQL API document takes `persisted_queries: true` (the definition's `graphql.persistedQueries`). With it on, every request from a step, a Relay page or Test is first sent with only `extensions.persistedQuery: { version: 1, sha256Hash }`. When the answer's errors say `PersistedQueryNotFound` or `PersistedQueryNotSupported` (by message or `extensions.code`), it's sent again with the query and the hash, and the server registers it. It's set on the integration, not the step, because it's a property of the server. Managers turn it on or off from the page (`PUT /api/v1/integrations/{id}/graphql/settings`), which imports the stored document again with the flag as the next version, so packs, Git sync and rollback carry it.

### SDK

`graphql(id, target, query, options?)` in `@usehuxley/sdk` makes the step. `target` is `{ api, connection? }` or `{ url }`, and the types refuse both at once, like validation does.

### A step's own `url` with `api`: still refused

We considered letting a step with `api` give a path under the API's base URL. We decided against it. GraphQL APIs have one endpoint, so a path has no real use. Any URL a workflow (or an expression in one) can choose weakens the guarantee that a connection's credentials go only to the address the integration's managers set. Normalisation, `..` segments, encoded slashes and redirects under a shared prefix are the usual ways such checks fail. An API that really serves GraphQL on two paths can be added twice. `with.url` stays refused when `api` is set.

### One action per operation

A GraphQL API's document takes `operations`: a query or mutation each, with its variables' GraphQL types, an optional output schema and Relay `paginate`. Each becomes an action, as an OpenAPI endpoint does, with a `graphql` call (`kind`, `query`, `operationName`) in place of a path. That reuses the actions machinery whole: `integration.action`, inputs checked against a schema made from the variable types, overlays (names, groups, hiding, pagination), `all_pages`/`each_page`, lookups (a query counts as read-only), usage, diffs and breaking-change checks, codegen and the editor's action picker. The call is the step's inputs as `variables`, POSTed to the API's URL and sent like a `graphql.request` step's: persisted queries, the egress policy, and `errors` failing it. Subscriptions can't be operations.

**Make Actions from Operations** (`PUT /api/v1/integrations/{id}/graphql/operations`) writes them from the schema, as the next version. Each gets the template Browse Operations would use. The schema is read through a connection of the API's own organization (or a shared one above it), never a client's, because the operations become part of an integration every organization below it sees. We wrote them into the document rather than keeping them alongside it, so packs, Git sync, rollback and hand edits all carry them.

### Autocomplete, and a schema kept per organization and connection

This replaces "Nothing is kept" above. A read schema now also lists each object and interface type's fields with their types (up to 30,000), and the root type names. The editor parses a step's query (aliases, inline and named fragments) and offers `steps.<id>.output.data.…` as deep as the query selects, stopping at lists, with each field's type. Without a schema it offers only the top-level fields.

So that reopening a workflow completes without calling the API, the engine keeps what it read in memory for an hour, keyed by the **organization the read was for and the connection it went through**. That's at most 64 schemas, the oldest dropped first. It's never in the database and never used by runs. `cachedOnly=true` reads only that, with the same `workflow:write` check, and the editor asks it for the GraphQL steps in a document when it opens. Another organization's read never counts, even through the same shared connection, because per-client credentials or role-based schemas can show different things. The editor keys what it holds the same way.

### Subscriptions, bounded

A step can now run a subscription with `subscription: { events, seconds, init }` on `graphql.request`. It collects at most 1000 events, for at most 120 seconds, both well inside the step timeout. Then it stops, says why (`ended`), and returns the events' `data` as a list. A step that never ends would hold a run and a worker forever, with no output to hand on. Workflows that need a stream should be triggered by webhooks instead.

- **Protocol.** It speaks only graphql-transport-ws, the protocol of the maintained `graphql-ws` library and what current servers such as Apollo Server, Hasura and GraphQL Yoga offer. The older subscriptions-transport-ws is unmaintained, so it's refused with a message saying so instead of half-working.
- **Egress.** The handshake is an HTTP/1.1 upgrade sent by an HTTP/1.1-only copy of the engine's egress-guarded reqwest client: the same address check, guarded DNS, no proxy and no redirects. `tokio-tungstenite` (MIT, no default features, so it never connects or resolves anything itself) only frames the upgraded connection, with the message and frame size capped at the response limit.
- **Credentials.** They go as handshake headers, as for queries. `init` covers servers that read them from `connection_init`.
- **What doesn't apply.** Persisted queries, paging and actions. A subscription operation can't be an action.

## Addendum (sc-392, 2026-12-29): clients' own connections

A workflow in an MSP's organization runs for its clients, and a client with its own connection to the API is served through it, so its schema can differ from the one read through the MSP's connection. The editor now lists the organizations below the workflow's with their own connections (`clients` on `GET …/graphql/apis`, only those the person can see) and offers **Read Schema As** one of them. The schema is then read with `orgId` set to the client: the same `workflow:write` check, now in the client's organization, the connection found from the client up as a run would, and the server's cache kept under the client and that connection. Nothing about the cache's keys changes. The editor shows what was read for this session's autocomplete.

The API's page tests a client's connection from the client's organization, as the client's workflows use it. **Make Actions from Operations** still reads only through the API's own organization's connections, for the reason above.

### Trying a subscription from the editor (sc-392)

A subscription step only ran inside a workflow, so checking one meant a test run of up to 120 seconds. The editor now has **Try Subscription** (`POST /api/v1/integrations/graphql/subscription-try`). It takes the step's fields as literal values and runs them through the same path as the step: the connection a workflow in the organization would use (or the step's URL), the egress policy, graphql-transport-ws. It's bounded more tightly than a step, at 10 events and 15 seconds, so a person waits at most that long. The bounds are cut down to fit rather than refused.

- **Only subscriptions.** Before anything is sent, the document must contain only `subscription` operations: no bare `{ … }`, no query, no mutation. A try could otherwise run a mutation behind a button meant for listening. The check reads the top level of the document, the same way the operations importer does.
- **Permission.** It needs `workflow:write` in the organization, the same as reading a schema, because it calls the API with the connection's credentials, as a test run could.
- **No expressions.** The editor can't evaluate expressions or secrets, so a step whose query, headers, URL or `init` use them can't be tried. The variables can be given as plain values for the try.
