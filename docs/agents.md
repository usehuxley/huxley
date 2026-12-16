# The Huxley agent

The Huxley agent is an optional endpoint agent for Windows, macOS and Linux (design §6.10, ADR-117, ADR-123). It's **being built** and is **off by default**. This page covers what exists so far: the gateway that agents connect to, enrolment, and device certificates. Inventory and signed scripts follow.

The rule the agent is built around: **compromising the Huxley server alone can't run code on an endpoint.** The threat model and wire formats are in [`agent-threat-model.md`](./agent-threat-model.md).

## How it fits together

- **The agent gateway** is its own process, `huxley agent-gateway`, in its own container. It's the only part agents talk to. Agents connect outbound to it on port 8444 with mutual TLS 1.3, and **post-quantum key exchange (X25519MLKEM768) is the only kind it accepts**. A client that can only do classical key exchange can't connect.
- **Its own database login**, a member of the `huxley_agent_gateway` role and nothing else. That role reaches only the agent tables, plus the one data key that seals the agent CA. It can't read users, the vault, workflows or the audit log. It also can't approve devices or extend enrolment tokens.
- **The Huxley server** creates the agent CA (ECDSA P-384, separate from the runner CA) when agents are enabled, and rotates it yearly. It also copies what the gateway records into the audit log.

## Turning it on

### Docker Compose

1. Re-run `./install.sh`. It generates `secrets/agent_gateway_db_password` and `secrets/agent_gateway_db_url`, and never overwrites existing files.
2. In `.env`, set `HUXLEY_AGENTS_ENABLED=true`, and set `HUXLEY_AGENT_DOMAIN` to the name agents will use, e.g. `agents.example.com`.
3. Start the gateway:

   ```sh
   docker compose --profile agents up -d
   ```

   A one-off `agent-gateway-login` service creates the gateway's database login first.
4. Point DNS for `HUXLEY_AGENT_DOMAIN` at the host, and open TCP 8444. TLS ends at the gateway, so don't put it behind Caddy or an HTTP proxy.

The gateway gets only its own login and the KEK, never the server's database login. It sits on its own network with PostgreSQL.

### Kubernetes (Helm)

```yaml
agents:
  enabled: true
  gateway:
    hosts: [agents.example.com]
    database:
      existingSecret: huxley-agent-gateway-db   # key: password
```

The chart adds:
- a Deployment and a `LoadBalancer` Service on 8444 (use a TCP load balancer, not the HTTP ingress);
- a NetworkPolicy that allows only DNS and PostgreSQL out;
- a post-install Job that creates the gateway's login.

If the KEK lives in a key service (Vault, Azure Key Vault or AWS KMS), add that destination to `agents.gateway.networkPolicy.extraEgress`.

### Elsewhere

Create the login yourself, as the schema owner:

```sh
huxley admin agent-gateway-login --name huxley_gateway --password-file ./gateway-password
```

Then run the gateway with:

| Setting | Value |
|---|---|
| `HUXLEY_AGENTS__ENABLED` | `true` (on the server too) |
| `HUXLEY_AGENTS__GATEWAY__DATABASE_URL` (or `_FILE`) | a URL for that login |
| `HUXLEY_AGENTS__GATEWAY__HOSTS` | the names agents use, e.g. `[agents.example.com]` |
| `HUXLEY_AGENTS__GATEWAY__BIND` | default `0.0.0.0:8444` |
| `HUXLEY_CRYPTO__*` | the same KEK settings as the server |

The gateway refuses to start with the server's own database login. If the agent CA doesn't exist yet, it waits until the server has made it.

## Enrolment

Tokens are in **Settings → Huxley Agent**. Devices are in **Engine → Endpoints**: a list you can search and filter by status, OS and organization, and a page for each device with its inventory, recent tasks and certificate details. Approving and revoking devices happens there too. Seeing either needs `agent:read` at the organization (technicians and read-only users have it). Creating tokens and approving or revoking devices needs `agent:manage` (owners and admins).

1. An admin creates an **enrolment token** for a client organization. A token has an expiry, a use limit, and optionally auto-approval for its first N devices whose hostname matches a pattern such as `ACME-*`.
2. The agent sends a certificate request for its identity key (hardware-backed where possible), its post-quantum KEM public key and some device facts.
3. The device is **pending** until an admin approves it, unless the token's auto-approval matches. A device whose key, hardware facts or TPM endorsement key match one already enrolled in the organization is **quarantined** (a clone or a re-image) until an admin decides.
4. Once approved, the agent receives a 7-day certificate binding its device and organization. It renews the certificate with the same key, and the old one stops working.
5. Revoking a device takes effect on its next call.

Every enrolment, approval, certificate and revocation is in the audit log. Client admins see their company's devices, ceilings and check-ins in the [portal](./portal.md#huxley-agent).

### The install config

When you create a token, Settings shows it once, together with the agent's config. You must choose the device's **capability ceiling** before the config appears. The ceiling lives on the device, where Huxley can lower it but never raise it (design §6.10.3.6):

```toml
gateway = "agents.example.com:8444"
server_name = "agents.example.com"
enrollment_token = "hxae_…"
ceiling = "inventory"            # or "scripts", "scripts+adhoc"
ca_pem = """
-----BEGIN CERTIFICATE-----
…
"""
```

It goes in `/etc/huxley-agent/agent.toml` on Linux and macOS, and in `huxley-agent.toml` next to the MSI on Windows. Deploy it through your own channel (MDM, GPO, Intune, your RMM) rather than fetching it from Huxley. `ca_pem` pins the gateway's CA, and the org root fingerprint will be pinned the same way once signed scripts arrive.

The API is under `/api/v1/agents` (tokens, devices, approve, revoke). It answers 404 while agents are off.

## The org root and its policy

Scripts (coming next) run only if the device's **policy** allows them. The policy is signed by your organization's **root key** (design §6.10.3). The root's private key is **never on the Huxley server**: you keep it offline, and Huxley only stores its public key and the policies it signed. So a compromised Huxley server can't change what devices trust.

1. **Make the root** offline, with `huxley-root init --org <provider org id> --keys 2 --out root.json` (below). It wraps the root under at least two hardware security keys. Register its public key under your provider organization: `POST /api/v1/agents/root` with `orgId`, `publicKey` and `custody` (`offline` or `kms`). This needs `agent:manage`, and works once: after that, changing the root takes a rotation.
2. **Install devices with the root pinned.** The install config in Settings → Huxley agent includes `root_key = "…"` once the root is registered. Deploy it through your own channel, and compare its fingerprint out of band (`huxley-agent status` prints it).
3. **Sign the policy** offline. `GET /api/v1/agents/policy?orgId=…` returns the current policy and a **draft** of the next one. The draft lists the dispatch keys, approvers and their rules, revoked approvals, and per-client limits. Sign it offline and upload the result with `POST /api/v1/agents/policy`.

The server checks an uploaded policy exactly as devices do, and devices check it again:
- it must be signed by the pinned root;
- its version must be newer than the one held, so an old policy can't be replayed;
- it may list only suites the agent supports.

Devices fetch new policies from the gateway every few minutes.

### `huxley-root`

`huxley-root` is a separate, small program for the machine that holds the root, ideally one that's never online. It makes **no network calls**: you carry files to and from it.

- `huxley-root init --org <id> --keys 2 --out root.json` makes the root and wraps its seeds under each FIDO2 security key in turn (a YubiKey or similar, with `hmac-secret` and a PIN). It prints the public key to register and the fingerprint to compare. `root.json` is useless without one of those keys, so back it up anywhere. At least two keys are required, so losing one doesn't lose the root.
- `huxley-root add-key --root root.json --label "spare"` wraps the root under one more key. It needs one already enrolled.
- `huxley-root sign --root root.json --state policy.json --out upload.json` signs a policy:
  1. Save the JSON from `GET /api/v1/agents/policy?orgId=…` as `policy.json`.
  2. The tool checks the current policy against the root, then prints what the draft changes. Security-relevant changes are marked `!`: a new dispatch key or approver, approvals without their post-quantum half, a new approval origin, a lower quorum, ad-hoc scripts turned on, and so on.
  3. Type `sign` to confirm, then touch an enrolled key.
  4. Post `upload.json` to `/api/v1/agents/policy`.

  The signature covers exactly what you reviewed. The Huxley server never sees the root.
- `huxley-root show --root root.json` prints the public key and fingerprint again.

Security-key support needs hidapi (`cargo build -p huxley-root --features fido2`).

To **rotate the root**, sign a policy that names the next root (`next_root`) with both the old root and the new one. Devices then pin the new root.

Every policy a device accepts or refuses is recorded in its local audit log.

## Approvers and approvals

Devices run a script version only once enough **approvers** have approved that exact version, and only approvers the signed policy lists count. Each approval is **hybrid**: the approver's passkey signs it, and so does an ML-DSA-87 key the passkey unlocks. Both signatures must verify, unless the policy explicitly allows classical-only approvals. A future break of the passkey's elliptic-curve signature alone isn't enough to forge one.

### Enrolling as an approver

You need `agent:approve` at the provider organization, and a passkey that supports the **PRF** extension. Passkeys from password managers, iCloud Keychain, Google Password Manager and Windows Hello do; so do recent security keys.

In **Settings → Huxley Agent → Approvers**, name the key and choose **Enrol with My Passkey**. One touch does three things:

1. Your browser makes a new ML-DSA-87 key.
2. Your passkey signs an enrolment statement naming that key and a one-time nonce, and returns its PRF output.
3. The new key's seed is encrypted under the PRF output. The new key signs the statement too.

Huxley checks both signatures and stores the public key and the **encrypted** seed. Huxley can't decrypt the seed: only your passkey can.

The new approver appears in the next draft policy. Agents accept their approvals once the root holder signs and uploads it; `huxley-root sign` flags a new approver with `!`. Enrolling again replaces your previous approver key. Revoke a key from the same page: your own with `agent:read`, someone else's with `agent:manage`.

### Approving a script version

A published script version shows **Agent approvals** in its side panel:

- who has approved this exact version;
- how many approvals the policy asks for;
- the SHA-384 of the source.

**Approve version N** asks for one passkey touch. The passkey signs the version's statement: its organization, script, version, language, and the hashes of its source and parameter schema. The touch also unlocks your ML-DSA-87 key in the browser to sign the same statement, and the key is wiped straight after.

Agents check the approvals again, offline, against the approvers in the policy and the source they're sent. The policy's quorum rules decide whether authors may approve their own versions. The default allows it, so one person can run an MSP; set `author_may_approve` to false to require someone else.

The API is under `/api/v1/agents/approvers` and `/api/v1/agents/approvals/scripts/{scriptId}/versions/{version}`.

### Approving from the CLI

The browser shows what you approve, but a compromised server controls the page. `huxley agent approve` checks for itself instead:

```sh
export HUXLEY_SERVER=https://huxley.example.com HUXLEY_TOKEN=…   # an API token
huxley agent approve script <script id> --version 3
huxley agent approve adhoc <run id>
```

1. **It checks what it's shown.** It fetches the statement and the source:
   - for a script version, it also fetches the parameter schema, and refuses unless their hashes are the statement's;
   - for an ad-hoc run, it checks the run, the parameters and the device list.
2. **It shows everything and asks.** It prints the source, the parameters or schema, the devices and the digest it computed itself, and asks you to type `approve`.
3. **It talks to your security key over CTAP2.** It asks for the key's PIN and a touch. The key signs a `clientDataJSON` at the `huxley-cli:` origin, which a browser can't produce, so agents can tell CLI approvals apart, and a policy can require them. The same touch returns the key's `hmac-secret`, the WebAuthn PRF your browser used when you enrolled. That unlocks your ML-DSA-87 key, which signs too.

The API token only carries the approval: without your security key and its PIN, it can't make one.

**Requiring CLI approvals.** In **Settings → Huxley Agent**, a provider admin can make some scripts, and ad-hoc runs, need approvals made in the CLI (`PUT /api/v1/agents/policy-rules`: `cliOnlyScripts`, `cliOnlyAdhoc`). As with every rule, that changes the next policy draft, and the root signs it. `huxley-root sign` marks loosening either rule with `!`. Once the signed policy says so:
- devices count only approvals made at `huxley-cli:` for those scripts and runs (`approvals.cli_only_scripts`, `approvals.cli_only_adhoc`);
- Huxley refuses browser approvals of them, and the web app shows the command to run instead.

A client's own approvers approve in the portal, so these rules don't apply to their co-approvals.

What it needs:
- Your approver passkey must be **on a security key** you enrolled with in the browser (a YubiKey or similar, with PRF/`hmac-secret`). A phone or a password manager's passkey can't be reached from the CLI.
- **Security-key support is a build feature:** `cargo build -p huxley-server --features fido2` (it needs hidapi; the server's container image leaves it out).

## Tasks: what a device checks before running anything

A device runs a script only from a **task** that passes every check in its core. The core has no network access and trusts nothing the network process tells it. A task carries:

- the **envelope**, signed by a dispatch key the policy lists. It names this task, this device and organization, a single-use nonce, when it's valid (at most 7 days), the parameters, the account to run as, the limits, and which approved statement it's for;
- the approved **statement** and its **approvals**;
- the script **source** and **parameter schema**;
- optional **secrets**, sealed to the device's `x25519+ml-kem-1024` key.

The core refuses the task unless all of these hold:

1. A dispatch key in the current policy signed the envelope, and that key hasn't expired.
2. The envelope is for this device and its organization.
3. It's valid now, and its nonce hasn't been seen. Nonces are kept until the task expires.
4. Both the installed ceiling and the policy's ceiling for this client allow scripts.
5. The statement is the one the envelope names, for this provider. The script belongs to the provider or to this device's own client. It's approved to run as the envelope's account, and the source and schema hash to what was approved.
6. Enough distinct approvers in the policy approved it, as the quorum requires. The rules that apply:
   - an approval the policy revokes doesn't count;
   - both halves are needed unless the policy says otherwise;
   - an approval must come from an origin the policy lists;
   - a script listed as CLI-only needs CLI approvals.
7. The parameters fit the approved schema.
8. The secrets are exactly the ones the envelope names, or there are none.

Every verdict is written to the device's local audit log, with the reason when a task is refused, and reported back to Huxley.

### Ad-hoc scripts: a passkey tap per run

An ad-hoc script isn't a library script version. Its approval covers one run, a statement of kind `adhoc`, which names:
- the source's hash and the exact parameter values (there's no schema);
- the devices it may run on, at most 1,000, all in one organization;
- the account to run as;
- when it expires, at most 24 hours after it's issued.

The same quorum and client co-approval apply as for script versions. The core accepts it only when all of these allow ad-hoc scripts:
- the device's installed ceiling is `scripts+adhoc`;
- the root-signed policy turns ad-hoc scripts on (they're off by default);
- the client hasn't turned them off, or lowered its ceiling to `scripts`.

It also checks that this device is listed, the parameters are exactly the approved ones, and the envelope doesn't outlive the approval. **An approval runs once per device.** The core remembers it until it expires, so the server can't run it again in a new envelope.

To use them:

1. **Turn them on.** In **Settings → Huxley Agent**, a provider admin (`agent:manage`) ticks *Allow ad-hoc scripts* under the provider's approvers (`PUT /api/v1/agents/policy-rules`). That changes only the next policy draft. The org root then signs it with `huxley-root sign`, which marks the change with `!`, and you upload it. Until then, Huxley refuses ad-hoc runs.
2. **Install devices that allow them** with `ceiling = "scripts+adhoc"`. A client can still turn them off in the portal.
3. **Write a run.** Under **Settings → Huxley Agent → Ad-Hoc Scripts**, someone with `agent:run` chooses:
   - the organization;
   - a title, the language (PowerShell 7 or Python 3) and the script;
   - the parameters, as a JSON object;
   - its devices;
   - a timeout, and how long it may wait for approval (at most 24 hours).

   The API is `POST /api/v1/agents/adhoc`.
4. **Approve it.** Approvers (`agent:approve`) see exactly what they sign (the script, the parameters and the devices) and approve it with a passkey tap (`POST /api/v1/agents/adhoc/{id}/approve`). When the approvals meet the policy's quorum, and the client's co-approval if it asks for one, the run is sent to the devices at once. The run's page then shows what each device reported. A run still waiting can be cancelled.

### Running a script on devices

`POST /api/v1/agents/tasks` runs an approved script version on devices. It needs `agent:run` at each device's organization:

```json
{ "scriptId": "…", "deviceIds": ["…"], "parameters": { "Drive": "C" },
  "timeoutSecs": 300, "expiresInMinutes": 60 }
```

Huxley builds one task per device and signs it with the provider's **dispatch key**. It then checks the task with the same verifier the device runs, so a task the device would refuse is refused straight away, with the reason. Only then is it queued.

- **The dispatch key** is made when you first open the draft policy, and the draft lists it. Tasks can be signed once the root holder has signed and uploaded a policy that includes it.
  - Its private half is encrypted with the provider's data key.
  - The agent gateway can't read it, so a compromised gateway can't sign tasks.
  - It's renewed a month before its year runs out, and the renewed key reaches devices with the next signed policy.
- **The blast-radius guard:** some runs need the person's **passkey over exactly that run**:
  - runs on more than 25 devices;
  - runs on several clients;
  - runs that would take that person past 100 devices in 15 minutes, so a large run can't be split into small ones.

  `POST /api/v1/agents/tasks/confirm` returns the statement to sign: who's asking, a single-use nonce, five minutes to use it, and the exact run. The run is then sent with `confirmation`. Without one the API answers `428` (`passkey-confirmation-required`). The script page asks for the passkey by itself. No run goes to more than 1000 devices.

  The guard runs on the server. It protects against mistakes and a compromised account; a compromised server is what the devices' own checks are for. Workflows have no person present, so they use a **standing approval**.

  **Standing approvals** are a person's passkey, given ahead of time, letting **one workflow version** run on up to *N* devices across up to *M* clients:
  - The limits apply per run and per 15 minutes, for 90 days by default (at most 365).
  - Set one with `POST /api/v1/agents/standing-approvals/confirm`, sign the statement, then `POST /api/v1/agents/standing-approvals` with `confirmation`. It needs `agent:run` at the workflow's organization.
  - Publishing a new workflow version leaves the old approval behind, because it names the version.
  - `GET /api/v1/agents/standing-approvals?workflowId=…` lists them, and `POST /…/{id}/revoke` ends one.
  - A workflow run past its limits is refused, with the reason.
- **Delivery and expiry:** devices pick up tasks when they check in (every minute by default). A device that's offline gets its task when it's back, unless the task has expired first. Tasks never run late.
- **Status:** `GET /api/v1/agents/tasks` and `/tasks/{id}` show it: `queued` → `delivered` → `accepted` or `rejected` (with the device's reason), then the run's outcome. Devices report only on their own tasks, and they can't skip a step.


## In workflows

Built-in steps, under **Actions** and **Data** in the workflow editor:

| Step | Does | Output |
|---|---|---|
| `core.agent.run_script` | Runs an approved library script (`script`: its key; `version` optional) on `devices` (a list of device IDs, at most 25 of one client), with `parameters`. Each device checks everything itself. With `wait` (the default) the step waits for every device to finish. | `{ tasks: [{ id, deviceId, hostname, status, exitCode, stdout, stderr, reason }], allSucceeded }` |
| `core.agent.get_task` | One task (`task_id`). | The task |
| `core.agent.list_devices` | Devices in the run's organization and below, optionally by `status` and `os`. | `{ devices }` |
| `core.agent.get_inventory` | A device's latest inventory (`device_id`). | The inventory |
| `core.agent.get_evidence` | An organization's agent posture and what ran on its devices, for GRC control tests (`org_id`: the run's organization or one below it; `days`: 1 to 366, default 30). | The evidence (below) |

- **Where it can run:** a workflow reaches only devices in its own organization and below. A client's workflow can't target another client's devices.
- **Repeats:** a retried step job finds the tasks it already made instead of running the script again.
- **Waiting:** a waiting step checks its tasks every 10 seconds. By default it waits as long as an offline device may still pick the task up, plus the script's timeout. A step `timeout` overrides that.
- **Device output** in `stdout` and `stderr` is untrusted text: don't feed it into an expression that decides anything sensitive without checking it.

### Evidence for audits and GRC

"Who can run code on our endpoints, and what did they run?" is a common audit question. `GET /api/v1/agents/evidence?orgId=…&days=30` (`agent:read` at the organization) and the `core.agent.get_evidence` step answer it with one snapshot:

| Part | What it holds |
|---|---|
| `root` | The provider's signing root: fingerprint, and `custody` (`offline` or `kms`) |
| `policy` | The signed policy in force for this organization: version and date, the ceiling, whether ad-hoc scripts are allowed, the quorum and author rule, post-quantum approvals, the client's co-approval quorum, CLI-only rules, revoked approvals |
| `controls` | The organization's own controls from the portal: ceiling, ad-hoc, co-approvals |
| `approvers` | Live approvers: the provider's (and how many have a post-quantum key) and the organization's own |
| `devices` | Devices by status, and active devices by installed ceiling |
| `runs` | Runs in the period by status, ad-hoc runs, and what ran: per script version or ad-hoc run, the number of runs, successes, failures and rejections, who approved it, and when it last ran |

It's metadata only: no script sources, output or secrets.

As a **compliance control test** ([compliance.md](./compliance.md#automated-control-tests)), a workflow checks the snapshot and records the result with `core.grc.record_test`. The recorded result, with the snapshot as its data, is the control's evidence. The built-in template **Compliance test: only signed, approved code runs on endpoints** does this every morning. It passes when:
- a policy signed by an offline root is in force;
- approvals need both halves (the passkey and ML-DSA-87);
- no device refused a task in the last 30 days.

```yaml
steps:
  - id: evidence
    type: core.agent.get_evidence
    with: { days: 30 }
  - id: record
    type: core.grc.record_test
    with:
      test_id: "<the control test's ID>"
      passed: >-
        {{ steps.evidence.output.policy is not none
           and steps.evidence.output.policy.requirePostQuantum
           and steps.evidence.output.root.custody == 'offline'
           and (steps.evidence.output.runs.byStatus.rejected or 0) == 0 }}
      data: "{{ steps.evidence.output }}"
```

Events for triggers:
- `agent.device_enrolled`
- `agent.inventory_changed`
- `agent.task_finished`: succeeded, failed or `timed_out`, with `taskId`, `deviceId`, `scriptId`, `version`, `status` and `exitCode`
- `agent.task_rejected`: the device refused the task
- `agent.device_offline`: an active device hasn't checked in for 10 minutes. It's announced once, with `deviceId`, `hostname` and `lastSeenAt`.
- `agent.device_online`: it checked in again, with `offlineSince`.

## What clients see and control

In the portal, under **Huxley Agent**, a client's admins (`portal.agent:read`, and `portal.agent:manage` to change things) see:
- their devices, with each one's ceiling, version and last check-in;
- the CA fingerprints and the MSP's **signing root**: its custody (offline hardware keys or KMS) and fingerprint;
- **every run on their devices:** script, version (or *ad-hoc*), who approved it, status, exit code, reason and the first lines of output, with a **CSV export** for audits.

They can **lower** what the agent may do on their devices, to inventory only or approved scripts only, and turn off one-off scripts. Huxley stops sending scripts as soon as the change is saved. The next draft policy lists it per client (`ceilings.per_client`, `adhoc.per_client`), and once the root holder signs it, the devices enforce it themselves. Clients can't raise anything past what's installed on a device.

**Co-approval:** a client can require its own approvers' approvals as well as the MSP's, for scripts on its devices (0 to 5). Its approvers are portal contacts with `portal.agent:approve` (client approvers and admins):
- **Enrolling** works as for staff: a passkey with PRF, and an ML-DSA-87 key made in the browser and wrapped under the PRF output.
- **Approving:** they approve the MSP-approved scripts that may run on their devices (the provider's, or the client's own), in the portal, at the portal's relying party (`portal_public_url`).
- **One-off scripts:** an ad-hoc run on their devices waits for their approval too. The portal shows the full script, its parameters and the device names, and each approval covers that one run.
- **Enforcement:** Huxley refuses to send a script until the client's approvals are in. The draft policy lists the client's approvers (with their client), its quorum (`approvals.client_quorum`) and the portal's relying party (`approvals.client_rp`). Once signed, devices check the client's approvals themselves.
- **No cross-counting:** a client approver never counts towards the MSP's quorum, and the reverse.

## Updates: the release repository

Agents update through **The Update Framework** with hybrid post-quantum keys:
- **The root** is kept offline, signed with `huxley-root` and its hardware security keys.
- **Timestamp, snapshot and targets** are online `ed25519+ml-dsa-87` keys.
- **Protections:** versions never go back, expired metadata is refused, and the metadata files can't be mixed and matched. A new root must be signed by the old root as well.

The repository is a directory:
- `N.root.json`
- `timestamp.json`, `snapshot.json`, `targets.json`
- `targets/<file>`

To build it:

```sh
# Online keys (keep them as CI secrets):
huxley agent release keygen --out timestamp.key   # prints the public key
huxley agent release keygen --out snapshot.key
huxley agent release keygen --out targets.key
# The root: a draft, signed offline, then added (checked against the chain).
huxley agent release root-draft --repo repo --root-key "<root public key>" \
  --timestamp "<…>" --snapshot "<…>" --targets "<…>" --out root.draft.json
huxley-root tuf-sign --root root.json --draft root.draft.json --out 1.root.signed.json
huxley agent release root-add --repo repo 1.root.signed.json
# Each release; then a fresh timestamp at least weekly.
huxley agent release add --repo repo huxley-agent_1.2.0_amd64.deb \
  --version 1.2.0 --platform linux-x86_64-deb \
  --timestamp-key timestamp.key --snapshot-key snapshot.key --targets-key targets.key
huxley agent release timestamp --repo repo --key timestamp.key
huxley agent release check --repo repo   # verifies everything as an agent would
```

- **Rotating the root:** for a draft whose root keys change, the current holder adds their signature to the new holder's with `huxley-root tuf-sign --signed …`.
- **Detached signatures:** every release file can also carry one (`huxley agent release sign-file`, which writes `<file>.hxsig`). Linux packages and `huxley agent verify <file> --key …` check it. OS code signing (Authenticode, Apple) is for installers and EDR. Agents themselves trust only the TUF metadata.

### Serving updates and rolling them out

Point the gateway at the repository with `agents.gateway.updates_dir` (a directory you keep in step with the releases, e.g. a mounted volume). Devices ask over their own connection for the metadata and for the release they should move to, then fetch it in 512 KiB pieces. They verify every signature and hash themselves; the gateway only chooses **which** release.

Each provider sets its rollout with `GET`/`PUT /api/v1/agents/updates`. Changing it needs `agent:manage`. The response also counts how many active devices run each version.

- **`canaryPercent`** (default 10): a stable share of devices, chosen by device ID, gets a new version first.
- **`delayHours`** (default 24): everyone else waits this long after a version first appears, *and* until at least one of the provider's devices reports running it.
- **`pinnedVersion`**: stay at or below this version.
- **`paused`**: nobody moves.

Devices never move to an older version.

### Applying updates

A release is the platform's own package, and its platform names the format: `linux-x86_64-deb`, `linux-aarch64-rpm`, `macos-universal-pkg`, `windows-x86_64-msi`. A Linux device takes `deb` when it has `dpkg` and `rpm` otherwise.

- **The update root is pinned at install:** a file the package ships, `/etc/huxley-agent/update-root.json` (macOS: `/Library/Application Support/Huxley Agent/update-root.json`; Windows: `C:\ProgramData\Huxley\Agent\update-root.json`), or `update_root` in the config. Without it the agent doesn't ask for updates. The packages ship it once the project's release root exists, so until then devices are updated by redeploying the package.
- **The network process asks** every 6 hours. It reports the root version it holds, its platform and its version, and carries the metadata and the file's pieces to the core.
- **The core checks everything.** It verifies the metadata from the pinned root, takes only a release that the signed targets list for its platform and that's newer than itself, and checks the downloaded file's length and SHA-384. It keeps the download in its state directory, resuming where it stopped. The gateway only suggests which release.
- **The exec process installs it.** The core hands it the verified package before any script. It starts the installer apart from itself, because the package restarts the agent's services, including the exec process:
  - Linux: `systemd-run` (its own unit) with `dpkg -i` or `rpm -U`;
  - macOS: `installer -pkg`, in its own process group;
  - Windows: `msiexec /i /qn`, detached.
- **The local audit log records each step:** `update.verified`, `update.installing`, `update.install_started` (or `update.install_failed`), and `update.refused` with the reason.

### Signing with your own certificate

Releases are the same build for everyone. If you want your own name on them, re-sign the official release (design §6.10.7.1), for example so EDR allowlists, WDAC, AppLocker or Santa trust your publisher, or so clients see your name. `huxley agent sign` runs where your keys live: your CI, a signing machine, or with an HSM or cloud signer. **Your keys never touch the Huxley server.**

1. **Your own release keys:** a release key for detached signatures, an update root kept offline with `huxley-root`, and online timestamp, snapshot and targets keys, made as in [the release repository](#updates-the-release-repository) above.
2. **Re-sign each release:**

   ```sh
   huxley agent sign huxley-agent-1.2.0-x64.msi \
     --upstream-repo ./huxley-repo --upstream-root ./huxley-update-root.json \
     --sign-with 'signtool sign /fd sha256 /tr http://timestamp.digicert.com /td sha256 /a "%HUXLEY_SIGN_FILE%"' \
     --key own-release.key --out signed/
   ```

   - It first checks that the file is a genuine release. Either it's listed in the upstream repository, verified from the root you pinned, or `--upstream-key` checks its `.hxsig`.
   - Then it copies those bytes to `--out` and runs your `--sign-with` command on the copy. The command finds the file in `HUXLEY_SIGN_FILE`, and the platform in `HUXLEY_SIGN_PLATFORM`.
   - Last, it writes your detached signature (`.hxsig`) and prints the `huxley agent release add` command for your own repository, with the version and platform already filled in.

   | Platform | `--sign-with`, for example |
   |---|---|
   | Windows (`.msi`) | `signtool sign … "%HUXLEY_SIGN_FILE%"`, also with `/dlib` for Azure Trusted Signing; or `osslsigncode` with a PKCS#11 module, writing to a temporary file and moving it back |
   | macOS (`.pkg`) | `productsign --sign "Developer ID Installer: …"` to a temporary file, then `xcrun notarytool submit --wait` and `xcrun stapler staple` |
   | Linux (`.deb`, `.rpm`) | none: your `.hxsig` is the signature |

   The command must change the file, or `sign` stops. Anyone can check that a re-signed file is the official release apart from its signature, since the build is the same.
3. **Serve your repository:** put it at `<updates_dir>/providers/<your provider organization ID>/`. The gateway serves it to your devices instead of Huxley's, with the same rollout settings.
4. **Pin your update root on devices:** deploy your root file through your own channel and point the config at it with `update_root = "/etc/huxley-agent/own-update-root.json"`. A device verifies only the repository its pinned root signs, so all of a provider's devices move to your root together.

## Inventory

Once a device is active, it sends its inventory. The core collects it and the network process sends it. The agent checks every 15 minutes and sends only when something changed, or once a day regardless. The gateway parses it as hostile input: unknown fields are refused, every list and string is capped, and a device may send at most 12 an hour. Linux reports:

- hardware: manufacturer, model, serial, CPU, cores, memory, and whether it's a virtual machine;
- the OS name, version, kernel and architecture;
- disks (mount, filesystem, size, free space, and whether LUKS encrypts them);
- network interfaces with their MAC and IP addresses;
- installed packages (dpkg, or `rpm -qa`);
- local administrators (the `sudo`, `wheel` and `admin` groups);
- uptime, and whether a reboot is pending.

The server turns each inventory into a CMDB asset, as another source called `huxley_agent`. It uses the same rules as [asset sync](./assets.md#syncing-from-datasets):
- The device's agent id is kept under `externalIds.huxley_agent`.
- An asset is matched by that id, then by serial number, then by hostname, within the device's organization. An asset already synced from your RMM is therefore updated, not duplicated.
- Values someone changed by hand are kept.
- A device that matches nothing becomes a new **Server** or **Workstation** asset. A machine with a desktop session is a workstation.
- The name, hostname, serial number, manufacturer and model are filled in, plus whichever of the type's own fields apply: operating system, processor, memory, virtual machine and IP address.

A device's page under Engine → Endpoints shows its latest inventory and links to its asset. The full latest inventory is at `GET /api/v1/agents/devices/{id}/inventory`, which needs `agent:read`. Collecting it only reads files: nothing runs on the device on the server's behalf.

## Running the agent (Linux)

The agent is one binary, `huxley-agent`, run as three services. The `.deb` and `.rpm` packages hold the static (musl) build, so one package works on every systemd distribution. They install the binary, both units and the `huxley-agent` user. The services start once `/etc/huxley-agent/agent.toml` exists. The packages are unsigned until the project's release keys exist. CI builds them, together with the macOS `.pkg` and the Windows `.msi` (the **Agent packages** workflow), and installs each one for real.

| Service | Runs as | Does |
|---|---|---|
| `huxley-agent-core` | root | Holds the identity key, the post-quantum KEM key, the state and the local audit log in `/var/lib/huxley-agent` (0700). **It has no network.** The agent refuses IP sockets itself with seccomp, and with Landlock on Linux 6.7+, so this holds on any init system. The unit adds `IPAddressDeny=any`. |
| `huxley-agent-net` | `huxley-agent` | The only part on the network. It holds no keys: the core signs its TLS handshakes, and signs nothing but TLS 1.3 client `CertificateVerify` messages. It refuses to run as root. |
| `huxley-agent-exec` | root | Runs the scripts the core has verified, with the device's normal network, because scripts download, install and reach servers. **It holds no keys** and takes runs only from the core's exec socket, `/run/huxley-agent/exec.sock` (0600, root only, so the network process can't open it). Each run gets a directory under `/var/lib/huxley-agent-exec`, removed afterwards. |

**The identity key lives in the TPM** when the device has a TPM 2.0 the kernel exposes (`/dev/tpmrm0`):
- **Made inside the TPM.** It's an ECDSA P-256 primary key under the owner hierarchy, made in the TPM and marked so it can't leave it. The TPM derives the same key at every start, so nothing about it is stored.
- **Otherwise, a key file** in the state directory. That covers devices without a TPM, and TPMs whose owner hierarchy has a password.
- **The backing is fixed at enrolment,** since the certificate is bound to the key. A device with a key file keeps it. A device enrolled with its TPM stops, with a clear message, if the TPM is missing or was cleared (clearing gives a new key), instead of quietly making another key. Enrol it again in that case.
- `huxley-agent status` shows which backing the device has.

They talk over `/run/huxley-agent/core.sock`: 0660, owned by the `huxley-agent` group, and the core checks the caller's uid as well. The core checks everything the network process brings back. A certificate must chain to a pinned CA, carry this device's key, and name this device. A new CA bundle is accepted only if it shares a CA with the trusted one.

```sh
install -m 0755 huxley-agent /usr/bin/
install -m 0644 packaging/linux/huxley-agent.sysusers /usr/lib/sysusers.d/huxley-agent.conf
systemd-sysusers
install -m 0644 packaging/linux/huxley-agent-*.service /etc/systemd/system/
install -d -m 0755 /etc/huxley-agent
install -m 0644 agent.toml /etc/huxley-agent/agent.toml   # from Settings → Huxley agent
systemctl enable --now huxley-agent-core huxley-agent-net huxley-agent-exec
```

Why a third process? Anything the core started would inherit its no-network sandbox: seccomp and Landlock filters can't be undone. So the core verifies and the exec process runs. A compromised exec process can run code as root, but only on this device. It can't sign anything, open secrets, or approve a script.

### What a script sees

- **Parameters:** a JSON file whose path is in `HUXLEY_PARAMETERS`. They're never substituted into the source.
  - PowerShell: `$p = Get-Content $env:HUXLEY_PARAMETERS | ConvertFrom-Json`
  - Python: `json.load(open(os.environ["HUXLEY_PARAMETERS"]))`
- **Secrets:** when there are any, a JSON file in `HUXLEY_SECRETS`, readable only by root. It's overwritten afterwards, and its values are replaced with `[secret]` in the output.
- **`HUXLEY_TASK_ID`:** the task's ID.
- **Environment:** clean, with a standard `PATH`. The working directory is the run's own.
- **How it runs:** PowerShell 7 with `pwsh -NoProfile -NonInteractive -File`, and Python with `python3`. The source is hashed again just before it runs, so a script changed on disk doesn't run.
- **Limits:** the timeout kills the whole process tree. Output is capped (512 KiB for stdout and stderr together).
- **Account:** scripts run as root (SYSTEM). Approval covers the account, so a later low-privilege option can't be used to run a script approved for it as root.

## Running the agent (macOS)

The same binary (universal: Intel and Apple silicon) and the same three processes, under launchd. The `.pkg` installs the three daemons and creates the `_huxleyagent` account. The core waits until the config arrives at `/Library/Application Support/Huxley Agent/agent.toml`, for example from MDM. The package is unsigned until the project's Apple Developer ID exists; then it's signed and notarized. The network process runs as `_huxleyagent`. The core runs as root under a launchd **sandbox profile that refuses IP traffic**, while its local socket to the network process stays open. Setting that profile from inside the process would need foreign-function calls the codebase forbids, so launchd applies it. The exec daemon (`com.usehuxley.agent.exec`) runs as root without that profile, so scripts have the network. It holds no keys and takes runs only from the core's root-only exec socket, `/var/run/huxley-agent/exec.sock`.

On macOS the inventory comes from the system's own tools, run by absolute path with no shell:

| Tool | Reports |
|---|---|
| `sw_vers` | The OS name and version |
| `sysctl` | Model, CPU, memory, virtual machine, boot time |
| `ioreg` | The serial number and platform UUID |
| `df` | Disks |
| `fdesetup` | FileVault on the system volume |
| `ifconfig` | Network interfaces |
| `system_profiler` | Applications in `/Applications` |
| `dscl` | Members of the admin group |

Some facts need privacy permissions that an MDM configuration profile (PPPC) can pre-grant. Without them, the agent reports less.

## Running the agent (Windows)

Three services from the same `huxley-agent.exe`. The `.msi` installs the services, the firewall rules and the ACLs, and so does `packaging/windows/install.ps1`. Put the config at `C:\\ProgramData\\Huxley\\Agent\\huxley-agent.toml` through Intune, GPO or your RMM, before or after installing; the core waits for it. The MSI is unsigned until the project's code-signing certificate exists.

| Service | Runs as | Does |
|---|---|---|
| `HuxleyAgentCore` | LocalSystem | Holds the keys, encrypted with DPAPI so only SYSTEM on this machine can read them, plus the state and local audit log in `C:\ProgramData\Huxley\Agent` (SYSTEM and Administrators only). **It has no network:** Windows Firewall rules block its service SID in both directions. |
| `HuxleyAgentNet` | `NT SERVICE\HuxleyAgentNet`, its own virtual account | The only part on the network. It holds no keys. |
| `HuxleyAgentExec` | LocalSystem | Runs the scripts the core has verified, with the network. It holds no keys. Runs go through the pipe `\\.\pipe\huxley-agent-exec`, which admits only SYSTEM, never the network service. Each run gets a directory under `C:\ProgramData\Huxley\Agent\runs`. |

**The identity key lives in the TPM** when the machine has one. It's a persisted, non-exportable ECDSA P-256 machine key (*Huxley Agent Identity*) in CNG's Microsoft Platform Crypto Provider. Without a TPM, it's a DPAPI-encrypted key file. As on Linux, a device keeps the backing it enrolled with. The few CNG calls this takes are in `huxley-agent-tpm-win`, the workspace's only crate with `unsafe` code, with every block documented.

They talk over the named pipe `\\.\pipe\huxley-agent-core`. Its access list admits only SYSTEM and the network service's SID. Network logons are refused, and so are remote clients.

On Windows the inventory comes from WMI, plus the registry's uninstall keys for installed programs:
- OS and edition (a Windows Server edition makes a Server asset);
- manufacturer, model, BIOS serial, processor, memory, and whether it's a virtual machine;
- fixed disks, with BitLocker protection status;
- network adapters with their MAC and IP addresses;
- installed programs;
- members of the local Administrators group;
- the last logged-on user;
- uptime, and whether Windows Update is waiting for a reboot.

On the device:
- `huxley-agent status` shows the enrolment state, organization, certificate expiry, capability ceiling and the pinned CA's SHA-384 fingerprint. Compare the fingerprint out of band.
- `huxley-agent verify-log` checks the local audit log's hash chain. The log records the core starting, enrolment, each certificate stored or refused, status changes, and any signing request it refused.

## Backups

The gateway's login lives in PostgreSQL's roles, not in the database, so `pg_dump` doesn't carry it. After a restore, run `huxley admin prepare-restore` (it creates the `huxley_agent_gateway` role), then recreate the login as [backup.md](./backup.md) describes.
