# Huxley Agent: manual test plan

Some agent behaviour can't be tested in CI. It needs a real Windows device with the services installed, an Active Directory domain, a proxy joined to one, a Kubernetes cluster, a cloud account, or a real LAN. This page lists those tests, so they can be run by hand before a release and after changes to the code they cover. Record each run (date, agent commit, OS build, result) in the release checklist.

What CI covers already:

- **Windows pipes:** the `Agent (windows-2025)` job (the **Agent platforms** workflow, `.github/workflows/agent-platforms.yml`, which runs on pull requests that change the agent or a crate it builds, and on every push to main) runs the pipe checks in `crates/huxley-agent/src/transport.rs`, with the server and the client in one process.
- **Squid with Basic:** `through_a_real_squid_proxy` in the main Rust job.
- **NTLM and Kerberos:** the **Agent proxy interop** workflow (`.github/workflows/agent-proxy-interop.yml`), which runs when the agent's crates change. It tests the agent's NTLMv2 against pyspnego's acceptor, and Kerberos through Squid with a throwaway MIT KDC, with a keytab and with a password.
- **Network discovery (ADR-158):** the Linux lab (`scripts/discovery-lab.sh`, in the main Rust job) scans namespaces with web servers (HTTPS, redirects, TLS 1.0 only, and a host with a title on one port and legacy TLS on another: a record for each, and the titled page classifies it), SSH, SNMP (v2c, v3 and over IPv6), mDNS, SSDP and NetBIOS. On the `Agent (macos-15)` and `Agent (windows-2025)` jobs, the scan's parsers and loopback checks run (ICMP to 127.0.0.1, refused connects, the neighbour table read), and `cargo test -p huxley-agent-netwin` covers the Windows calls. Section 5 lists what needs a real LAN.
- **Database tunnels (ADR-151):** `crates/huxley-engine/tests/database_tunnels.rs` (a real gateway and agent in front of the CI databases), the two-replica broker test in `crates/huxley-agent/tests/tunnel.rs`, and the Route setting in `apps/web/src/routes/database-routes.svelte.e2e.ts`. Section 4 lists what needs a cluster or a cloud account.

## 1. Windows pipe squatting (sc-288, sc-300)

The network, exec and relay processes check who serves the pipe they connect to before they trust it ([threat model](agent-threat-model.md), "pipe squatting"). These tests check that on a real device.

**Setup:** a Windows 11 or Windows Server 2022+ VM with the agent installed from the MSI and enrolled. You need two accounts: an administrator, and a standard user who can sign in at the same time (Remote Desktop, or Fast User Switching). Use Sysinternals Process Explorer, or `Get-CimInstance Win32_Process`, to see process IDs.

A squatter, run as the **standard user** in their own session (PowerShell):

```powershell
# Usage: .\squat.ps1 huxley-agent-core   (or huxley-agent-exec, huxley-agent-relay)
param([string]$Name)
$pipe = New-Object System.IO.Pipes.NamedPipeServerStream($Name, 'InOut', 16, 'Byte', 'Asynchronous')
"squatting \\.\pipe\$Name as $env:USERNAME (pid $PID); waiting"
$pipe.WaitForConnection()
"a client connected: the check FAILED if it then sends anything"
$buf = New-Object byte[] 4096
$n = $pipe.Read($buf, 0, $buf.Length)
"read $n bytes"
```

### 1a. Core pipe, squatted from another session

1. As the administrator, stop the agent: `Stop-Service HuxleyAgentNet, HuxleyAgentExec, HuxleyAgentRelay, HuxleyAgentCore`.
2. As the standard user, in their session, run `.\squat.ps1 huxley-agent-core`.
3. As the administrator, start only the network service: `Start-Service HuxleyAgentNet`.
4. **Expect:** the network process refuses the pipe. Its log says `the pipe's server (process <pid>, owner <the user's SID>) isn't HuxleyAgentCore: not using it`. The squatter may print "a client connected" but reads **0 bytes**. The network process keeps retrying and never enrols or sends anything.
5. Do the same for exec: run `.\squat.ps1 huxley-agent-exec`, then `Start-Service HuxleyAgentExec`. **Expect:** the same refusal, naming `HuxleyAgentCore`, and nothing is run.
6. Stop the squatter, then start `HuxleyAgentCore` and the other services. **Expect:** everything connects normally, and `huxley-agent status` shows the device enrolled.

### 1b. Relay pipe, squatted

1. Give the device a `[relay]` section and restart the agent. Then stop `HuxleyAgentNet` and `HuxleyAgentRelay`.
2. As the standard user, run `.\squat.ps1 huxley-agent-relay`.
3. Start `HuxleyAgentRelay`.
4. **Expect:** the relay refuses the pipe. It isn't `HuxleyAgentNet`'s process, and its owner isn't the network service's SID. The relay never listens on the LAN port (`Test-NetConnection -Port <port> localhost` fails).

### 1c. Core started from a console as SYSTEM

This is the case where the service manager doesn't have the core's process ID, so the pipe's owner decides.

1. Stop all four services.
2. Open a SYSTEM console: `psexec -s -i powershell` (Sysinternals PsExec).
3. In it, run the core outside the service manager: `& "C:\Program Files\Huxley Agent\huxley-agent.exe" core --config C:\ProgramData\Huxley\Agent\agent.toml`.
4. As the administrator, `Start-Service HuxleyAgentNet, HuxleyAgentExec`.
5. **Expect:** both connect. The core's pipe is owned by SYSTEM, which a standard account can't set. The device checks in, and a test script runs.
6. Repeat step 3 from an **elevated administrator** console (not SYSTEM). **Expect:** the pipe's owner is Administrators, which is also accepted.
7. Repeat step 3 as the **standard user**. The core should refuse to start without SYSTEM. If it does start, the network and exec services must refuse its pipe because of its owner. Either result passes. Note which one happened.

### 1d. Exec pipe access

1. With the agent running, as the standard user, try to open the exec pipe: `[System.IO.Pipes.NamedPipeClientStream]::new('.', 'huxley-agent-exec', 'InOut').Connect(2000)`.
2. **Expect:** access denied. Only SYSTEM is admitted.

## 2. Active Directory and Windows-domain proxies

The CI realm is MIT Kerberos with Squid. These tests check the agent against a real AD domain controller as the KDC, and against proxies that use it.

**Setup:**

- A Windows Server domain controller for `CORP.EXAMPLE.COM` (NetBIOS name `CORP`). It's also the DNS server for the test machines.
- A proxy joined to the domain. Use one of:
  - Squid on Ubuntu joined with `realm join` (sssd) or Samba winbind. Squid needs an `HTTP/proxy.corp.example.com` keytab (`net ads keytab add HTTP -U administrator`, or `msktutil`), and `auth_param negotiate program /usr/lib/squid/negotiate_kerberos_auth -s HTTP/proxy.corp.example.com@CORP.EXAMPLE.COM`.
  - A Windows-integrated proxy (for example Microsoft's Web Application Proxy, or a commercial proxy with Integrated Windows Authentication).
- A domain user, `proxyuser`, allowed through the proxy, and a group of computer accounts allowed through it.
- Agents on: a domain-joined Windows device, a domain-joined Linux device (Ubuntu with sssd), a Linux device that isn't joined (with only `/etc/krb5.conf`), and a macOS device (joined or not).
- On each device, `proxy = "proxy.corp.example.com:3128"`, `direct = false` and `system_proxy = false`, so the proxy is the only route.

| # | Device | Config | Expect |
| --- | --- | --- | --- |
| 2a | Windows, joined | no username | Enrols as `CORP\DEVICE$`, using Kerberos. In the proxy's log, the user is the computer account. |
| 2b | Windows, joined | `proxy_username = "CORP\\proxyuser"` and the password | The proxy's log shows `proxyuser`. |
| 2c | Windows, joined | `proxy_username = "proxyuser@corp.example.com"` and the password | The same as 2b. |
| 2d | Linux, joined | no username; `KRB5_CLIENT_KTNAME` set to a keytab for `DEVICE$` (sssd's `/etc/krb5.keytab` copy, readable by `huxley-agent`) | Enrols through the proxy as the computer account. |
| 2e | Linux, not joined | `proxy_username = "proxyuser@corp.example.com"` and the password; no keytab or ccache | Enrols, using Kerberos with the password (sc-320). The proxy's log shows `proxyuser@CORP.EXAMPLE.COM`. `klist` as `huxley-agent` shows no ticket on disk. |
| 2f | Linux, not joined | as 2e, with a wrong password | Refused. The agent's log says `Kerberos as proxyuser@CORP.EXAMPLE.COM: ... preauthentication failed`. On the domain controller, the account's `badPwdCount` goes up at most once a minute. Check it with `Get-ADUser proxyuser -Properties badPwdCount`. |
| 2g | Linux, not joined | `proxy_username = "CORP\\proxyuser"` | Uses `proxyuser` in `default_realm`. It enrols if `krb5.conf` has `default_realm = CORP.EXAMPLE.COM`. |
| 2h | macOS | as 2e | Record whether the GSS framework takes a password (`gss_acquire_cred_with_password`). If it doesn't, the agent falls back to the default credentials. Either result passes, but write it down, so the docs can say. |
| 2i | Any, with a relay | the relay device as in 2a, 2d or 2e; another agent behind it with `relays = [...]` and `direct = false` | The agent behind the relay enrols through it. The relay's own connection to the proxy uses the relay's identity (see "Relays" in agents.md). |
| 2j | Windows, joined | `proxy_negotiate = false` | Only Basic is sent. If the proxy has no Basic, the agent is refused, and its log names the schemes the proxy asked for. |

Also check, for 2a–2e: the proxy's service name. Set `proxy` to the short name (`proxy:3128`). MIT Kerberos may then ask for `HTTP/proxy` instead of `HTTP/proxy.corp.example.com`. Record what happens, so the advice to use the full DNS name in agents.md stays right.

## 3. A real NTLM proxy (Squid with Samba)

CI tests the agent's own NTLMv2 against pyspnego. This test checks it against Samba's `ntlm_auth`, which asks the domain controller. That's how real NTLM proxies check passwords.

**Setup:** the domain from section 2. Squid on Ubuntu joined with Samba winbind (`net ads join -U administrator`, `winbindd` running, and `wbinfo -t` succeeds). Add to `squid.conf`:

```text
auth_param ntlm program /usr/bin/ntlm_auth --helper-protocol=squid-2.5-ntlmssp
auth_param ntlm children 10
acl authed proxy_auth REQUIRED
http_access allow authed
```

Squid's user needs access to winbind's privileged pipe: add `proxy` to the `winbindd_priv` group.

| # | Device | Config | Expect |
| --- | --- | --- | --- |
| 3a | Linux | `proxy_username = "CORP\\proxyuser"` and the password | Enrols. Squid's `access.log` shows `CORP\proxyuser`. |
| 3b | Linux | `proxy_username = "proxyuser@corp.example.com"` | Enrols. This checks the UPN form in the NTLM message. |
| 3c | Linux | wrong password | Refused with `407`, and `badPwdCount` goes up. |
| 3d | macOS | as 3a | Enrols. |
| 3e | Windows | as 3a | Enrols, using SSPI's NTLM. |
| 3f | Windows, joined | no username | Enrols as `CORP\DEVICE$`, using NTLM. |
| 3g | Linux | as 3a, and the domain requires NTLMv2 only (Group Policy "LAN Manager authentication level" = "Send NTLMv2 response only. Refuse LM & NTLM") | Enrols. The agent sends NTLMv2 only. |

Then offer both schemes: add `auth_param negotiate ...` from section 2, above the NTLM lines. Re-run 3a. **Expect:** with a username, the agent picks Negotiate (Kerberos with the password, sc-335), and the proxy's log shows `proxyuser@CORP.EXAMPLE.COM` through `negotiate_kerberos_auth`. Move `krb5.conf` away (or point `KRB5_CONFIG` at an empty file) and re-run: the agent falls back to NTLM, and the agent's log names the Kerberos failure only if NTLM fails too. Without a username, it picks Negotiate, on a device that has a keytab.

## 4. Database tunnels: Helm replicas and real cloud targets (sc-371)

Tunnels (ADR-151) are tested end to end in CI against local stand-ins: `crates/huxley-engine/tests/database_tunnels.rs` runs a real gateway and agent in front of the CI databases (PostgreSQL, MySQL, SQL Server, Redis, MongoDB, DynamoDB Local). `tunnels_are_brokered_by_whichever_replica_holds_the_device` in `crates/huxley-agent/tests/tunnel.rs` runs two gateway replicas on one database behind a TCP load balancer, with two servers opening tunnels, and moves the device from one replica to the other. `apps/web/src/routes/database-routes.svelte.e2e.ts` covers the **Route** setting in a browser. What's left needs a real cluster or a cloud account.

**Setup:** a Huxley install, a provider and a client organization, and an agent on a VM in the client's cloud network (or behind its VPN) with `[tunnels]` and an `allow` list naming the targets below. Give each connection **Route** `agent:<device ID>`, or `site:<site ID>` for 4g, with TLS **verify**. Run **Test Connection**, then a workflow with a step for the store (`sql.query`, `nosql.find`, `redis.command`). Each test passes only if both succeed, a `database.tunnel_opened` audit record names the run, step, device and target, and the device's local log has a `tunnel.allowed` line with the same `stepId`.

| # | Target | How | Expect |
| --- | --- | --- | --- |
| 4a | Helm, 3 API replicas | Install the chart with `replicaCount: 3` and the gateway behind its LoadBalancer Service. Enrol the agent, then run a workflow with 20 steps in a loop, with `kubectl delete pod` on the replica in `agent_tunnel_presence.replica` partway through | Steps before and after the delete succeed. The device's control stream moves to another replica within a minute (`agent_tunnel_presence`), and steps that ran meanwhile fail `route`/`offline`, not with a hang |
| 4b | Azure Cosmos DB, private endpoint | A Cosmos account with public network access off and a private endpoint in the agent's VNet. Connection URL `https://<account>.documents.azure.com`, with a key or `auth: entra` | Works. The TLS name is the account's, so **verify** passes over the private address |
| 4c | Amazon RDS for PostgreSQL over PrivateLink | An RDS instance reachable only through an interface endpoint (or RDS Proxy) in the agent's VPC. Connection to the endpoint's DNS name, TLS verify with the RDS CA bundle in **CA certificate** | Works. `auth: iam` works too (the token is made on the server, and the agent sees ciphertext) |
| 4d | Azure SQL Database, private endpoint | A private endpoint and the `privatelink.database.windows.net` zone resolving in the agent's network | Works, including a redirect to the gateway's private address, which opens a second tunnel. The allowlist needs both names |
| 4e | AWS DynamoDB, VPC interface endpoint | A `com.amazonaws.<region>.dynamodb` interface endpoint with private DNS | Works with the regional name |
| 4f | Azure Cache for Redis, private endpoint | Cluster mode on | Works. `MOVED` to another shard opens a tunnel to that node's address, which the allowlist must cover (a CIDR entry) |
| 4g | MongoDB replica set behind a site | 3 members on the client's LAN, listed in a `mongodb://a,b,c/?replicaSet=rs0` URL; a site with two agents | Finds, inserts and a primary step-down (`rs.stepDown()`) mid-run all work. With the first agent stopped, steps go through the second |

## 5. Network discovery on real macOS and Windows devices (sc-379)

CI's runners have no LAN to speak of, so the macOS and Windows neighbour-table code and Windows ICMP are only checked against loopback there. Run these on a real device on a LAN with a few known hosts (a router, a printer, a phone, a PC with a firewall that drops pings, and an address nobody uses).

**Setup:** install the agent and enrol it. Give it `[discovery]` with the LAN, for example `huxley-agent setup --discovery-allow 192.168.10.0/24` (as an administrator or root), and switch discovery on in Huxley for the provider's policy and the client ([Scanning through an agent](discovery.md#scanning-through-an-agent)). In Huxley, start **Scan Now** on the device with every method and `httpHead`. Before each run, write down what the device itself sees: `arp -an` and `ndp -an` (macOS), `Get-NetNeighbor` and `Get-NetIPAddress` (Windows).

| # | Device | How | Expect |
| --- | --- | --- | --- |
| 5a | macOS 14 or later | Scan as above | The scan's status lists `neighbours`, `nudge` and `icmp` as run. Every host in `arp -an` with a MAC on the scanned subnet is found with that MAC; IPv6 neighbours from `ndp -an` are found if the scan covers their prefix. The device's own address and the subnet's broadcast address aren't listed |
| 5b | macOS | Turn Wi-Fi off and on, wait a minute, scan again | The neighbour table refills from the nudges: hosts that answer ARP appear with MACs, even ones that drop pings |
| 5c | Windows 11 or Server 2022+ | Scan as above | `icmp` is run, not skipped, and the scan's log (Event Log, `HuxleyAgentScan`) has no "ICMP isn't available". Hosts that answer ping have a round-trip time. Every entry `Get-NetNeighbor -State Reachable,Stale,Permanent,Delay,Probe` shows on the subnet is found with its MAC |
| 5d | Windows | `Set-NetFirewallRule` (or the router) blocks ICMP to one host that has an open port | That host is still found, from its open port or the neighbour table, without a round-trip time |
| 5e | Windows | A PC with its firewall off and no service on the probed ports, so it refuses connections | The host is found within the probe timeout from the refusal alone (it answered), rather than looking silent |
| 5f | Windows | Scan an address nobody uses on the subnet | Not found. The scan takes no longer than a scan without it, give or take the 1-second echo timeout |
| 5g | Any | A router or printer with a web page on port 80 or 443 | The device's discovery record shows its `Server` header and page title, over HTTPS too (a self-signed certificate is fine). A page that redirects to HTTPS or another path on the same address shows the target page's title. One that redirects to another address in the scan's ranges (a controller's login page, say) shows that page's title and the URL it ended on. One that redirects outside the ranges or to a host name shows its redirect page's own title (often none) and nothing from the target. A device with TLS 1.0 or 1.1 only (an old printer or UPS card) shows "legacy TLS only" on the Discovery page. A device with pages on several ports (a title on 80, legacy TLS on 443) lists each of them, on the Discovery page and on its asset's **Network** card |

If a neighbour is missing, compare the raw table with what the scan read: on Windows, `Get-NetNeighbor` and the scan both use IP Helper (`GetIpNetTable2`), so a difference is a bug in the scan's filters; on macOS the scan parses `arp -an` and `ndp -an` output, so attach that output to the story.

## Reporting

For each failure, record the agent's log (`journalctl -u huxley-agent-net`, the Windows Event Log, or the macOS unified log), the proxy's log, and `huxley-agent status`. Then file a Shortcut story.
