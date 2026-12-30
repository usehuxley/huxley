# ADR-162: GraphQL APIs through Huxley Agent tunnels

- **Status:** Accepted (2026-12-29, product owner approved option A); amended 2026-12-29 (sc-418: a connection's own CA, Tunnels in Settings)
- **Date:** 2026-12-29
- **Amends:** ADR-151 (tunnels through agents), ADR-159 (GraphQL APIs are integrations)

## Context

ADR-151 lets a database connection say `via: agent:<id>` or `via: site:<id>`, and the engine then reaches the database through a TCP tunnel a Huxley Agent opens on the client's network. GraphQL APIs became integrations with connections in ADR-159 (sc-356, sc-375, sc-392). Many MSP clients run their own GraphQL servers on their own networks: line-of-business apps, Hasura in front of a database, internal portals. The server can't reach them any more than it can reach those clients' databases. sc-404 asks for GraphQL API connections to take the same route.

## Options

- **A. `via` on GraphQL API connections, over the same tunnels (chosen).** The engine's HTTP client for that connection goes through a local SOCKS5 proxy into tunnels, as ADR-151's HTTP stores (Cosmos DB, DynamoDB, Table Storage) already do. Nothing changes on the agent or the gateway.
- **B. `via` on any step's URL (`http.request`, `graphql.request` with `url`).** Rejected: a workflow, or an expression in it, would choose where a tunnel goes and what's sent there. A connection's URL is set by the people who manage the integration and the connection.
- **C. OpenAPI and MCP connections too.** Same mechanism, but they have more ways out (OAuth discovery, MCP sessions, the `servers` list, token endpoints on the client's network). A later story.

## Decision

### Which connections, which calls

A GraphQL API connection may have `via` (as ADR-151: `agent:<device id>` or `site:<site id>`), saved with the same checks: `connection:manage` where the connection is, `agent:read` where the device or site is, and the device the connection's organization's own or shared with it (`agent_tunnel_shares`). Every call made through such a connection goes through the route:

- `graphql.request` steps with `api` (queries, mutations, Relay paging, subscriptions),
- the API's actions (`integration.action`, polls, lookups),
- **Test Connection**, **Browse Operations** and **Read Schema As**, **Make Actions from Operations**, and **Try Subscription**.

A routed connection is never used directly: if a call can't go through its route, it fails. Only database and GraphQL API connections can have `via`: saving one on any other connection is refused, and the engine refuses to use one that has it anyway (an MCP call, an OpenAPI action). A step with its own URL can't route at all: HWF has no `via` field on steps, so `via` on a `graphql.request` or `http.request` is an unknown field.

### HTTPS, with certificate checks

The device sits on the path, so a routed GraphQL connection's URL (the connection's base URL, or the integration's) must be **`https`** (or `wss` for subscriptions). The engine checks the server's certificate as it does for any request (the platform's roots), and the credentials travel inside that TLS from the engine to the real host: a bearer token, an API key in a header, or an OAuth access token. The agent and the gateway see only ciphertext.

`http`/`ws` is refused when the connection is saved, and again on every call (the integration's URL can change after). The only way round it is the per-connection setting **`allow_http_over_tunnel: true`**, for lab or legacy servers. Setting or clearing it, like ADR-151's `allow_unverified_tls_over_tunnel`, writes a `connection.tunnel_opt_out_set` audit event (`setting`, `allowed`, `via`). Each tunnel then records `tls: http` and `unverifiedTlsOverTunnel: true`, and the web app shows a warning.

A routed client follows no redirects, so a server can't send the credentials elsewhere. OAuth token requests (client credentials, refresh) still go from the server to the token endpoint under the egress policy: the identity provider is usually public, and only the API sits on the client's network.

### Egress

Routed calls skip the server's egress policy, as routed database connections do. The API is on the client's network, and the device's allowlist decides instead: the target must be in the local `[tunnels]` list and the pushed one if there is one (ADR-151). The URL's scheme and host are still checked.

### In the engine

The engine builds a client of its own for each routed call (or step): a SOCKS5 proxy on `127.0.0.1` with a random user name and password (ADR-151's seam), and a `reqwest` client through it with `socks5h` (names resolved by the agent), no redirects, and a connect timeout that leaves room for the 15-second tunnel setup. WebSocket upgrades for subscriptions use the same proxy, HTTP/1.1 only. Each TCP connection the client makes is a tunnel, opened with every ADR-151 check (device active, tunnels on, organization or share, signed `tunnel v1`, gateway, device allowlist), and a route failure is the step's (`route`, with its `code`), not the client's "proxy refused". Unlike database sessions, nothing is pooled across steps: the client and its proxy go when the call or step ends.

### Audit: one tunnel event for every kind

The tunnel events are no longer database-only: `database.tunnel_opened` and `database.tunnel_closed` are now **`tunnel.opened`** and **`tunnel.closed`**, with `for: database | graphql` added. Everything else in them stays: run, step, connection, device, target, TLS, outcome, bytes, duration.

### The agent and the gateway

No change. A GraphQL tunnel is the same signed `tunnel v1` request to a `host:port`, under the same organization and share checks at the engine, the gateway and the device, and the device's allowlist is still the last word. The agent copies bytes without knowing what they are.

### Web

GraphQL connections get the **Route** picker database connections have: Direct, an agent device with tunnels, or a site with agents. **HTTP Over Tunnel** sits beside it, and a connection that uses it shows a warning.

## Consequences

- MSPs can call GraphQL APIs on client networks without opening them to the server.
- A device on a GraphQL route can see which host is called, when, and how much, never the credentials or data (over `https`).
- A compromised server with the dispatch key could reach allowlisted GraphQL servers as it can databases (ADR-151); the API's own credentials still apply.
- Audit queries for `database.tunnel_opened` must use `tunnel.opened` (no back-compat before 1.0).
- Not done: OpenAPI and MCP connections through agents, and pooling routed GraphQL clients across steps. (A per-connection CA bundle came with the amendment below.)

## Amendment: a connection's own CA, and Tunnels (2026-12-29, sc-418)

### A GraphQL connection's CA bundle

A GraphQL server on a client's network often has a certificate from the client's own CA. With only the platform's roots, such a routed connection had to take the `allow_http_over_tunnel` opt-out (credentials readable on the path) or fail. Now a GraphQL API connection may carry its own CA bundle, reusing the setting database connections already have (ADR-143):

- **`tls_ca`**: PEM certificates, kept in the connection's settings like `tls_ca` on a database connection. A CA certificate is public, so it isn't sealed as a secret, and anyone who can see the connection sees it. When it's saved, it must be at most 64 KiB and nothing but PEM blocks that parse as X.509 certificates (at least one). The stricter check applies to database bundles too, which before only had to contain `-----BEGIN CERTIFICATE-----`.
- **`tls_ca_only: true`**: trust only the bundle, not the platform's roots as well (the default adds the bundle to them). Refused without a bundle.
- The engine uses it for **every call through the connection, direct or routed**: queries, mutations and Relay pages, subscriptions (the WebSocket client), the API's actions, Test Connection, Browse Operations and Read Schema As, Make Actions from Operations and Try Subscription. The client for such a call is built for it (a routed call already was), with the same egress policy or route, redirects and timeouts. The host name is still checked against the certificate.
- Only GraphQL API connections take `tls_ca_only`; other kinds can't save either setting (databases keep their own `tls_ca`, where the bundle replaces the public roots as before).
- **Audit:** setting, replacing or removing the bundle, or changing `tls_ca_only`, writes **`connection.tls_ca_set`** with `set`, `only`, `certificates`, `sha256` and `previousSha256` (fingerprints of the trimmed PEM, never the bundle) and `via`. Database connections' `tls_ca` changes write it too.
- **Web:** the connection editor shows **Custom CA Set** (with the number of certificates) or **No Custom CA**, a field to paste the PEM or upload a file, and **Trust Only This CA**. The list of connections shows **Custom CA**.

This is not an opt-out: the certificate is verified, so `unverifiedTlsOverTunnel` stays `false` on the tunnel events.

### Tunnels in Settings

**Settings → Huxley Agent → Database Tunnels** is now **Tunnels**, since tunnels carry GraphQL APIs as well as databases. Same card, same API (`GET /api/v1/agents/tunnels`); no redirect is needed before 1.0.

### Found on the way

A target that sends its last bytes and closes the connection at once (an HTTP server answering with `Connection: close`) can lose those bytes in the tunnel: the engine's end closes without them. Keep-alive servers and database protocols don't do this, so it hasn't shown up before. Fixed in sc-423 (ADR-151: `Close` is now a half-close, and neither end drops its call before its frames are sent); the sc-418 test server now closes straight after answering.
