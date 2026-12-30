# Huxley Agent: threat model and protocol

This page sets out what the [Huxley Agent](agents.md) defends against and how, and the exact formats its components exchange. Read it to judge whether the agent is safe to deploy, or to review its code.

**Who this is for:** security reviewers, auditors and pen testers, and administrators who want the detail behind [The Huxley Agent](agents.md). Day-to-day use is on that page.

It has two parts: a STRIDE threat model for each component, and the wire formats (design §6.10, ADR-117, ADR-123). The cryptography lives in `crates/huxley-agent-crypto` and the formats in `crates/huxley-agent-proto`, which the agent, the gateway, the server and the `huxley` CLI all share. The external pen test reviews this document along with the code.

The rule behind everything here:

> Compromising the Huxley server (API, database, worker or agent gateway) is not enough on its own to run arbitrary code on an endpoint.

## Assets and trust boundaries

| Asset | Where it lives | Who must never get it |
|---|---|---|
| Org root private seeds | Wrapped per hardware key (offline mode) or by a KMS key under a separate identity (KMS mode) | The Huxley server, in clear |
| Approver ML-DSA-87 seeds | Wrapped under each passkey's PRF output, stored on the server | Anyone without the passkey |
| Dispatch key | Huxley server (API and worker), encrypted with the provider's data key under the KEK | Gateway, agents |
| Agent CA key | Huxley, sealed with the KEK; separate from the runner CA | Gateway (it gets only its own certificate) |
| Device identity key | TPM on Linux and Windows; otherwise a root-only file (DPAPI-encrypted on Windows). macOS uses a file until the Secure Enclave is supported | The server, other devices |
| Device KEM key | Root-only file in the core's state directory (DPAPI-encrypted on Windows) | The server, other devices |
| Script content and parameters | Database, envelopes | Other orgs' agents |
| Run secrets | Vault; sealed to one device in its envelope | Gateway, queue, other devices |

The trust boundaries are:

1. **Endpoint ↔ gateway** (internet): mTLS 1.3 with X25519MLKEM768 only, pinned gateway CA.
2. **Gateway ↔ database**: its own database login, a member of `huxley_agent_gateway` only, with grants only on the agent tables, and RLS by org. The gateway refuses to start with the server's login.
3. **Server ↔ gateway**: the server (the API, or the worker for workflow steps) signs envelopes and queues them in the database. The gateway only relays them.
4. **Browser ↔ API**: approvers and admins. The server serves the JavaScript, so this boundary can't protect the server from itself (§6.10.3.9).
5. **CLI ↔ security key** (CTAP2): root ceremonies and CLI approvals. The CLI computes and shows what it signs itself.
6. **net ↔ core** on the endpoint: a local socket or named pipe with peer credentials checked. Core trusts nothing net says.
7. **core ↔ exec** on the endpoint: a root-only socket (a SYSTEM-only pipe on Windows) that net can't open.
8. **Agent ↔ relay** (LAN, optional, ADR-138): plain HTTP `CONNECT` to a relay, an enrolled agent with relaying switched on in its local config, whose relay process (its own account, sc-251) takes the connection. The agent's TLS to the gateway (boundary 1) runs inside the tunnel unchanged, so the relay sees only ciphertext.
9. **Server ↔ gateway tunnel broker** (internal network, ADR-151): mutual TLS 1.3 with X25519MLKEM768, the server presenting a short-lived certificate from the agent CA with the URI `urn:huxley:tunnel-broker-client`, which no device certificate carries. Each call carries a `tunnel v1` request signed by the dispatch key.
10. **Agent ↔ LAN target** (optional, ADR-151, ADR-162): a TCP connection the network process makes on its LAN **on Huxley's request**, for a database step or a call to a GraphQL API. It's a new kind of boundary: the device acts as a door into its network. It opens only when the local config has `[tunnels]`, the core has checked the signed request, and the target is in the allowlists.
11. **Agent ↔ LAN hosts, scanned** (optional, ADR-158): probes the scan process sends to whole networks, and the answers it parses, **on Huxley's request**. It runs only when the local config has `[discovery]` (or `discovery.toml`), the core has checked a signed `discovery v1` job, and only for the parts of its ranges the local `allow` list covers.
12. **core ↔ scan** and **scan ↔ net** on the endpoint (ADR-158): the core's scan socket (0600, owned by the scan user, which is checked as the peer; a pipe admitting only the scan service on Windows), and the network process's results socket, which admits only the scan user. The scan process can't open the core's main socket or the relay's.

## STRIDE per component

### Endpoint agent: `huxley-agent-core` (privileged, no network)

| Threat | Example | Control |
|---|---|---|
| **S**poofing | A forged envelope or policy | Every envelope is checked against the dispatch keys listed in the current root-signed policy, and the policy against the pinned root fingerprint (`Signed::verify`). Both halves must verify |
| **T**ampering | A script swapped on disk after it's verified | The hash is checked again just before execution; each run's directory is root-only (0700), or under the SYSTEM-and-Administrators ACL on Windows |
| | Edited config that raises the ceiling | Config is writable only by SYSTEM/root. Raising the ceiling locally is allowed by design: a local admin already controls the device. A missing or unknown ceiling means `inventory` |
| **R**epudiation | "The agent never received that task" | Append-only, SHA-384 hash-chained local log of every policy and task accepted or rejected (`huxley-agent verify-log` checks it); every verdict is also reported to Huxley |
| **I**nformation disclosure | Secrets left behind after a run | Secrets are sealed to the device's KEM key, written to a file only the run account can read, wiped afterwards, and scrubbed from output |
| **D**enial of service | Huge envelopes or policies | Size caps before parsing (`MAX_PAYLOAD_BYTES`, `MAX_SIGNATURES`, `MAX_STATEMENT_BYTES`, `MAX_TASK_BYTES`); no signed payload is parsed before it's verified |
| **E**levation | A script approved as low-privilege dispatched as SYSTEM | `runAs` is part of the approval statement; the envelope's `runAs` must match it. Today the only account is `system` |
| | An `inventory` device made to run code | The ceiling is checked locally; only a root-signed policy or a local admin can raise it |

### Endpoint agent: `huxley-agent-exec` (root, network, no keys)

Scripts need the network, and anything the core starts would inherit its sandbox, so a third process runs them.

| Threat | Mitigation |
|---|---|
| The network process asks exec to run something | Exec has no listener: it connects to the core's **exec socket** (0600, root only; a SYSTEM-only pipe on Windows), which the network process can't open. It runs only what the core hands it, after the core's checks. |
| Something swaps the script on disk before it runs | The source is hashed again from disk just before the interpreter starts. |
| A compromised exec process | It can run code as root on this device, which is what it's for. It holds no keys, so it can't sign TLS, open other tasks' secrets, approve scripts or touch other devices. |
| Secrets leak through output or leftovers | Secrets sit in a root-only file, overwritten after the run, and their values are scrubbed from the output. Each run's directory is removed. |
| A runaway script | The timeout kills the whole process tree (a process group on Unix, `taskkill /T` on Windows), and output is capped. |
| A local process creating the core's pipe or the exec pipe first (pipe squatting, Windows), to pose as the core and choose what exec runs as SYSTEM | The network and exec processes check the pipe's server before talking (sc-300). It must be the process the service manager has for `HuxleyAgentCore`, or own the pipe as SYSTEM or Administrators, which a standard account can't set. The client reads the owner from its own end of the pipe, so the check works when the core runs outside the service manager (a console, a restart the service manager hasn't caught up with). Anything it can't find out refuses. On Unix the run directory is the core's own, and the clients also check that the socket's peer is root |

### Endpoint agent: `huxley-agent-net` (unprivileged, network)

| Threat | Control |
|---|---|
| A malicious gateway sending crafted data | net only forwards opaque signed objects to core; net is not root (and refuses to run as root); core caps sizes and refuses unknown fields |
| A network attacker downgrading key exchange | X25519MLKEM768 is the only group offered or accepted |
| Recorded traffic decrypted later | ML-KEM in TLS, plus ML-KEM-1024 sealing for secrets inside envelopes |
| Impersonating core on the local socket | Peer credentials checked on both ends (SID or uid) |
| Stealing a device's identity key (to impersonate it) | With a TPM, the key is made in it and can't leave it: on Linux a `fixedTPM` primary key under the owner hierarchy (`/dev/tpmrm0`), on Windows a non-exportable Platform Crypto Provider key. Without a TPM, when the Linux owner hierarchy has a password, and on macOS until the agent is signed for the Secure Enclave, it's a root-only file (DPAPI-encrypted on Windows). A device enrolled with its TPM stops rather than accept a different key |
| A compromised net using the identity key | The key stays in core; net presents the certificate, and core signs only TLS 1.3 client `CertificateVerify` messages (64 spaces, the client context string, a SHA-256 or SHA-384 transcript hash), refusing and logging anything else |
| A compromised net feeding core a certificate or CA | Core accepts a certificate only if it chains to a CA trusted now, carries this device's identity key, and names this device and an organization; a new CA bundle only if it shares a CA with the current one |

### Agent relay

A relay (ADR-138) is an enrolled agent with `[relay]` in its `agent.toml`: its relay process listens on the LAN and forwards `CONNECT` tunnels to its own configured gateway, without terminating TLS. The relay process runs under its own account (`huxley-agent-relay`, `_huxleyagentrelay`, `NT SERVICE\HuxleyAgentRelay`), apart from the network process (sc-251). It can't open the core's socket or pipe, and reads none of the agent's files; it talks only to the network process, over a relay socket that admits only the relay's account. The network process tells it where to listen, the gateway's address, and whether it may forward, and takes back only its connection counts, which go into the heartbeat.

| Threat | Example | Control |
|---|---|---|
| **S**poofing | A rogue relay (or a LAN attacker answering on the relay's address) posing as the gateway | It can't: the agent's TLS handshake inside the tunnel checks the gateway certificate against the CA pinned at install, and the gateway checks the device's client certificate. A fake relay can only fail the connection |
| | A relay claiming to be another relay | The `Huxley-Relay` header the agent reports is attribution only, never used for a security decision |
| **T**ampering | A relay changing bytes in the tunnel | TLS 1.3 record authentication fails and the connection drops; tasks, policy and updates are signed end to end anyway |
| | A relay used to reach other hosts (an open proxy) | The relay answers `403` unless the `CONNECT` target is exactly its own configured gateway `host:port`, and connects nowhere else; it doesn't chain to other relays |
| **R**epudiation | "No device used that relay" | Agents report the relay in each heartbeat (`via_relay`); the relay logs each connection's source, outcome, byte counts and duration, never payload |
| **I**nformation disclosure | A compromised relay recording traffic | It sees ciphertext (X25519MLKEM768 key exchange, so recordings stay safe against a future quantum attacker), the `CONNECT` line (the gateway's name), timing, sizes and the source addresses of the devices using it |
| **D**enial of service | A relay dropping or delaying traffic | Not prevented: that's what a relay can always do. Agents fall back to the next relay, the proxy, or a direct connection, as their config allows |
| | A connection flood against the relay | At most `max_connections` (512) tunnels, `max_per_source` (16) per source address, an optional `allow` list of source networks, a 4 KiB request head read within 10 seconds, and an idle timeout (300 seconds) |
| **E**levation | A LAN attacker exploiting the relay listener | It runs in the relay process: unprivileged, under its own account, holding no keys, and unable to reach the core, so it can't get TLS handshakes signed or act as the device towards the gateway. It parses only one bounded request head before copying bytes blindly. A compromised relay process can forward or drop tunnels (as below) and send the network process made-up counters, which only change the numbers Huxley shows |
| | A compromised relay process attacking the network process | The relay socket carries one request type (counters, length-prefixed JSON, unknown fields refused); the network process answers with what to do and nothing else |
| | Another local user posing as the network process to the relay (Unix) | The relay checks that the relay socket's peer is the network process's uid, and that it isn't running as that uid itself |
| | A local process creating the relay pipe before the network service does (pipe squatting, Windows) | The relay pipe's access list names only SYSTEM and the two services, but that doesn't stop another account from creating a pipe of the same name first. So the relay process asks the pipe for its server's process ID and talks only if it's the one the service manager gives for `HuxleyAgentNet` (sc-288), or if the network service's SID owns the pipe, which no other account can set (sc-300) |
| | The relay process's own route to the gateway (sc-288) | It uses the network process's proxies (never its relays: relays don't chain), then direct if allowed. For a configured proxy with Basic credentials, the network process passes the `Proxy-Authorization` value over the relay socket, so a compromised relay process learns that proxy's credentials. It still can't reach the core or anything but the gateway through the proxy it was given. Use a proxy account with no rights beyond reaching the gateway |
| | Negotiate and NTLM on the relay's route (sc-300) | Only for the configured `proxy` (never a system proxy, never with `proxy_negotiate = false`), as for the network process. With `proxy_username`/`proxy_password`, the relay process gets them, so it can make NTLM and Kerberos tokens as that account (on Linux and macOS, a ticket from the password, sc-320): no new secret, since it already holds the same password as the Basic header, but a compromised relay process could use the account wherever it's valid on the network. Use an account that can only use the proxy. Without them it authenticates as its own account: the computer account on a Windows domain (any service on the machine can already do that), or the Kerberos identity given to the relay's user on Linux and macOS (give it a principal of its own, not the network service's keytab) |
| | Turning any device into a relay remotely | Relaying is switched on only in the local `agent.toml`; Huxley can switch a relay off but never on. A revoked, quarantined or disabled relay stops forwarding at its next heartbeat |
| | A pushed relay list (sc-249, or a site's, sc-288) that points devices at an attacker's relay, set by a compromised server or a rogue administrator | A list is only an order to try connections in: TLS inside the tunnel still checks the pinned CA, so the attacker's relay gets what any relay gets (ciphertext, timing, source addresses). The config's own relays and the direct route come first, the core accepts at most 16 `host:port` entries, setting or removing a list needs `agent:manage` at that organization (the site's, for a site list) and is audited, and `pushed_relays = false` opts a device out |

### Tunnels to the LAN (ADR-151, ADR-162)

An agent with `[tunnels]` in its `agent.toml` keeps a control stream open on its gateway connection. The Huxley server opens a database step's connection through it, or a call to a GraphQL API whose connection has `via` (queries, mutations, subscriptions, Test, schema reads and the API's actions; ADR-162): the server signs a `tunnel v1` request with the provider's dispatch key, sends it to the gateway replica holding the device's control stream, and the agent's network process connects to the target on its LAN and copies bytes. The engine keeps its drivers and the credentials (database logins; a GraphQL connection's bearer token, API key or OAuth access token); with TLS on (it should be), the gateway and the agent see only ciphertext. The agent and the gateway treat every tunnel alike: same signed request, same organization and share checks, same allowlists. Neither knows what the bytes are.

| Threat | Example | Control |
|---|---|---|
| **S**poofing | Someone on the internal network calling the broker as the server | The broker requires a client certificate from the agent CA with the server's URI (`urn:huxley:tunnel-broker-client`); device certificates can't carry it (the gateway sets every device certificate's names). And each call needs a request signed by a dispatch key the gateway can't sign with |
| | A device answering another device's tunnel | The gateway pairs an agent's `Tunnel` call with a waiting open only if the request named that device (from its certificate); others are refused and logged |
| **T**ampering | A gateway changing a request's target | The target is inside the signed request; the core checks the signature before the network process sees the target. The gateway can drop or delay a tunnel, never redirect it |
| | Changing bytes in the tunnel, or a compromised device reading credentials | A routed database connection needs TLS `verify` (checked on save and at run time; cloud stores' HTTPS too). The engine then checks the database's certificate, so the device and the gateway carry only ciphertext they can't read or change. Without `verify` (`require` accepts any certificate) a device could read MySQL `caching_sha2_password` exchanges, SQL Server Login7 and Redis `AUTH`. The only way round it is a per-connection `allow_unverified_tls_over_tunnel: true`, which is audited when set or cleared (`connection.tunnel_opt_out_set`), recorded in each `tunnel.opened` with the TLS mode, and shown as a warning |
| | The same for a GraphQL API (ADR-162) | A routed GraphQL connection's URL must be `https` (or `wss`), checked on save and on every call (the integration's URL can change after). The engine checks the server's certificate as for any request, and the credentials and data travel inside that TLS from the engine to the real host. Over `http`/`ws` a device could read the bearer token, API key or OAuth access token, and change answers. That needs the per-connection `allow_http_over_tunnel: true`, for lab or legacy servers: audited when set or cleared, recorded in each `tunnel.opened` (`tls: http`), and shown as a warning. A routed client follows no redirects, so a server can't send the credentials elsewhere |
| **R**epudiation | "Huxley never reached that server" | The server audits each tunnel (`tunnel.opened`, `tunnel.closed`: what it carries, `database` or `graphql`, run, step, connection, device, target, bytes, duration); the gateway records `agent.tunnel_closed` and `agent.tunnel_refused` itself; the core logs every request it allows or refuses, and how each tunnel ended, never payload. The run and step are in the signed request (sc-370), so the gateway's events and the device's log name the same step as the server's audit, and the gateway can't change them. A pooled session reuses the tunnel the step that opened it is recorded against; a pooled `MongoDB` or HTTP-store client's new tunnels carry the step using it then |
| **I**nformation disclosure | The allowlist revealing the client's network | Heartbeats carry only the allowlists' sizes. A pushed allowlist is per client: only that client's devices get it |
| | A gateway reading database traffic | Ciphertext with database TLS (`verify` or `require`); in clear without it. Credentials go only inside the database protocol, never to the device |
| **D**enial of service | A busy workflow taking every tunnel | `max_tunnels` (32) per device, an engine-wide cap per device, a 15-second open limit, the idle timeout (120 seconds) and the longest lifetime (900 seconds). HTTP/2 flow control on each tunnel's stream bounds memory: nobody reads faster than the other side takes. A side that stops reading can't hold a tunnel: the gateway gives up a send after 60 seconds or at switch-off, the device at its idle timeout, deadline or switch-off, and the LAN socket has a 30-second TCP user timeout |
| | A LAN target or the gateway that stops reading | Every write on the device is bounded by the idle timeout, the lifetime, the switch and the agent stopping. LAN sockets set `TCP_USER_TIMEOUT` (30 seconds) and keepalives. The gateway never waits on a full control stream |
| | A flood of open requests | Signature checks run at most 32 at a time at the gateway and 4 at the device; the rest are refused or dropped. Presence rows are refreshed at most every 20 seconds. The device logs one `tunnel.refused` line per code and reason a minute, with a count of the rest |
| **E**levation | Reaching arbitrary hosts through a device | Tunnels open only with `[tunnels]` in the local config. The target must be allowed by the local `allow` list and by the pushed list when there is one (both, never either). A name entry matches only that name; an address entry must cover every address a name resolves to; loopback, link-local, cloud metadata (`168.63.129.16`, `100.100.100.200`, `192.0.0.192`, `fd00:ec2::254`, `fd20:ce::254`) and the device's own addresses need an IP-literal entry in the device's own config (a pushed list can never allow them); NAT64, 6to4 and IPv4-mapped addresses are checked as the IPv4 address they embed; unspecified, multicast and broadcast addresses never open. The name is resolved once, and only the checked addresses are dialled |
| | Replaying a captured open request | Each request is valid for at most 60 seconds, names one device and organization, and carries a nonce the core keeps until 150 seconds after it expires (in its state, so across restarts, and past a clock stepping back); the gateway keeps its own nonce list too |
| | Using another organization's device, or an MSP's device to reach the MSP's network | A device serves only its own organization's steps, and those of organizations below it it's explicitly shared with (`agent:manage` at the device's organization, audited). An ancestor isn't enough, because routing skips egress. The request names the step's organization. The server and the gateway check the share table (the gateway through `huxley_org_within`, with no read access to organizations). The core checks it against its local `shared_with` and the root-signed allowlist's per-device `shares`, so a compromised server can't share a device by itself. Saving `via` also needs `agent:read` at the device's organization |
| | A compromised server holding the dispatch key | It can reach every allowlisted target on every device with `[tunnels]`, without an approval quorum (decided for ADR-151: the local allowlist is the client's consent, and the database's or API's own credentials still apply). It can't widen an allowlist: a pushed list needs the offline root, and only ever narrows a local one |
| | A pushed allowlist widening access | The core takes a pushed list only if the pinned root signed it, for this device's organization, with a higher version than the one it holds. With a local list, the pushed one only narrows it. A device with `[tunnels]` and no local `allow` follows the pushed list alone (the local administrator chose that by leaving `allow` out); `accept_pushed = false` ignores pushed lists |
| | An old (broader) pushed list replayed to a device that lost its state | A reinstall keeps the state folder; deleting it, or a new install on the same machine, leaves the core holding no list, so any version the root ever signed would verify. The gateway's heartbeat names the newest version it serves, and the core keeps that as a floor in its state (sc-370): it refuses any older list, and opens no tunnel until it holds one at least that new, so a stale list can't decide in the meantime. This covers a stale replica or cache, and a device wiped while the server was sound. It doesn't stop a compromised server at the moment a device starts over: the floor comes from the same server as the list, and nothing on the device survives its state being deleted (a TPM NV counter would; see Residual risks). Such a server already holds the dispatch key, and a replayed list still only narrows the device's local one |
| | A pooled database session outliving a device's access | Pooled sessions are keyed by route and by the device their tunnel goes through, so two routes to the same target never share one. A step takes a pooled routed session only through a device the route may use then (active, tunnels on in Huxley, shared with the step's organization); otherwise it opens a new tunnel, with every check, or fails |
| | Routed GraphQL calls skipping the server's egress policy | They do, by design (ADR-162): the API is on the client's network, and the device's allowlist decides instead, as for databases. Only a GraphQL API connection can have `via`; a step with its own URL (`graphql.request` or `http.request` with `url`) can't, and OpenAPI and MCP connections refuse it, so a workflow can't choose where a tunnel goes. The URL comes from the integration or the connection, set by their managers (`connection:manage`, and `agent:read` where the device or site is) |
| | Huxley switching tunnels on remotely | It can't: only `[tunnels]` in the local config turns them on. Huxley can switch a device's tunnels off (`agent:manage`, audited). The gateway then closes its open tunnels within 5 seconds, and the agent closes them too and refuses new opens |

### Agent gateway

| Threat | Example | Control |
|---|---|---|
| Spoofing | A stolen device certificate | Short-lived (7-day) certificates bound to device and org; revocation checked on every call; a new enrolment whose identity key or hardware facts match a device already in the org is quarantined |
| | An agent certificate used against the runner gateway | Separate CAs (the agent CA is ECDSA P-384, rotated yearly); neither gateway trusts the other's CA |
| Tampering | Inventory claiming another device or org | Device and org come from the certificate only, never from payload fields |
| Repudiation | | Every enrolment, approval, certificate, revocation and rejected task is in Huxley's audit log, and so in its SIEM stream when one is set up |
| Information disclosure | A gateway compromise reading secrets | The gateway's database role can't read users, the vault, workflows, the audit log or the dispatch key; run secrets are sealed to devices |
| Denial of service | A device flood | Enrolment tokens expire and have a use limit; new devices wait for approval; at most 1,024 TLS handshakes at once; inventory at most 12 an hour per device; payload caps. There are no per-org or per-IP rate limits yet |
| Elevation | A compromised gateway running code on endpoints | It can't sign envelopes (no dispatch key) or policy (no root). The most it can do is withhold or replay messages, and replays fail on nonce and expiry |

### Server (dispatch)

| Threat | Control |
|---|---|
| A stolen dispatch key | It can only sign envelopes for scripts that already have valid approvals, for the approved account, within the device ceilings. It expires after a year and is renewed through the policy, which lists the current dispatch keys |
| A mass run by a compromised technician account | Blast-radius guard: a passkey confirmation for a run on more than 25 devices or more than one client, or that takes the person past 100 devices in 15 minutes; never more than 1,000 devices; standing approvals for workflows are per version and expire (90 days by default, at most 365) |
| Parameters used for injection | Parameters are typed JSON checked against the approved schema, passed as a file, never spliced into code |

### Signing flows (root and approvals)

| Threat | Control |
|---|---|
| The server showing one policy and signing another | Root ceremonies only in `huxley-root`, offline with no network calls, which checks the current policy against the root, shows a diff marking security-relevant changes with `!`, and signs locally |
| The server swapping what an approver approves | Quorum, client co-approval, CLI approvals (origin `huxley-cli:`, which agents can require), after-the-fact visibility in the local log and the portal |
| An ad-hoc approval reused for another run, device or input | The approval covers the source hash, exact parameters, listed devices, account and expiry (at most 24 hours); each device remembers it until it expires and runs it once; ad-hoc needs the installed ceiling, the root-signed policy and the client's own switch all on |
| A quantum attacker forging an approver's signature from the public key in the policy | Hybrid approvals: WebAuthn + ML-DSA-87, both required by default |
| A stripped post-quantum half | An approver with a PQ key listed must always produce it; a missing half fails even when the policy allows classical approvals |
| A lost root key | At least two hardware keys (`huxley-root init --keys`, more with `add-key`), or redeploying config with a new root through MDM/GPO/RMM. Shamir shares are planned, not built |
| A stateful-signature state reused across copies | SLH-DSA is stateless (ADR-123) |

### Update channel (A3)

| Threat | Control |
|---|---|
| A malicious update to every agent | TUF with an offline hybrid root; targets, snapshot and timestamp roles; rollback, freeze and mix-and-match protection |
| A quantum attacker forging update metadata | Every TUF role key is hybrid |
| An installer swapped in transit | A detached `ed25519+ml-dsa-87` release signature (`.hxsig`), checked by `huxley agent verify`; OS code signing (Authenticode, Apple Developer ID) once the project's certificates exist, as packages are unsigned until then. Agents updating themselves trust only the TUF metadata |
| A compromised gateway or network process offering a bad release | The core verifies the metadata from the root pinned at install, takes only a listed release for its own platform and newer than itself, and checks the file's length and SHA-384; the network process only carries bytes |
| A compromised gateway withholding updates | Not prevented: it can delay a release, but never substitute or downgrade one, and replayed old metadata expires (freeze protection) |
| An installer stopped half way by the restart it causes | The exec process starts it apart from itself (its own systemd unit, process group or detached process) |
| An implementor's re-signing used to launder a modified build | `huxley agent sign` re-signs only a file listed in the upstream repository (checked from a pinned root) or carrying the upstream release signature; the re-signed file differs from the official build only by its signature |
| A provider's own repository served to another provider's devices | Each device verifies only the repository its pinned update root signs; the gateway picks `providers/<id>/` by the device's own provider |

### Proxies

The agent can reach the gateway through an HTTP `CONNECT` proxy (sc-248): one in `agent.toml`, `HTTPS_PROXY`, or the OS settings (Windows WinHTTP, PAC and optional WPAD; macOS system proxy and PAC through CFNetwork).

| Threat | Example | Control |
|---|---|---|
| A hostile proxy (a spoofed WPAD answer, a poisoned PAC file, a wrong `HTTPS_PROXY`) reading or changing traffic | It can't: the agent's TLS to the gateway runs inside the tunnel and checks the pinned CA, as through a relay. It can drop the connection, and see the gateway's name, timing and sizes |
| Proxy credentials sent to the wrong proxy | The `proxy_username`/`proxy_password` from agent.toml go only to the configured `proxy`, never to one found in the environment or the OS settings. WinHTTP is told not to send the machine's own credentials (`fAutoLogonIfChallenged` off). WPAD is off unless `proxy_auto_detect = true` |
| Proxy credentials read from disk | They sit in agent.toml beside the enrolment token; the core warns if the file is world-readable on Unix (Windows keeps the folder to SYSTEM and admins). The network process gets the `Proxy-Authorization` value from the core, never logs it, and Debug output hides it |
| A credential smuggling extra headers into the `CONNECT` | Control characters in the username, password or header value are refused |
| The machine's own identity used against the wrong proxy (Negotiate and NTLM, sc-288) | Only the configured `proxy` gets Kerberos or NTLM tokens, never a proxy from `HTTPS_PROXY`, the OS settings or WPAD: an NTLM exchange with a planted proxy could be relayed to another server as this machine. A Kerberos ticket names the proxy's service (`HTTP/<proxy host>`), so it's no use to anyone else. `proxy_negotiate = false` turns it off |
| A forced `407` downgrading Kerberos to NTLM (sc-360) | Once the agent has sent a Kerberos token, it keeps to Negotiate: a `407` in answer (from the proxy, or anything that can answer for it) fails the connection, and NTLM isn't tried, on that connection or a new one. NTLM is used only when no Kerberos ticket can be got at all, before anything is sent. The error names the service principal and the clock as things to check, never the tokens |
| A hostile PAC file (macOS) attacking the agent | The network process fetches it with no credentials, at most 1 MiB in 10 seconds, and CFNetwork runs it in a child process (`huxley-agent pac-eval`) that holds nothing, is killed after 15 seconds, and whose answer is read for at most 64 KiB. All it can choose is a route, which TLS to the pinned CA makes harmless |
| A hostile proxy's tokens attacking the parser | The agent reads at most 4 KiB of head and 64 KiB of body per `407`, and at most four round trips; the tokens go to SSPI or GSSAPI as opaque bytes. GSSAPI runs in the network process, which holds no keys. The agent's own NTLMv2 (Linux and macOS with a password, sc-300) bounds-checks every length and offset in the proxy's challenge and fails rather than panics |

### Network discovery (ADR-158)

An agent with `[discovery]` in its config (or `discovery.toml` beside it, written by `huxley-agent setup` at install) runs a fifth process, `huxley-agent scan`, under its own account (`huxley-agent-scan`, `_huxleyagentscan`, `NT SERVICE\HuxleyAgentScan`). The server signs a `discovery v1` job with the provider's dispatch key. The gateway hands it to the network process at a check-in, which passes it to the core. The core checks it and hands the scan process only what it accepted, over the scan socket. The scan process probes, then gives its results to the network process in pieces, which pushes them to the gateway, where they're matched as any discovery results are.

| Threat | Example | Control |
|---|---|---|
| **S**poofing | A gateway, or someone on its network, handing a device a made-up job | The core takes only jobs signed by a dispatch key in the pinned-root-signed policy, for this device and organization (both from its own state), valid now and for at most an hour |
| | Another local user posing as the core to the scan process, or as the scan process to the core or the network process | Unix: the core's scan socket is 0600 and owned by the scan user, and the core checks the peer is that uid; the scan process checks the results socket's server is the network process's uid; the network process admits only the scan uid. Windows: the pipes' access lists name SYSTEM and the two services, and the scan process checks each pipe's server is the core's or the network service's process (as for the relay, sc-288) |
| **T**ampering | A gateway widening a job's ranges, ports or rate | They're inside the signed job. The core cuts the ranges down to the local `allow` list minus `exclude`, and caps the rate, duration and concurrency at the local settings. A gateway can drop or delay a job, never change it |
| | A compromised scan process sending made-up results | Possible: it can report hosts that don't exist. Results are strict JSON (unknown fields, oversize pieces and pieces after the last refused), go through the review queue, and never change an asset without a match rule or a person. The gateway role can only add pieces, never change a scan's job or status beyond the device's own report |
| | A device on the LAN lying in its LLDP, CDP or forwarding tables to draw made-up links (to hide where it is, or tie two assets together) | Possible: links are what switches and routers say. They're only drawn to devices and MAC addresses in the same organization's discovery, never cross organizations, and only change `connects_to` relationships discovery made itself (`source = huxley_discovery`); a pair someone related by hand is left alone, and people's relationships are never written. Links a reporter's newest table no longer shows are dropped, and mirrored relationships go when the link isn't seen for 7 days |
| **R**epudiation | "Huxley never scanned that network" | The core logs each job accepted (with the networks it was cut down to) or refused, and each scan's end, in the local hash-chained audit log; the server audits `discovery.scan_requested`; the scan's record keeps the ranges asked for and those refused |
| **I**nformation disclosure | The allow list revealing the client's network | The heartbeat carries only whether discovery is configured and the lists' sizes, never the entries |
| | Results reaching another organization | The gateway stores results only for a scan of the reporting device (from its certificate), in that scan's organization (RLS); the scan's results go to that organization's discovery only |
| **D**enial of service | Huxley, or a compromised server, using a device to flood its network | Every probe shares one token bucket (no burst) at the lower of the job's rate and the local `max_rate_pps` (default 50, at most 1000); at most `max_concurrency` probes wait at once and `max_hosts` addresses per scan; a scan stops at `max_duration_secs`; one scan runs at a time. TCP probes connect and close, reading nothing; addresses off the attached subnets that haven't answered get the first four ports only. The mDNS and SSDP searches go only to the subnets the device is attached to that the ranges overlap, with a multicast TTL of 1 (they never cross a router): one SSDP search per subnet, and at most 48 mDNS service types browsed for about six seconds; NetBIOS asks only hosts already found, twice at most |
| | SNMP turning a device into a flood source | SNMP requests take turns from the same rate limit as every probe: one request at a time per host, at most 16 hosts at once, 25 rows a request, three tries each. It sends GET and GETBULK only, never `SET`, so it can't change a device |
| | A host on the LAN answering with junk to crash the scanner | The scan process parses little: ICMP echo replies (sequence numbers only), TCP connect outcomes, with `httpHead` bounded HTTP responses (32 KiB and 3 seconds each, the TLS handshake included on HTTPS ports, where rustls takes any certificate and reads no files; at most 3 redirects, followed only to the job's ports on the same address or another address the scan probes anyway (inside its ranges as the device's config cut them down, never its own addresses; sc-421), never to a host name: the `Server` header, the page title, the last URL asked, and whether the device offered only TLS older than 1.2), and the service probes' answers: mDNS records (the `mdns-sd` crate's parser), SSDP answer heads (8 KiB) and device descriptions (64 KiB, refused if they have a DTD, so no XML entity is ever expanded), NetBIOS node-status answers, and SNMP responses (BER, in `snmp2`; fuzzed in CI, `crates/huxley-agent/fuzz`), of which it keeps only the allowlisted OIDs, at most 1 KiB of each value and 10,000 values a host. The SSDP and NetBIOS parsers are hand-written, bounds-checked, capped, property-tested and fuzzed (`crates/huxley-agent-proto/fuzz`). Answers from addresses outside the scan's ranges are dropped unread. The neighbour-table parsers read the device's own tables. A crash restarts the process; the core logs the scan as lost and takes new jobs, and the gateway marks it timed out once its time is up |
| | An SSDP answer pointing the scanner somewhere else (`LOCATION` to another host, a name, `file:`) | A description is fetched only over plain HTTP from an IP literal that is the answering device's own address, inside the scan's ranges; nothing is looked up by name. One fetch per device, at most four at once, each a turn from the rate limit, 4 seconds and 64 KiB |
| **E**levation | Huxley switching discovery on, or widening it, remotely | It can't: only the local config turns it on and says where. The signed policy must switch it on too, and the client's own switch; a policy without them makes the core refuse every job, even one signed earlier |
| | Scanning the internet, or the device itself, through a device | Public ranges need `allow_public = true` in the local config. Loopback, link-local, multicast and the device's own addresses are never probed; IPv4 networks wider than `/16` and IPv6 wider than `/112` are refused |
| | Replaying a captured job | Each job names one device and organization, expires within an hour, and carries a nonce the core keeps in its state until after the job expires, so across restarts |
| | A LAN attacker exploiting the scanner's parsers | The scan process runs unprivileged under its own account, holds no keys, reads no config or state, and can't reach the gateway, the core's main socket or the relay. It refuses to run as root, the network user or the relay user. On Linux it confines itself further: seccomp refuses every socket family but IP, netlink and Unix (no raw or packet sockets), `io_uring`, and running programs; Landlock lets it read only `/proc/net`; the unit adds `RestrictAddressFamilies`, `NoNewPrivileges` and no capabilities. A compromised scan process can send probes at its rate limit and made-up results, and nothing more |
| | A compromised server holding the dispatch key | It can ask any device with discovery on to scan its allowed networks, at its local rate limit, as often as one scan at a time allows. It learns what's on those networks, which is what discovery is for. It can't widen the networks or the limits |
| | A client's people scanning the provider's network | A profile's collectors must be its own organization's agent devices, checked when it's saved and again for every scan; a provider's device is never a client's collector, shared or not. Scanning with a device directly (`POST /api/v1/discovery/scans`) needs `discovery:manage` at the device's own organization. Profiles are made and changed with `discovery:manage` at their organization, and every change is audited |
| | The MSP's schedule overriding a client that said no | The client's portal off switch (`portal.agent:manage`) is checked server-side before any job is signed, again when a device asks for one, and by the nightly workflow's profile list (`allowed: true`); switching it off rejects scans not yet started at once. The next signed policy then carries it to the devices, which refuse jobs themselves. A scan already running finishes |
| **I**nformation disclosure | SNMP credentials leaking | A profile's credentials are vault items of the client or its provider; adding one to a profile needs `vault:reveal` where it is. Each scan reveals them (logged and audited, with the scan and the collector as the reason) and seals them to the collector's own KEM key, bound to the scan's id; the signed job names their slots and carries their digest, so a gateway can't swap them. The server forgets them once the device takes the job, and a job handed on is sealed afresh for the next collector. Only the core opens them; it hands them to the scan process over the scan socket for that scan only. They're never written to disk, logged, or put in results or events |
| | SNMP credentials sent to a device | **They're exposed to that device's scan process**, and so to anyone who controls it or the core while it scans: it must present them to the hosts it asks. A v2c community crosses the LAN in the clear, as SNMP v2c always does; use v3 with privacy where the devices allow it. Give a profile credentials that are read-only on the devices (an SNMP view, a read-only community or user), and that the collector's own organization or its provider owns |
| | A collector that never takes its job, stalling discovery | A profile's scan not taken within `pickupSecs` goes to the profile's next ready collector (signed afresh, for that device only), once per collector; the old job is marked expired and the gateway takes no reports or results for it. A device that already fetched the old job may still run it within its hour, so two collectors can scan the same networks once. Both are within their own allow lists and rate limits |

### Residual risks (stated, not solved)

- An attacker who holds the server can wait for a legitimate browser approval and swap what it covers. The mitigations above reduce this risk, but don't remove it.
- An attacker who controls both the server and its KMS access can sign policies in KMS mode. That's why offline mode is recommended.
- A device installed while the server is compromised can be given an attacker's root. To avoid this, deploy the root fingerprint through the MSP's own channel and check it out of band.
- The server-side guards (blast radius, quotas) don't hold against a compromised server.
- The Windows pipe checks (the core's and exec pipes, sc-300; the relay pipe, sc-288) are tested in CI on a Windows runner, with pipes from one process. They still need a check on a real device with the services installed: a squatter in another session, and the core started from a console as SYSTEM. The steps are in the [manual test plan](https://github.com/usehuxley/huxley/blob/main/docs/agents-testing.md).
- Kerberos and NTLM proxies are tested against Squid with a throwaway MIT KDC and against pyspnego's NTLM acceptor (the "Agent proxy interop" CI workflow), not yet against Active Directory, a Windows-domain proxy, or Squid with Samba. Those are in the [manual test plan](https://github.com/usehuxley/huxley/blob/main/docs/agents-testing.md) too.
- The relay process holds the configured proxy's credentials (the Basic header, and for Negotiate and NTLM the username and password, sc-300), which it needs to forward through that proxy. It's the LAN-facing process, so a flaw in it exposes them: use a proxy-only account.
- Proxy authentication is tested against a real Squid with Basic in CI, and with Kerberos (`negotiate_kerberos_auth`) against a throwaway MIT KDC as an opt-in local test (sc-300). It isn't yet tested against Active Directory or a Windows-domain proxy, NTLM is tested against pyspnego's acceptor rather than a proxy, and macOS is tested only in CI.
- On Linux and macOS, `proxy_username` and `proxy_password` work for Kerberos only where GSSAPI can get a ticket from a password (MIT Kerberos, sc-320); elsewhere Negotiate uses GSSAPI's default credentials. With a username, Kerberos is tried before NTLM, which is used when no ticket can be got (sc-335). A wrong password then counts against the account for both, at most once a minute for Kerberos.
- Linux doesn't evaluate PAC files, and macOS doesn't do WPAD: set `proxy` there.
- Tunnels (ADR-151) give a server holding the dispatch key a way to every allowlisted target on a device with `[tunnels]`, without an approval quorum. Keep allowlists narrow, and use database TLS with `verify`.
- A tunnel to a database without TLS, or to a GraphQL API over `http` (its connection opted out), crosses the gateway in clear (inside the gateway's own TLS hops).
- A device whose state is deleted starts with no pushed tunnel allowlist. Its floor (the gateway's newest version) comes from the server, so a server compromised at that moment could hand it an old root-signed list. Only a counter the device can't wipe, such as a TPM NV index, would close this; the list still only narrows the device's local one. This is an accepted risk (sc-383): a reinstall keeps the state folder, so the floor is lost only when someone deletes it on purpose. A TPM NV counter for the floor is planned alongside the hardware-key work (sc-389).
- The same gap applies to the policy, and it's broader. A device whose state is deleted holds no policy, so it takes any policy the pinned root ever signed, the oldest included. A server compromised when the device starts over could hand it an old policy, which brings back the dispatch keys, suites and settings that policy listed, and drops any approvals revoked since. Such a server already holds the current dispatch key, so the extra harm is in what the old policy allowed. This is an accepted risk too (sc-383). To limit it, destroy the private half of a dispatch key once it's rotated out, and re-enrol a wiped device only once you trust the server. The TPM NV counter (sc-389) would cover the policy version as well.
- Network discovery (ADR-158) lets a server holding the dispatch key map the networks a device allows, without an approval quorum. Keep `allow` to the networks you mean to discover, and the rate low.
- Windows has no seccomp or Landlock equivalent: there the scan process relies on its own virtual account, and its firewall rule lets mDNS answers in on UDP 5353 from the local subnet. Its ICMP, neighbour-table and connect calls go through `huxley-agent-netwin`, a small crate with `unsafe` code (each block documented, built and tested on the Windows CI runner).
- The mDNS querier joins the mDNS group when it starts, before it's limited to the interfaces on the scan's ranges, so the system may send a multicast group report (IGMP or MLD) on the device's other interfaces once per scan. No query goes out on them.
- A compromised relay that ignores being disabled keeps forwarding. It gains nothing by it (it still sees only ciphertext it can't change), but Huxley can't force it to stop: revoke the device and remove the relay from the agents' config.

## Protocol

### Suites

| Suite ID | Classical | Post-quantum | Used for |
|---|---|---|---|
| `ed25519+slh-dsa-sha2-256s` | Ed25519 | SLH-DSA-SHA2-256s | Org root (offline), TUF root |
| `p384+slh-dsa-sha2-256s` | ECDSA P-384/SHA-384, DER | SLH-DSA-SHA2-256s | Org root in a KMS without Ed25519 |
| `ed25519+ml-dsa-87` | Ed25519 | ML-DSA-87 | Dispatch key, TUF online roles, releases |
| `webauthn+ml-dsa-87` | WebAuthn assertion (ES256, ES384, RS256 or EdDSA) | ML-DSA-87 | Approvals |
| `x25519+ml-kem-1024` | X25519 | ML-KEM-1024 | Secrets sealed to a device |

**Hybrid signatures.** Both halves sign `huxley-agent\n<label>\n<suite>\n<payload>`. The signature bytes are `u16 BE length of the classical half ‖ classical ‖ post-quantum`. A verifier computes both halves, then fails if either fails.

**Public keys** are both halves concatenated (32 or 97 bytes of classical key, then the PQ key), carried as `{"suite", "key": base64url}`.

**Fingerprints** are `hxaf_` + base64url(SHA-384(`huxley-agent\nfingerprint <kind>\n<suite>\n<public bytes>`)), with kind `signature`, `kem` or `approver`. People compare them as 24 groups of four hex digits.

### Signed objects

```json
{ "label": "policy v1" | "envelope v1" | "tunnel v1" | "discovery v1" | "release v1" | "tuf root v1" | "tuf timestamp v1" | "tuf snapshot v1" | "tuf targets v1",
  "payload": "<base64url of the exact signed bytes>",
  "signatures": [ { "key": "hxaf_…", "suite": "…", "sig": "<base64url>" } ] }
```

The verifier checks the label first, then that each **required** key has a valid signature with an **allowed** suite. Only then does it decode the payload. Unknown fields are refused. Payloads are capped at 4 MiB and signatures at 16.

### Policy (payload of a `policy v1` object, signed by the org root)

```json
{ "version": 42,                         // monotonic; a lower or equal version is refused
  "org_id": "…",                         // the provider organization the root belongs to
  "root": { "suite": "…", "key": "…" },  // the key that must have signed this
  "next_root": { … } | null,             // during rotation: both must sign
  "issued_at": 1796000000,               // Unix seconds
  "suites": {                            // accepted per role; anything else is refused
    "root":     ["ed25519+slh-dsa-sha2-256s", "p384+slh-dsa-sha2-256s"],
    "dispatch": ["ed25519+ml-dsa-87"],
    "approval": ["webauthn+ml-dsa-87"],
    "kem":      ["x25519+ml-kem-1024"] },
  "dispatch_keys": [ { "key": { "suite": "…", "key": "…" }, "not_after": 1827000000 } ],
  "approvers": [ { "id": "…", "name": "…", "key": <ApproverKey>, "client_org_id": null } ],
  "approvals": {
    "require_post_quantum": true,
    "origins": ["https://huxley.example.com", "huxley-cli:"],
    "rp_id": "huxley.example.com",
    "quorum": { "default": 1, "author_may_approve": true },
    "cli_only_scripts": [],
    "cli_only_adhoc": false,
    "client_quorum": { "<client org id>": 1 },
    "client_rp": { "rp_id": "portal.example.com", "origins": ["https://portal.example.com"] } | null },
  "revoked_approvals": ["<approval digest, base64url>"],
  "ceilings": { "default": "scripts+adhoc", "per_client": { "<org id>": "inventory" } },
  "adhoc": { "enabled": false, "per_client": { "<org id>": false } },
  "discovery": { "enabled": false, "per_client": { "<org id>": false } } }   // absent when off everywhere
```

An `ApproverKey` is `{"passkey": {"credentialId", "algorithm", "publicKey"}, "mlDsa87": "<base64url>"}`; `mlDsa87` is absent only for an approver the policy lets approve classically.

An agent accepts a policy only if it is signed by the pinned root (and, during a rotation, also by the next root it names), carries that root in `root`, has a higher version than the one it holds, and lists only suites the agent supports. On a rotation, the agent pins the next root from then on. The policy is capped at 1 MiB.

### Approval statement (approved by passkey + ML-DSA-87)

A script version:

```json
{ "kind": "script", "v": 1,
  "providerOrgId": "…",                  // whose policy lists the approvers
  "orgId": "…",                          // the provider (any client's devices) or one client
  "scriptId": "…", "key": "disk-cleanup", "name": "Disk cleanup",
  "language": "pwsh" | "python",
  "version": 7,
  "runAs": "system",                     // root or SYSTEM; low-privilege accounts come later
  "sourceSha384": "<base64url>",
  "parametersSha384": "<base64url>" }    // of the parameter schema's JSON
```

An ad-hoc run (one run, a tap per run):

```json
{ "kind": "adhoc", "v": 1,
  "providerOrgId": "…", "orgId": "…", "runId": "…",
  "language": "pwsh" | "python", "runAs": "system",
  "sourceSha384": "<base64url>",
  "parameters": { … },                   // the exact values, not a schema
  "deviceIds": ["…"],                    // at most 1,000, all in orgId
  "issuedAt": 1796000000, "expiresAt": 1796086400 }   // at most 24 hours
```

The WebAuthn challenge is SHA-384(`huxley-agent\napproval v1\n` ‖ statement bytes). The ML-DSA-87 half signs `huxley-agent\napproval v1\nwebauthn+ml-dsa-87\n` ‖ that digest. An approval is `{"statement": "<base64url of the statement>", "assertion": {"credentialId", "authenticatorData", "clientDataJson", "signature"}, "mlDsa87": "<base64url>"}`. CLI approvals carry a `clientDataJSON` at the origin `huxley-cli:`, which a browser can't produce.

### Task envelope (payload of an `envelope v1` object, signed by a dispatch key)

```json
{ "v": 1,
  "taskId": "…", "nonce": "<base64url>",  // single use; the core keeps it until expiresAt
  "orgId": "…", "deviceId": "…",
  "statement": "<base64url approval digest of the statement>",
  "parameters": { … },                    // data, never substituted into the source
  "notBefore": 1796000000, "expiresAt": 1796003600,   // at most 7 days apart
  "runAs": "system",
  "limits": { "timeoutSecs": 300, "outputBytes": 524288 },
  "secretsSha384": "<base64url>" | null } // of the sealed secrets' JSON, when there are any
```

### Task (what the gateway hands a device)

```json
{ "envelope": <Signed envelope v1>,
  "statement": "<base64url of the statement's exact bytes>",
  "approvals": [ <Approval> ],             // enough to meet the quorum
  "source": "…",
  "parametersSchema": "<the schema's exact JSON text>",
  "secrets": <Sealed> | null }
```

A task is capped at 900 KiB and its source at 256 KiB. Core runs it only if every check in design §6.10.3.4 holds (listed in [What a device checks before running anything](agents.md#what-a-device-checks-before-running-anything)), including that the nonce hasn't been used before `expiresAt`, and the local log records the result either way.

### Tunnel request (payload of a `tunnel v1` object, signed by a dispatch key)

```json
{ "v": 1,
  "tunnelId": "…", "nonce": "<base64url>",      // single use; the core keeps it until expiresAt
  "orgId": "…", "deviceId": "…",                // the device's own organization
  "forOrgId": "…",                              // the step's organization: the device's or below it
  "runId": "…" | null, "stepId": "…" | null, "connectionId": "…",
  "target": "sql.acme.local:1433",
  "notBefore": 1796000000, "expiresAt": 1796000060 }   // at most 60 seconds apart
```

### Discovery job (payload of a `discovery v1` object, signed by a dispatch key; ADR-158)

```json
{ "v": 1, "kind": "discovery",
  "scanId": "…", "nonce": "<base64url>",        // single use; the core keeps it until expiresAt
  "orgId": "…", "deviceId": "…",                // the device's own organization
  "profileId": "…" | null,
  "ranges": ["192.168.10.0/24"],                // at most 64; each /16 or narrower (IPv6: /112)
  "exclude": [],
  "methods": ["neighbours", "nudge", "icmp", "tcp", "mdns", "ssdp", "netbios"],
  "tcpPorts": [22, 80, 443], "httpHead": false,
  "ratePps": 25, "maxDurationSecs": 900,        // capped again by the device's own config
  "snmp": [{ "slot": "snmp-1", "version": "v3" }],   // at most 4; needs "snmp" in methods
  "snmpKnown": { "192.168.10.2": "snmp-1" },     // try this slot first there (at most 1024)
  "secretsSha384": "<base64url>" | null,         // the sealed credentials' digest; with snmp only
  "notBefore": 1796000000, "expiresAt": 1796000600 }   // at most an hour apart
```

The core accepts a job only if it's signed by a dispatch key the policy lists, for this device and its organization, within its validity, with a nonce it hasn't seen, and with discovery on in the policy for the organization (`discovery.enabled`, and not `false` in `per_client`). It then scans only where the job's ranges meet the device's own `[discovery] allow` list, minus both exclude lists, the device's own addresses, and addresses that are never scanned (loopback, multicast, link-local, broadcast, documentation). A public range needs `allow_public = true` in the device's config; the job can't ask for it. The parts it won't scan are reported back as refused ranges.

### Pushed tunnel allowlist (payload of a `tunnel-allowlist v1` object, signed by the org root)

```json
{ "kind": "tunnel-allowlist", "v": 1,
  "providerOrgId": "…", "orgId": "…",          // for the devices of orgId only
  "version": 3,                                // only goes up
  "issuedAt": 1796000000,
  "allow": ["10.1.2.0/24:5432", "sql.acme.local:1433"] | null }   // null lifts the pushed list
```

### Sealed secret

```json
{ "suite": "x25519+ml-kem-1024", "x25519": "…", "ml_kem": "…", "nonce": "…", "ciphertext": "…" }   // all base64url
```

The AES-256-GCM key is HKDF-SHA-384 with salt `huxley-agent\nseal v1\nx25519+ml-kem-1024`, input `ss_mlkem ‖ ss_x25519 ‖ ct_x25519 ‖ pk_x25519`, and info `aes-256-gcm key`. The associated data is `huxley-agent\nseal v1\n` ‖ context; for a task's secrets, the context is the task ID's 16 bytes, so they open only for that task on that device. The core verifies, opens and hands them to the exec process. The agent supports sealed secrets, but the server doesn't send any with tasks yet. Each sealed secret is capped at 64 KiB.

### Wrapped seeds

The PRF / `hmac-secret` input is the first 32 bytes of SHA-384(`huxley-agent\nprf salt\n<purpose>`). The wrapping key is HKDF-SHA-384 with salt `huxley-agent\n<purpose>` over the PRF output, used with AES-256-GCM. The associated data names the purpose and the credential ID.

## RMM action shapes (A0 check)

The plan asked whether the RMM packs' script actions have the shape the agent's workflow steps would use, before the API freeze. They don't share one, and they don't need to. Each RMM pack is a thin OpenAPI import of that vendor's own API: ConnectWise Automate's `runCommand` and `getCommandResults` take Automate's command objects. ImmyBot and Microsoft Graph have no generic script action. The API freeze covers how workflows call integration actions, and that doesn't change. The agent has its own built-in steps instead of an integration: `core.agent.run_script`, `core.agent.get_task`, `core.agent.list_devices`, `core.agent.get_inventory` and `core.agent.get_evidence` (see [Use the agent in workflows](agents.md#use-the-agent-in-workflows)). They use typed inputs and outputs, so nothing had to change in the RMM packs.
