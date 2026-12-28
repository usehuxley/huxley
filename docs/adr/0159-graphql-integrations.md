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
