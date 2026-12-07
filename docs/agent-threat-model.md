# Huxley agent: threat model and protocol

This is the A0 deliverable for the Huxley agent (design §6.10, ADR-117, ADR-123). It has two parts: a STRIDE threat model for each component, and the wire formats the components exchange. The cryptography lives in `crates/huxley-agent-crypto`, which the agent, the gateway, the worker and the `huxley` CLI all share. The external pen test reviews this document along with the code.

The rule behind everything here:

> Compromising the Huxley server (API, database, worker or agent gateway) is not enough on its own to run arbitrary code on an endpoint.

## Assets and trust boundaries

| Asset | Where it lives | Who must never get it |
|---|---|---|
| Org root private seeds | Wrapped per hardware key (offline mode) or by a KMS key under a separate identity (KMS mode) | The Huxley server, in clear |
| Approver ML-DSA-87 seeds | Wrapped under each passkey's PRF output, stored on the server | Anyone without the passkey |
| Dispatch key | Huxley worker, sealed with the KEK | Gateway, agents |
| Agent CA key | Huxley, sealed with the KEK; separate from the runner CA | Gateway (it gets only its own certificate) |
| Device identity key | TPM / Secure Enclave / DPAPI / root-only file | The server, other devices |
| Device KEM key | TPM-sealed blob / DPAPI / Keychain / root-only file | The server, other devices |
| Script content and parameters | Database, envelopes | Other orgs' agents |
| Run secrets | Vault; sealed to one device in its envelope | Gateway, queue, other devices |

The trust boundaries are:

1. **Endpoint ↔ gateway** (internet): mTLS 1.3 with X25519MLKEM768 only, pinned gateway CA.
2. **Gateway ↔ database and queue**: its own database role, with grants only on agent tables, and RLS by org.
3. **Worker ↔ queue**: the worker signs envelopes. The gateway only relays them.
4. **Browser ↔ API**: approvers and admins. The server serves the JavaScript, so this boundary can't protect the server from itself (§6.10.3.9).
5. **CLI ↔ security key** (CTAP2): root ceremonies and CLI approvals. The CLI computes and shows what it signs itself.
6. **net ↔ core** on the endpoint: a local socket or named pipe with peer credentials checked. Core trusts nothing net says.

## STRIDE per component

### Endpoint agent: `huxley-agent-core` (privileged, no network)

| Threat | Example | Control |
|---|---|---|
| **S**poofing | A forged envelope or policy | Every envelope is checked against the dispatch keys listed in the current root-signed policy, and the policy against the pinned root fingerprint (`Signed::verify`). Both halves must verify |
| **T**ampering | A script swapped on disk after it's verified | The hash is checked again just before execution; the run directory's ACL allows only the run's account |
| | Edited config that raises the ceiling | Config is writable only by SYSTEM/root. Raising the ceiling locally is allowed by design: a local admin already controls the device |
| **R**epudiation | "The agent never received that task" | Append-only, SHA-384 hash-chained local log of every envelope received, accepted or rejected, also sent to the OS event log |
| **I**nformation disclosure | Secrets left behind after a run | Secrets are sealed to the device's KEM key, written to a file only the run account can read, wiped afterwards, and scrubbed from output |
| **D**enial of service | Huge envelopes or policies | Size caps before parsing (`MAX_PAYLOAD_BYTES`, `MAX_SIGNATURES`, `MAX_STATEMENT_BYTES`); nothing is parsed before it's verified |
| **E**levation | A script approved as low-privilege dispatched as SYSTEM | `run_as` is part of the approval statement; the envelope's `run_as` must match it |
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

### Endpoint agent: `huxley-agent-net` (unprivileged, network)

| Threat | Control |
|---|---|
| A malicious gateway sending crafted data | net only forwards opaque signed objects to core; net is not root; parsers are fuzzed |
| A network attacker downgrading key exchange | X25519MLKEM768 is the only group offered or accepted |
| Recorded traffic decrypted later | ML-KEM in TLS, plus ML-KEM-1024 sealing for secrets inside envelopes |
| Impersonating core on the local socket | Peer credentials checked on both ends (SID or uid) |
| Stealing a device's identity key (to impersonate it) | With a TPM, the key is made in it and can't leave it: on Linux a `fixedTPM` primary key, on Windows a non-exportable Platform Crypto Provider key. Elsewhere, and on macOS until the agent is signed for the Secure Enclave, it's a root-only file (DPAPI-encrypted on Windows). A device enrolled with its TPM stops rather than accept a different key |
| A compromised net using the identity key | The key stays in core; net presents the certificate, and core signs only TLS 1.3 client `CertificateVerify` messages (64 spaces, the client context string, a SHA-256 or SHA-384 transcript hash), refusing and logging anything else |
| A compromised net feeding core a certificate or CA | Core accepts a certificate only if it chains to a CA trusted now, carries this device's identity key, and names this device and an organization; a new CA bundle only if it shares a CA with the current one |

### Agent gateway

| Threat | Example | Control |
|---|---|---|
| Spoofing | A stolen device certificate | Short-lived (7-day) certificates bound to {device, org}; revocation checked on every call; clone detection when two devices share an identity |
| | An agent certificate used against the runner gateway | Separate CA, EKU and policy OID; neither gateway trusts the other's CA |
| Tampering | Inventory claiming another device or org | Device and org come from the certificate only, never from payload fields |
| Repudiation | | Every enrolment, approval, revocation and rejected task is in Huxley's audit log and SIEM stream |
| Information disclosure | A gateway compromise reading secrets | The gateway's database role can't read the vault, workflows or other tables; run secrets are sealed to devices |
| Denial of service | A device flood | Rate limits per device, org and IP; payload and connection caps; pending approval for new devices |
| Elevation | A compromised gateway running code on endpoints | It can't sign envelopes (no dispatch key) or policy (no root). The most it can do is withhold or replay messages, and replays fail on nonce and expiry |

### Worker (dispatch)

| Threat | Control |
|---|---|
| A stolen dispatch key | It can only sign envelopes for scripts that already have valid approvals, within their scopes and the device ceilings. It's rotated through the policy, which lists the current dispatch keys |
| A mass run by a compromised technician account | Blast-radius guard: a passkey confirmation above 25 devices or more than one client, sliding-window counts, expiring standing approvals |
| Parameters used for injection | Parameters are typed JSON checked against the approved schema, passed as a file, never spliced into code |

### Signing flows (root and approvals)

| Threat | Control |
|---|---|
| The server showing one policy and signing another | Root ceremonies only in the CLI, which shows a diff and signs locally |
| The server swapping what an approver approves | Quorum, client co-approval, CLI approvals (origin `huxley-cli:`, which agents can require), after-the-fact visibility in the local log and the portal |
| An ad-hoc approval reused for another run, device or input | The approval covers the source hash, exact parameters, listed devices, account and expiry (at most 24 hours); each device remembers it until it expires and runs it once; ad-hoc needs the installed ceiling, the root-signed policy and the client's own switch all on |
| A quantum attacker forging an approver's signature from the public key in the policy | Hybrid approvals: WebAuthn + ML-DSA-87, both required by default |
| A stripped post-quantum half | An approver with a PQ key listed must always produce it; a missing half fails even when the policy allows classical approvals |
| A lost root key | At least two hardware keys, optional Shamir 2-of-3, or redeploying config through MDM/GPO/RMM |
| A stateful-signature state reused across copies | SLH-DSA is stateless (ADR-123) |

### Update channel (A3)

| Threat | Control |
|---|---|
| A malicious update to every agent | TUF with an offline hybrid root; targets, snapshot and timestamp roles; rollback, freeze and mix-and-match protection |
| A quantum attacker forging update metadata | Every TUF role key is hybrid |
| An installer swapped in transit | OS code signing plus a detached `ed25519+ml-dsa-87` release signature, checked by `huxley agent verify` |
| A compromised gateway or network process offering a bad release | The core verifies the metadata from the root pinned at install, takes only a listed release for its own platform and newer than itself, and checks the file's length and SHA-384; the network process only carries bytes |
| A compromised gateway withholding updates | Not prevented: it can delay a release, but never substitute or downgrade one, and replayed old metadata expires (freeze protection) |
| An installer stopped half way by the restart it causes | The exec process starts it apart from itself (its own systemd unit, process group or detached process) |
| An implementor's re-signing used to launder a modified build | `huxley agent sign` re-signs only a file listed in the upstream repository (checked from a pinned root) or carrying the upstream release signature; the re-signed file differs from the official build only by its signature |
| A provider's own repository served to another provider's devices | Each device verifies only the repository its pinned update root signs; the gateway picks `providers/<id>/` by the device's own provider |

### Residual risks (stated, not solved)

- An attacker who holds the server can wait for a legitimate browser approval and swap what it covers. The mitigations above reduce this risk, but don't remove it.
- An attacker who controls both the server and its KMS access can sign policies in KMS mode. That's why offline mode is recommended.
- A device installed while the server is compromised can be given an attacker's root. To avoid this, deploy the root fingerprint through the MSP's own channel and check it out of band.
- The server-side guards (blast radius, quotas) don't hold against a compromised server.

## Protocol

### Suites

| Suite ID | Classical | Post-quantum | Used for |
|---|---|---|---|
| `ed25519+slh-dsa-sha2-256s` | Ed25519 | SLH-DSA-SHA2-256s | Org root (offline), TUF root |
| `p384+slh-dsa-sha2-256s` | ECDSA P-384/SHA-384, DER | SLH-DSA-SHA2-256s | Org root in a KMS without Ed25519 |
| `ed25519+ml-dsa-87` | Ed25519 | ML-DSA-87 | Dispatch key, TUF online roles, releases |
| `webauthn+ml-dsa-87` | WebAuthn assertion (ES256 or EdDSA) | ML-DSA-87 | Approvals |
| `x25519+ml-kem-1024` | X25519 | ML-KEM-1024 | Secrets sealed to a device |

**Hybrid signatures.** Both halves sign `huxley-agent\n<label>\n<suite>\n<payload>`. The signature bytes are `u16 BE length of the classical half ‖ classical ‖ post-quantum`. A verifier computes both halves, then fails if either fails.

**Public keys** are both halves concatenated (32 or 97 bytes of classical key, then the PQ key), carried as `{"suite", "key": base64url}`.

**Fingerprints** are `hxaf_` + base64url(SHA-384(`huxley-agent\nfingerprint <kind>\n<suite>\n<public bytes>`)), with kind `signature`, `kem` or `approver`. People compare them as 24 groups of four hex digits.

### Signed objects

```json
{ "label": "policy v1" | "envelope v1" | "release v1",
  "payload": "<base64url of the exact signed bytes>",
  "signatures": [ { "key": "hxaf_…", "suite": "…", "sig": "<base64url>" } ] }
```

The verifier checks the label first, then that each **required** key has a valid signature with an **allowed** suite. Only then does it decode the payload. Unknown fields are refused. Payloads are capped at 4 MiB and signatures at 16.

### Policy (payload of a `policy v1` object, signed by the org root)

```json
{ "version": 42,                         // monotonic; older versions are refused
  "org_id": "…",
  "root": { "suite": "…", "key": "…" },  // the key that must have signed this
  "next_root": { … } | null,             // during rotation: both must sign
  "suites": {                            // accepted per role; anything else is refused
    "root":     ["ed25519+slh-dsa-sha2-256s"],
    "dispatch": ["ed25519+ml-dsa-87"],
    "approval": ["webauthn+ml-dsa-87"],
    "kem":      ["x25519+ml-kem-1024"] },
  "dispatch_keys": [ { "suite": "…", "key": "…", "not_after": "…" } ],
  "approvers": [ { "id": "…", "key": <ApproverKey>, "client_org_id": null } ],
  "approvals": {
    "require_post_quantum": true,
    "origins": ["https://huxley.example.com", "huxley-cli:"],
    "rp_id": "huxley.example.com",
    "quorum": { "default": 1, "author_may_approve": false },
    "cli_only_scripts": [] },
  "revoked_approvals": ["<approval digest, base64url>"],
  "ceilings": { "default": "scripts", "per_client": { "<org id>": "inventory" } },
  "adhoc": { "enabled": false, "per_client": {} } }
```

An agent accepts a policy only if it is signed by the pinned root (or, during a rotation, by both the old and the new root), has a higher version than the one it holds, names this device's org, and lists only suites the agent supports.

### Approval statement (approved by passkey + ML-DSA-87)

```json
{ "kind": "script",
  "org_id": "…", "script_id": "…", "version": 7,
  "script_sha384": "<base64url>",
  "parameter_schema_sha384": "<base64url>",
  "scopes": { "orgs": ["…"], "device_groups": [], "os": ["windows"] },
  "run_as": "system" | "low-privilege",
  "approved_at": "…" }
```

The WebAuthn challenge is SHA-384(`huxley-agent\napproval v1\n` ‖ statement bytes). The ML-DSA-87 half signs `huxley-agent\napproval v1\nwebauthn+ml-dsa-87\n` ‖ that digest. An ad-hoc run uses `"kind": "adhoc"`, with the script content hash, the parameters and the target devices in the statement.

### Task envelope (payload of an `envelope v1` object, signed by a dispatch key)

```json
{ "envelope_version": 1,
  "task_id": "…", "nonce": "<base64url, 32 bytes>",
  "org_id": "…", "device_id": "…",
  "script_sha384": "…",
  "approvals": [ <Approval> ],           // enough to meet the quorum
  "parameters": { … },                  // validated against the approved schema
  "secrets": <Sealed> | null,           // sealed to this device; context = task_id ‖ device_id
  "not_before": "…", "expires_at": "…",
  "run_as": "…",
  "limits": { "timeout_s": 600, "output_bytes": 1048576 } }
```

Core runs it only if every check in design §6.10.3.4 holds, including that the nonce hasn't been used before `expires_at`, and the local log records the result either way.

### Sealed secret

```json
{ "suite": "x25519+ml-kem-1024", "x25519": "…", "ml_kem": "…", "nonce": "…", "ciphertext": "…" }
```

The AES-256-GCM key is HKDF-SHA-384 with salt `huxley-agent\nseal v1\nx25519+ml-kem-1024`, input `ss_mlkem ‖ ss_x25519 ‖ ct_x25519 ‖ pk_x25519`, and info `aes-256-gcm key`. The associated data is `huxley-agent\nseal v1\n` ‖ context.

### Wrapped seeds

The PRF / `hmac-secret` input is the first 32 bytes of SHA-384(`huxley-agent\nprf salt\n<purpose>`). The wrapping key is HKDF-SHA-384 with salt `huxley-agent\n<purpose>` over the PRF output, used with AES-256-GCM. The associated data names the purpose and the credential ID.

## RMM action shapes (A0 check)

The plan asked whether the RMM packs' script actions have the shape the Huxley Agent integration will use, before the API freeze. They don't share one, and they don't need to. Each RMM pack is a thin OpenAPI import of that vendor's own API: ConnectWise Automate's `runCommand` and `getCommandResults` take Automate's command objects. ImmyBot and Microsoft Graph have no generic script action. The API freeze covers how workflows call integration actions, and that doesn't change. The Huxley Agent integration defines its own actions (`run_script`, `get_job`, `get_job_output`, `wait_for_job`, `get_inventory`, `list_devices`). They use typed inputs and outputs and are called like any other integration's, so nothing has to change in the RMM packs before the freeze.
