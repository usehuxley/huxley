# ADR-138: Agent relays: a CONNECT forwarder on an enrolled agent, TLS end to end

- **Status:** Accepted
- **Date:** 2026-12-23
- **Extends:** ADR-117, ADR-123 (design §6.10.4.3, §6.10.11)

## Context

The Huxley Agent connects outbound to the agent gateway (§6.10.4.3). Some devices can't: isolated server VLANs, OT networks, sites where only one machine may reach the internet. ADR-117 left relays for later, and the design (§6.10.11) fixed one rule for them: a relay only forwards the TLS connection without terminating it, so mTLS stays end to end between agent and gateway, and a compromised relay can only drop traffic. The product owner asked for relays now (sc-236).

What already exists, and shapes the choice:

- Everything an agent does with the gateway goes over **one gRPC connection**: enrolment, polling, heartbeats, inventory, policy, tasks and reports, and updates (TUF metadata and the release in pieces, `GetUpdateChunk`). Nothing is fetched from anywhere else. So a relay that carries that one connection carries everything.
- Everything that decides what runs on a device is signed end to end (policy by the org root, envelopes by a dispatch key, approvals by approvers, updates by TUF roles). Transport security only decides who the agent talks to.
- The agent's network process (`net`) is unprivileged and holds no keys. It's already the part that handles untrusted network data.
- The agent has no proxy support yet: the design promised `HTTPS_PROXY`-style proxies, but `net` connects with a plain TCP socket.

## Decision

### A relay is an enrolled agent with relaying switched on

A relay isn't a separate product or binary. It's an ordinary agent device (enrolled with a token, approved, with its own certificate, inventory and updates) whose `agent.toml` has a `[relay]` section. The device's network process then also listens on the LAN and forwards connections to the gateway.

This gives the relay its own identity for free: it's the device. Huxley shows its status and last-seen time, and revoking or quarantining the device stops the relay. It runs on Windows, macOS and Linux, and updates like any agent.

Rejected:

- **A separate `huxley-relay` binary with its own enrolment.** It would duplicate the core (keys, TPM, state, certificate renewal) for a process that needs none of it to forward bytes.
- **A relay process under its own account, beside `net`.** Better isolation of the LAN listener from `net`, which can ask the core to sign TLS handshakes. But it needs a local status channel in both directions (counters out, the gateway's on/off back in) on three platforms. The listener's attack surface is small (below), and a compromised `net` is already covered by the threat model: it can act as this one device towards the gateway, which can't make the device run anything. It can be split out later without changing the wire protocol.

Opening a listening port is an exception to "outbound only" (§6.10.4.3), so it's **opt-in by local config only**: Huxley can't turn a device into a relay. Huxley can only switch a relay off.

### Wire protocol: HTTP CONNECT, restricted to the gateway

Agents talk to a relay with plain HTTP/1.1 `CONNECT` over TCP. The relay:

1. reads one request head (at most 4 KiB, within 10 seconds);
2. answers `405` to anything but `CONNECT`, and `403` unless the target is **exactly** its own configured gateway `host:port` (host compared case-insensitively). It never connects anywhere else, so it isn't an open proxy;
3. connects to the gateway directly (relays don't chain through other relays), answers `200` with a `Huxley-Relay: <device id>` header, and from then on copies bytes both ways without parsing them.

The agent then does its normal TLS 1.3 handshake (X25519MLKEM768 only, pinned CA, client certificate signed by its core) through the tunnel. The relay sees only ciphertext and the `CONNECT` line, which names the gateway (public anyway). It can't read or change the traffic: any change fails the TLS record authentication and the connection drops.

CONNECT was chosen over a raw TCP forwarder (a fixed port forward) because the same client code then works with ordinary HTTP proxies, and the head lets the relay refuse other destinations explicitly and identify itself. SNI and ALPN pass through untouched inside the tunnel.

The agent gains a plain HTTP proxy route (`proxy = "host:port"`) from the same code: an unauthenticated `CONNECT` proxy. System proxy settings, PAC and authenticated proxies (§6.10.4.3) are still to do. (Added by sc-248: Basic credentials for `proxy`, then `HTTPS_PROXY` and the OS settings, after the configured proxy and before direct.)

**Amended (sc-288): Negotiate and NTLM.** When the configured proxy answers `407` offering `Negotiate` or `NTLM`, the agent answers on the same connection (`huxley_agent_proto::proxy_auth`), reconnecting once if the proxy closes the connection after its first `407`. The tokens come from the platform: SSPI on Windows (in `huxley-agent-tpm-win`), as the network service (the computer account on a domain) or the configured `proxy_username`; GSSAPI on Linux and macOS (the new `huxley-agent-gss` crate, which loads `libgssapi_krb5`, Heimdal's `libgssapi` or the GSS framework at run time, so no package is needed to install the agent), with GSSAPI's default credentials (a client keytab or credential cache). Only the configured proxy gets them, never a system proxy (NTLM is relayable, and WPAD answers can come from anyone on the LAN). Rejected: a pure-Rust NTLM/Kerberos stack (the `sspi` crate) for explicit credentials on every platform, for its size and dependencies, and writing NTLMv2 ourselves. NTLM on Linux and macOS therefore needs a GSSAPI NTLM module (gss-ntlmssp), and `proxy_username` is used for Basic only there. The relay process's own route (sc-288) still uses Basic only.

**Amended (sc-288): PAC files on macOS, not Linux.** On macOS the agent evaluates a PAC file (`proxy_pac`, or the system's automatic proxy configuration URL) with CFNetwork's `CFNetworkExecuteProxyAutoConfigurationScript`, the system's own engine, as WinHTTP does on Windows: no JavaScript engine in the agent. The calls are in the new `huxley-agent-macos` crate (unsafe code, rules as for `huxley-agent-tpm-win`). The network process fetches the file itself, with the same limits WinHTTP applies: straight to the server, no credentials, `http`/`https` only, 1 MiB, 10 seconds (it runs the system's `curl`, so `https` uses the system trust store). It evaluates the file in a child process (`huxley-agent pac-eval`) that is killed after 15 seconds, since a script can loop forever and CFNetwork's run loop can't stop it. The answer's HTTP proxies are used up to the first `DIRECT`; SOCKS is skipped. WPAD is still Windows only. Linux gets no PAC: system services there don't see a desktop's per-user PAC setting, and `proxy` does the job, so a `proxy_pac` on Linux is logged as ignored rather than run. Rejected: embedding a JavaScript engine (Boa adds about 9 MB, roughly 80% of the agent; QuickJS about 1 MB, but it's C that would parse network-supplied scripts) for Linux alone.

**Amended (sc-300): NTLM with a password on Linux and macOS.** With `proxy_username` and `proxy_password`, the network process now answers NTLM challenges itself there, with a small NTLMv2 client (`huxley-agent/src/ntlm.rs`, about 350 lines of safe Rust on the RustCrypto `md4`, `md-5` and `hmac` crates, MIT/Apache-2.0). It sends `NEGOTIATE`, reads the proxy's `CHALLENGE` with every length and offset bounds-checked, and answers with an NTLMv2 response (no LM or NTLMv1, no signing or sealing), and a MIC when the proxy sends a timestamp. It's checked against the MS-NLMP 4.2.4 test vectors and, opt-in, against pyspnego's acceptor. A configured username puts NTLM ahead of Negotiate, since Negotiate could only use GSSAPI's default credentials; Kerberos with a password (a `kinit` of our own) is still out. This reverses the sc-288 rejection of a hand-written NTLMv2: the `sspi` crate (0.24) was evaluated again and is still too much for one message exchange. Even without default features it pulls in about 185 crates (about 20 not already in the workspace, among them picky, picky-krb and `rsa`, which carries an open timing advisory) and about 49,000 lines of its own (Kerberos, CredSSP, smart cards), all of which would parse proxy-supplied tokens in the network process. NTLMv2 is a short, fixed computation with published vectors, so it's the smaller risk. The licences (MIT or Apache-2.0) would have passed deny.toml either way.

### How agents find relays

From `agent.toml`, set by the MSP's deployment channel like the rest of it:

```toml
relays = ["10.0.0.5:8445", "10.0.0.6:8445"]   # tried in order
proxy = "proxy.corp.example:3128"              # optional
direct = true                                  # try the gateway directly last (default true)
```

Each new connection tries the relays in order, then the proxy, then the gateway directly unless `direct = false`, with a 10-second connect timeout each. Enrolment, polling, check-in and updates all use this list, since they're all the one gateway connection. The gateway doesn't push relay lists: a device that can't reach the gateway can't receive one, and agent config stays something only the local deployment changes. A pushed list (for failover between sites) can come later if asked for.

**Amended (sc-249): pushed relay lists.** Huxley can now hold a relay list per organization (`agent_relay_lists`), sent in each heartbeat answer (`HeartbeatResponse.relays`) to that organization's devices, except relays themselves. The core checks it (at most 16 `host:port` entries) and keeps it in its state, so it survives restarts. The rule is that local config wins: the config's `relays` come first, then the pushed ones it doesn't already list, then the proxy, then direct. `pushed_relays = false` in `agent.toml` opts a device out. The heartbeat, not the signed policy, carries the list because it's a routing hint, not authority: the TLS handshake inside any tunnel still checks the pinned CA, so a bad list (from a compromised server) can only make a device try an address that fails, or an attacker's relay that sees the same metadata any relay sees. A device still needs one working route to get a list, so the first relay for an offline site stays in the install config. Per-site lists are left for later, because devices reach a site only through the CRM asset they're linked to.

**Amended (sc-288): per-site lists.** A CRM site can have its own list (`agent_site_relay_lists`, keyed by site, with the site's organization for row-level security). The gateway finds a device's site through its asset (`agent_devices.asset_id` → `assets.site_id`; the gateway role may read only those three columns of `assets`) and sends the site's list in place of the organization's, not merged with it: a site's list is the more specific answer, and merging would make a far site's relays a fallback for a near one. A device without an asset at a site with a list gets its organization's list, as before. Setting a site's list needs `agent:manage` in the site's organization and is audited (`agent.site_relay_list_set`, `agent.site_relay_list_removed`). Settings → Huxley Agent offers the sites that have devices.

### Relays in Huxley

- A relay reports itself in its heartbeat: its listen address, the limits it runs with, and connection counters (active, accepted and refused since it started). The gateway records it in `agent_relays` (one row per relay device, in the device's organization) and answers with `relay_enabled`.
- A relay forwards only while its device is active **and** the gateway's last answer said it's enabled. It stops at the next heartbeat (within a minute) when the device is revoked or quarantined (the gateway refuses the heartbeat) or the relay is disabled. A new relay is **enabled** when first seen: the local administrator already chose it by editing the config.
- Agents report which relay they connected through (`via_relay` in the heartbeat, from the `Huxley-Relay` header), and the gateway stores it on the device. It's attribution, not security: the relay picks the header, so a lying relay can only mislabel itself. The gateway sees the relay's address as every relayed agent's peer address.
- Settings → Huxley Agent gets a **Relays** card (status, last seen, listen address, connections, agents connected through it, Enable/Disable, which needs `agent:manage` and is audited). A device page shows **Connected Via**.

### Limits

Set in `[relay]`, with defaults: `max_connections = 512`, `max_per_source = 16` (per client IP), `idle_timeout_secs = 300` (agents send something at least every minute), and `allow = [...]`, an optional list of source networks (CIDR) allowed to connect (default: any). Over a limit, the relay closes the connection and counts it as refused.

The relay logs each connection's source address, outcome, bytes each way and duration, and each refusal with its reason, never any payload.

### Not in scope

Relay chaining, TLS between agent and relay, relay discovery (DNS, broadcast), and a relay inside the gateway's own network. (Pushed relay lists and relays in the client portal came later, in sc-249 and sc-250.) OpenRC (planned alongside relays) stays a separate follow-up.

## Consequences

- Devices without internet access can enrol, check in, run approved scripts and update through a relay, with the same end-to-end guarantees as a direct connection.
- A relay device has a listening port, so its `net` process parses LAN input (one bounded request head). The threat model gains a trust boundary for it.
- A compromised relay can drop, delay or observe the timing and size of traffic, and see which devices use it. It can't read or change the traffic, impersonate the gateway or the devices, or reach anywhere but the gateway.
- **Amended (sc-251, 2026-12-23):** the listener now runs as its own process after all (`huxley-agent relay`, under its own account on each platform), the alternative rejected above. The network process opens a relay socket (Unix socket checked by uid, or a named pipe whose access list names the relay service) and answers the relay process's polls every 2 seconds with where to listen, the gateway's address and whether it may forward; the relay process sends back its counters, and whether it's listening (`RelayStatus.listening`, `agent_relays.listening`, migration 20270301000372; shown as **Not Listening**). The relay process can't reach the core, so a bug in the LAN-facing parser can't get TLS handshakes signed. The wire protocol is unchanged.
- **Amended (sc-288): the relay's route, and the Windows pipe.** The relay process now reaches the gateway through the network process's own proxies (the configured `proxy` with its Basic credentials, then the system proxies), then directly if `direct` allows, instead of always directly. The network process sends them in each poll answer (`RelayResponse::State.proxies` and `direct`). Relays still never chain. On Windows, the relay process checks that the relay pipe's server is the network service (the pipe's server process ID against the one the service manager has for `HuxleyAgentNet`), so a process that creates the pipe first can't pose as the network process.
- **Amended (sc-300): Negotiate and NTLM on the relay's route.** The relay process now answers the configured proxy's Negotiate and NTLM challenges too, as the network process does, with the same rule: only the proxy named in `proxy`, never a system one, and not with `proxy_negotiate = false`. The network process marks that proxy in `RelayProxy` (`negotiate`), with the configured `proxy_username`/`proxy_password` when there are any (`credentials`). Without them the tokens are the relay process's own: on Windows `NT SERVICE\HuxleyAgentRelay`, which is the computer account on a domain, just like the network service; on Linux and macOS, GSSAPI's default credentials for the relay's user, so Kerberos there needs a keytab of its own for that user. Handing the password to the LAN-facing process adds no secret it didn't hold: it already got the same password as the proxy's Basic header (sc-288). Rejected: having the network process compute the tokens for the relay over the relay socket. It would keep the password out of the relay process only when Basic is off, and it would turn the network process into an NTLM oracle for a compromised relay process, which is the same exposure as holding the password.
- Migrations 20270301000344 onwards: `agent_relays`, and `via_relay_id`/`via_relay_at` on `agent_devices`. 20270301000373: `agent_relay_lists` (sc-249).
