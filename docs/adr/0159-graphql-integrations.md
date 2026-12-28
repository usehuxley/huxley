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
