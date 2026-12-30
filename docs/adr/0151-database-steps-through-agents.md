# ADR-151: Database steps through a Huxley Agent: signed TCP tunnels, drivers stay in the engine

- **Status:** Accepted (2026-12-26, product owner's answers below)
- **Date:** 2026-12-25
- **Extends:** ADR-143 (§6), ADR-117, ADR-123, ADR-138
- **Amended by:** ADR-162 (GraphQL API connections through the same tunnels; the tunnel audit events are now `tunnel.opened` and `tunnel.closed`)

## Context

Database steps (`sql.query`, `sql.execute`, `redis.command`, `nosql.*`; ADR-143) connect **from the Huxley server**, under the egress policy. Most client databases sit on client networks that the server can't reach, and opening them to it isn't something an MSP should do. ADR-143 §6 sketched a follow-up: route the connection through a Huxley Agent at the client's site. sc-331 asks for that design.

What exists, and shapes the choice:

- **The agent** (ADR-117, ADR-123) has three processes: `core` (keys, checks signatures, no network), `exec` (runs scripts) and `net` (unprivileged, network, no keys). Everything goes over **one outbound gRPC connection** to the agent gateway (TLS 1.3, X25519MLKEM768, pinned CA, client certificate). All its RPCs today are unary. `net` polls `NextTask` every 30 seconds and sends a heartbeat every 60.
- **Authority comes from signatures, not transport.** A task runs only if its envelope is signed by a dispatch key the org root's policy lists. A compromised gateway can't make a device run anything.
- **Relays** (ADR-138) carry that one connection for devices without internet access. Anything that rides the gateway connection works through relays and proxies for free.
- **The gateway is a separate service** with its own database role. The engine and the gateway share only the database today. There is no live byte path between them.
- **The engine's drivers** (`crates/huxley-engine/src/database/`) connect to an address that has passed the egress check: SQL Server (`tiberius`) and Redis (Huxley's own client) take any async stream from `connect_tcp`. `sqlx` (PostgreSQL, MySQL) and the MongoDB driver open their own sockets (`hostaddr`, seed lists). The HTTP stores (Cosmos DB, DynamoDB, Table Storage) use `reqwest`. Pools are keyed by connection, organization and a fingerprint of the URL, credentials and TLS settings (`PoolKey`).
- **Runners** (ADR-007, ADR-025) pull script work over mTLS and can run on any host, including one at a client site.

## Options

### A. The agent opens a TCP tunnel, and the engine keeps the drivers (chosen)

The engine asks for a byte stream to `host:port` on the client's network. The gateway passes a signed open request to the agent. The agent's `net` process connects on the LAN and copies bytes both ways over a gRPC stream on its existing gateway connection. The engine's driver code runs unchanged over that stream.

- **For:** one copy of every rule ADR-143 enforces (parameter binding, read-only, row and byte caps, timeouts, the Redis allowlist, `$where` refusal), in one place that ships with the server. TLS stays end to end between the engine and the database, so the agent sees only ciphertext when TLS is on. The database credentials never reach the device. The agent stays small: no database drivers, no new parsers of database protocols. One tunnel serves every engine that speaks TCP, including ones added later.
- **Against:** needs a live byte path engine → gateway → agent, which doesn't exist yet. It adds round-trip latency (engine–gateway–agent–database) to every statement, which matters for chatty protocols and for steps that run many statements. Drivers that open their own sockets need a local seam (below).

### B. The agent runs the database step itself, with its own drivers

The step becomes an agent task: a signed envelope with the operation and its parameters, and sealed credentials. The agent connects, runs it and reports rows back, like a script.

- **For:** no live byte path, so it reuses `NextTask`/`ReportTask` as they are. Works for a device that is only online now and then. One round trip per step.
- **Against:** the agent would carry `sqlx`, `tiberius`, the MongoDB driver and an HTTP store client (several MB on an agent of about 11 MB, and three platforms to test). Every ADR-143 rule would need a second implementation on the device, and would drift with the engine's: an agent updates on its own schedule. Database credentials would be sent to the device, sealed, and live in its memory while a step runs. A device compromise would then expose them. Rows come back as task output, so the 512 KiB output cap and the 30-second poll become step limits. Steps would wait up to 30 seconds before starting unless polling changed.

### C. A runner at the client site

An MSP already hosting a runner on a client network could have it run database steps (as B, on a runner) or carry tunnels (as A, with a runner as the far end).

- **For:** runners are server-class, already receive short-lived credentials for a step, and have no size budget like the agent's.
- **Against:** it means hosting a runner per client network, which is what MSPs deploy agents to avoid. Runners have no relay, proxy or site model. It doesn't help the common case: a client with agents and no other Huxley component.

### Decision: A, with runners as a later second far end

Tunnels through agents (A). The tunnel protocol below doesn't depend on what's at the far end, so a runner can implement the same tunnel RPC later (option C as a tunnel endpoint) if MSPs ask. B is rejected for duplicating the step rules on the device and for sending database credentials to it. Its offline benefit doesn't fit steps that already expect an answer within their statement timeout.

## Decision

### Choosing the route: the connection's `via` setting

A **connection** (not the database document) says how to reach the database, because one MSP-level database document is often shared by many clients, each with its own connection and its own agent:

- `via` absent: directly from the server, under the egress policy (as today).
- `via: "agent:<device id>"`: through that enrolled agent device.
- `via: "site:<site id>"`: through that CRM site's devices that have tunnels turned on, tried in order of last heartbeat (newest first), skipping offline ones.

`via` is a plain setting (not a secret), validated on save: the device or site must exist and be visible to the connection's organization (below). The connection's URL then names the database **as the agent sees it**: an internal name (`sql.acme.local`) or a LAN address. Setting or changing `via` needs `connection:manage` and is audited like other connection changes.

### Who may route through which agent

Every tunnel open is checked by the engine when the step runs, again by the gateway, and again by the device:

1. A device serves its **own organization's steps only** (`for_org` in `Target`), unless it's **explicitly shared** with organizations below its own: a per-device list (`agent_tunnel_shares`) managed with `agent:manage` at the device's organization and audited (`agent.tunnel_shares_set`). Being an ancestor isn't enough. Routing skips the egress policy, so an MSP device a client could route through would reach the MSP's own network, including Huxley's database. The engine and the gateway check the share table (the gateway with the `huxley_org_within` function only: it can't read organizations). The device checks the step's organization too: its own, or one in its local `shared_with`, or one the **root-signed** allowlist shares the device with (`shares`, per device, drafted from the share table). So a compromised server can't share a device by itself.
2. Saving a connection with `via` needs `connection:manage` at the connection's organization and `agent:read` at the device's or site's organization. The device or site must be the connection's organization's, or shared with it.
2. The device must be active (not revoked or quarantined), and its tunnels enabled in Huxley (Settings → Huxley Agent: a per-device **Tunnels** switch, on when first seen, as relays are; switching off needs `agent:manage` and is audited).
3. The open request is signed (below), so the gateway can't open tunnels by itself.
4. The agent's local allowlist must allow the exact target. This is the last word.

### On the agent: opt-in by local config only

Like relays, a tunnel makes a device a way into its network, so **only the device's local administrator can turn it on**. Huxley can only turn it off.

```toml
[tunnels]
allow = ["sql.acme.local:1433", "10.1.2.3:5432", "10.1.2.0/24:6379"]
max_tunnels = 32           # open at once
idle_timeout_secs = 120    # no bytes either way
max_lifetime_secs = 900    # longest a tunnel lives
```

- An entry is `name:port`, `ip:port` or `cidr:port`. A name entry matches only the same name requested (case-insensitive); the agent resolves it with the LAN's DNS. An IP or CIDR entry matches the request's literal address, or every address a requested name resolves to.
- Resolved addresses that are loopback, link-local or the agent's own addresses are refused unless an entry names them as an IP literal, so a broad name entry can't reach services on the device itself.
- No `[tunnels]` section means no tunnels: the agent doesn't open the control stream at all, and ignores any pushed allowlist.
- On each gateway connection the agent opens the control stream only after the first heartbeat answer, which says whether Huxley has its tunnels switched on (sc-395). Before that it would refuse every open as switched off, and a step that found the new connection in `agent_tunnel_presence` would fail `disabled`.

### A pushed allowlist, signed by the org root (decided)

Huxley may also push an allowlist for a client's devices, so an MSP can narrow or manage the targets centrally. It's a `tunnel-allowlist v1` object signed by the **provider's org root key** (offline, `huxley-root tunnel-sign`, like the policy), one per client organization, with a version that only goes up:

```json
{ "kind": "tunnel-allowlist", "v": 1, "providerOrgId": "…", "orgId": "…",
  "version": 3, "issuedAt": 1796000000,
  "allow": ["10.1.2.0/24:5432", "sql.acme.local:1433"] | null }   // null lifts it
```

It's a separate object, not part of the policy, so one client's network layout never reaches another client's devices. The heartbeat answer carries the current version; a device that holds an older one fetches it (`GetTunnelAllowlist`), and `core` takes it only if the root it pinned at enrolment signed it, for its own organization, with a higher version than it holds. It's kept in the device's state, so a gateway can't roll it back by serving an old one.

**How the two lists combine: the intersection.** The effective list is:

| Local `allow` | Pushed list held | Effective |
|---|---|---|
| set | none (or lifted) | local |
| set | set | **local ∩ pushed**: a target must be allowed by both |
| empty | set | pushed |
| empty | none | nothing |
| no `[tunnels]` | any | nothing (tunnels off) |

`accept_pushed = false` in `[tunnels]` ignores pushed lists. A union was rejected: it would let anyone holding the org root (or a mistake in a pushed list) widen what a device's administrator allowed, and the local list is the client's consent. With the intersection, the pushed list can only narrow a local list, and it opens anything only on a device whose administrator turned tunnels on and chose to leave the local list empty. Matching uses the same rules for both lists (a name entry matches only that name; an IP or CIDR entry must cover every resolved address).

`net` opens the LAN socket. It holds no keys, and it's already the process that handles untrusted network input. Bytes are copied without parsing.

### The signed open request

The engine asks the server's dispatch signer for a `tunnel v1` object, with the same hybrid signature as task envelopes (Ed25519 + ML-DSA, ADR-120), and with the request's `forOrgId` (the step's organization) too:

```json
{ "v": 1,
  "tunnelId": "…", "nonce": "<base64url>",        // single use
  "orgId": "…", "deviceId": "…", "forOrgId": "…",
  "runId": "…", "stepId": "…", "connectionId": "…",  // for the device's log
  "target": "sql.acme.local:1433",
  "notBefore": 1796000000, "expiresAt": 1796000060 }  // at most 60 seconds apart
```

`net` passes it to `core` over the existing IPC. `core` checks the signature against the policy's dispatch keys, the device and organization, the expiry and the nonce (kept until `expiresAt`), and answers yes or no. Only then does `net` check the allowlist and connect. `core` never sees the tunnel's bytes. Test Connection uses the same request without a run (`runId` and `stepId` null, `connectionId` set).

### Protocol

Two new RPCs on `AgentGateway`, both on the device's existing gateway connection (so through relays and proxies too):

```proto
// Opened by an agent with [tunnels] while it runs. The gateway sends tunnel
// open requests down it; the agent sends nothing but keepalives up.
rpc TunnelControl(stream TunnelControlUp) returns (stream TunnelOpen);
// One per tunnel, opened by the agent after a TunnelOpen. The first message
// up names the tunnel and says whether it connected; then bytes both ways.
rpc Tunnel(stream TunnelUp) returns (stream TunnelDown);
```

- `TunnelOpen` carries the signed `tunnel v1` object. The agent answers by opening a `Tunnel` call whose first message is `Opened { tunnel_id, peer }` or `Refused { tunnel_id, code }` (`not_allowed`, `bad_request`, `busy`, `unreachable`, `dns`, `timeout`). Then `Data { bytes }` frames of at most 32 KiB go both ways, and either side can end with `Close { reason }`.
- **`Close` is a half-close** (sc-423), like a TCP FIN: the side that sends it sends nothing more, and the other direction carries on. The target's EOF goes up as `Close` after every byte before it; Huxley's `Close` shuts down the LAN socket's write half while the target's answer still comes back. The gateway ends both calls once both sides have closed. A call that ends without a `Close`, or is reset, aborts the tunnel. Neither end drops its call while frames it sent may still be queued: dropping a gRPC call resets the HTTP/2 stream, and h2 then discards the frames it hasn't written yet. That lost the last bytes of targets that close straight after answering. Once one side has closed, a tunnel with no bytes either way for 30 seconds ends.
- **The target's `Close` closes the engine's side too** (sc-430). On the engine, the target's `Close` is EOF on the driver's end and the engine sends its own `Close` at once, so the tunnel ends then. Without that, a pooled session whose server closed it (an idle timeout, `pg_terminate_backend`, a restart) held its tunnel half-closed until the pool next touched it, or for the agent's 30 seconds. Bytes the driver writes after the target's close are dropped, and once the tunnel has ended its writes fail, as on a TCP connection the peer closed. A target that only half-closes and goes on reading isn't something database and HTTP servers do; the tunnel doesn't carry that case. The local seams (the Unix socket for PostgreSQL and MySQL, the SOCKS5 proxy) close the driver's socket when the tunnel's target closes. Each tunnel's handle carries an `Ended` flag, set by the target's `Close` or the call ending. The SQL and Redis pools drop a session whose flag is set instead of handing it out, so the next step connects afresh rather than failing on a dead session. Direct connections have no such flag: they're checked as they're taken from the pool instead (sc-434, ADR-143).
- **Multiplexing and backpressure come from HTTP/2**: each tunnel is its own gRPC stream, with HTTP/2's per-stream flow-control windows. Neither side reads more from its socket than the stream can send, so a slow reader slows the database, never fills memory. No framing of our own beyond `Data`.
- **Cancellation:** cancelling the call (a step's timeout, a run cancelled, an engine shutting down) resets the stream, and the agent closes the LAN socket at once. The engine dropping its end of a tunnel is a `Close` (since sc-423): the agent shuts down the LAN socket's write half, and the tunnel ends when the target closes its side, as servers do on EOF, or after 30 quiet seconds. A closed LAN socket or a lost gateway connection ends the stream, and the driver sees a broken connection, which the pools already drop.
- **Allowlist:** `rpc GetTunnelAllowlist(GetTunnelAllowlistRequest) returns (GetTunnelAllowlistResponse)` serves the pushed list for the device's organization.
- **Control stream:** the agent keeps `TunnelControl` open while tunnels are on, reconnecting with backoff as for polling, and sends a keepalive every 30 seconds. The heartbeat reports `tunnels: { enabled, allow_count, open, opened, refused, half_closed }` so Huxley can show the state (`half_closed`, since sc-430: tunnels open now with one side closed, waiting for the other, counted once they've been so for 2 seconds (sc-434: every tunnel is briefly while it closes); Settings → Huxley Agent → Tunnels shows it when there are any); the allowlist itself isn't sent (it's the client's network layout), only its size.

**Engine to gateway.** The gateway gets an internal listener (`TunnelBroker`, mTLS with a server-internal certificate, not reachable by agents), with one bidirectional `Open` RPC: the engine sends the signed request, then bytes. Each gateway replica records which devices hold a control stream on it (`agent_tunnel_presence`: device, replica's internal address, since), so the engine dials the replica that has the device. The gateway checks the request's signature and device, forwards `TunnelOpen` down the control stream, pairs the agent's `Tunnel` call with the engine's `Open` call by `tunnelId`, and copies frames between them. The gateway can see the bytes, but they are database TLS when TLS is on, and it can't open a tunnel on its own (it has no dispatch key). In a one-binary install (ADR-001) the broker is in-process.

### In the engine

- **The seam:** `database_target` gains `route` (`Direct` or `Agent { device_id }`). For a routed target, the egress check is skipped (the target is on the client's network; the agent's allowlist plays that role) and `connect_tcp` is replaced by `connect_routed`, which returns a stream over the broker. SQL Server and Redis use that stream directly.
- **`sqlx` (PostgreSQL, MySQL)** can't take a stream. The engine binds a one-shot listener on `127.0.0.1` on a random port per new connection, points the driver at it (`hostaddr=127.0.0.1` with the real host name kept for TLS verification and SNI), accepts exactly one connection and closes the listener. Any process on the server host could race that connection in the moment before the driver connects. It would still need the database's credentials, and with TLS `verify` it couldn't see the engine's session. A Unix socket in a private directory would close that window if `sqlx` keeps TLS over Unix sockets. To check in slice T3, before choosing.
- **MongoDB replica sets and private-endpoint cloud stores are in the first release (decided).** The MongoDB driver discovers and dials replica-set members itself, and the HTTP stores use `reqwest`; both take a SOCKS5 proxy. The engine runs a local SOCKS5 server on `127.0.0.1` per routed connection, with a random user name and password only that connection's driver knows, and turns each SOCKS `CONNECT` (with the name unresolved, `socks5h`) into a tunnel to that host and port. So each replica-set member and each private endpoint (Cosmos DB, DynamoDB, Table Storage, Azure SQL or RDS behind a private link) is its own tunnel, checked against the allowlist like any other. TLS stays end to end (the driver's TLS runs inside the tunnel).
- **Pools:** the route is part of `PoolKey` (`via` is a setting, so it's in the fingerprint too), and so is the device a SQL or Redis session's tunnel goes through (sc-370). A pooled session through one device is never reused directly, through another route, or through another device. A step takes a pooled routed session only through a device the route may use at that moment (active, tunnels on, shared with the step's organization), so switching a device off stops reuse at once. `MongoDB` and HTTP-store clients open tunnels as they go: they're pooled per route, one step at a time, and each new tunnel carries the step using the client. A pooled routed session holds its tunnel open, so the agent's `idle_timeout_secs` must exceed the pool's 60-second idle time (the default 120 does). A session whose tunnel the target closed is dropped, not reused (sc-430).
- **Limits:** the step's statement timeout still applies end to end. Tunnel setup has its own 15-second limit (signing, broker, control stream, LAN connect) inside `CONNECT_TIMEOUT`'s role. At most `max_tunnels` per device; the engine also caps tunnels per device across the server (16) so one busy workflow can't take all of a site's capacity.

### Failure kinds

A new kind `route`, with a `code`:

| Code | When |
|---|---|
| `offline` | no replica has a control stream for the device (or none of the site's devices) |
| `disabled` | tunnels are switched off for the device in Huxley, or the device isn't active |
| `not_allowed` | the agent's allowlist refused the target |
| `forbidden` | the device's organization isn't the run's or an ancestor of it |
| `busy` | over `max_tunnels` or the server's cap |

A LAN connection the agent couldn't make is `connection` (`unreachable`, `dns`), or `timeout`, as for direct connections. `egress` doesn't occur for routed connections. Messages name the device and the target, never credentials or bytes.

### Audit and visibility

- The server audits each tunnel: `tunnel.opened` (what it carries, run, step, connection, device, target, outcome; `database.tunnel_opened` before ADR-162) and, when it closes, bytes each way and duration. A run's step shows the route it used.
- The device keeps a local log line per tunnel: the request's IDs, target, outcome, bytes and duration, never payload.
- The device page shows **Tunnels** (on/off, allow-list size, open now, opened and refused) and a **Tunnels** switch.

## Testing

- Unit: allowlist matching (names, IPs, CIDRs, the loopback and link-local refusals), `tunnel v1` signing and checks (wrong device, wrong org, expired, replayed nonce, unknown key), frame size limits, failure mapping.
- Integration, in CI with the existing database services: an in-process gateway and broker with a real agent `net` and `core`, running `database_steps`-style tests for PostgreSQL, MariaDB, SQL Server and Valkey through a tunnel, with TLS on where the service supports it.
- Negative: another client's device refused (`forbidden`), a target outside the allowlist (`not_allowed`), a revoked device, tunnels switched off, the agent offline (fails fast, no hang), a step timeout and a cancelled run closing the tunnel on the agent, and a large result through a slow reader (memory stays bounded).
- e2e: picking **Route: Via an Agent** on a connection and Test Connection through it, against an agent the suite enrols.

## Slices

1. **T1 agent and gateway:** `[tunnels]` config, `TunnelControl`/`Tunnel` RPCs, `core`'s `tunnel v1` check, allowlist, limits, local log, heartbeat counters; the broker and `agent_tunnel_presence`; threat model update (`docs/agent-threat-model.md`: a new trust boundary for LAN connections made on Huxley's request).
2. **T2 engine:** the `via` setting and its checks, the dispatch signer for `tunnel v1`, `connect_routed`, routing for SQL Server and Redis, the `route` failure kind, pools, audit.
3. **T3 PostgreSQL and MySQL:** the local seam (Unix socket or one-shot loopback listener, decided by testing `sqlx`).
4. **T4 web and docs:** **Route** on database connections (Direct, Via an Agent, Via a Site), the device page's Tunnels card and switch, `docs/integrations.md` and `docs/agents.md`.
5. **In T1–T3 (decided):** the pushed allowlist (T1); MongoDB replica sets and HTTP stores over private endpoints, through the SOCKS5 seam (T3).
6. **Later, if asked:** runners as a tunnel far end.

## Consequences

- MSPs can run database steps against client databases without opening them to the server, using agents they already deploy, through relays and proxies too.
- The engine stays the only place database rules are enforced, and database credentials never reach a device.
- An agent with `[tunnels]` becomes a door into its network for Huxley, bounded by the local allowlist, signed requests and organization checks. A compromised server holding the dispatch key can reach any allowlisted target on any such device. That is the same trust it already has to run approved tasks, but without the approval quorum scripts need. The threat model must say so.
- A new live byte path (engine → broker → gateway → agent) and a new internal listener to deploy, monitor and secure.
- Every statement pays the extra round trips. Steps that run many small statements are slower through an agent than directly.

### TLS over a tunnel

A device always sits on a routed connection's path, so a compromised one could read anything the database's TLS doesn't protect: with `tls: require` the engine accepts any certificate, so it could read MySQL `caching_sha2_password` exchanges, SQL Server Login7 and Redis `AUTH`. A connection with `via` therefore needs TLS **`verify`**, checked when the connection is saved and again when the step runs. That covers the HTTP stores too (Cosmos DB, Table Storage, DynamoDB). The only exception is the per-connection setting `allow_unverified_tls_over_tunnel: true`. It's audited when set, recorded in every `tunnel.opened` with the TLS mode, and shown as a warning in the web app.

### Hardening (security review, 2026-12-26)

- **Stalled peers.** On the device, every write to the LAN target and to the gateway is bounded by the agent stopping, the switch, the lifetime and the idle timeout. LAN sockets set `TCP_USER_TIMEOUT` (30 seconds, Linux) and keepalives.
- **Switching off closes open tunnels.** The gateway closes a device's open tunnels within 5 seconds of its switch going off or its status leaving `active`. The device closes its own as soon as its heartbeat says so.
- **Bounded work.** Presence rows are refreshed at most every 20 seconds. The gateway never waits on a full control stream (it refuses as `busy`). Open requests are verified at most 32 at a time at the gateway and 4 at the device, and the rest are refused or dropped. The device writes one `tunnel.refused` line per code and reason a minute, with a count of the rest.
- **Nonces** are kept for 150 seconds past a request's expiry on both the gateway and the device, so a clock stepping back can't make a used one new.
- **Special addresses.** Loopback, link-local, cloud metadata (`168.63.129.16`, `100.100.100.200`, `192.0.0.192`, `fd00:ec2::254`, `fd20:ce::254`, and `169.254.169.254` as link-local) and the device's own addresses open only with an IP-literal entry in the device's **own** config. A pushed list can't name them, and never allows them. NAT64 (`64:ff9b::/96`), 6to4 (`2002::/16`) and IPv4-mapped addresses are checked as the IPv4 address they embed.
- **Signing a pushed list** shows the organization's name and every share added or removed. Drafting or uploading needs `agent:manage` at the organization's provider.
- `max_tunnels` defaults to 32: a MongoDB replica set alone holds two monitoring connections per member besides its pool.

## Decisions by the product owner (2026-12-26)

- **Route:** both a device and a site; the site is for failover (`via: agent:<id>` or `site:<id>`).
- **Allowlist:** both a local list and a list Huxley pushes, signed by the org root and checked by the device against the root it already trusts. They combine as the intersection (above): restrictive by design.
- **Approval quorum:** none. Each open is signed by the dispatch key, single use, valid for at most 60 seconds, checked against the organization, and audited.
- **First release:** includes MongoDB replica sets and private-endpoint cloud stores (Cosmos DB, Azure SQL, RDS behind a private link), as well as SQL and Redis.
- **Cross-organization use** (after the security review): a device serves its own organization's steps only, and those of organizations below it only when explicitly shared. Routed connections need TLS `verify` unless a connection opts out, audited.
