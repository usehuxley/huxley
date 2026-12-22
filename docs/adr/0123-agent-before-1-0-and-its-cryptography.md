# ADR-123: The Huxley agent is built before 1.0, with CNSA 2.0 suites and hybrid approvals

- **Status:** Accepted (owner's decision on placement; suites reviewed against ADR-120)
- **Date:** 2026-12-06
- **Amends:** ADR-117, ADR-120

## Context

ADR-117 placed the agent after 1.0, with only its threat model and specs (A0) before. The agent is the most security-critical part of Huxley and needs an external pen test. Huxley 1.0 already gets one; an agent shipped after it would need a second, separate test of the same depth.

ADR-120 (December 2026 NSA guidance) set hybrid post-quantum cryptography for everything Huxley chooses. Reviewing the agent design against it found four gaps:

1. **Passkey approvals were classical only** (ES256 or EdDSA). Approvals are long-lived, verified offline by every agent, and the approvers' public keys are published to every device in the policy. That's the exposure ADR-120 says to remove first among signatures.
2. **Secrets sent to devices** were "encrypted to the device's key" with no algorithm named. Device keys live in TPMs and the Secure Enclave, which only do classical curves. That's recorded-traffic exposure, the most urgent kind.
3. **The update framework** (`tough`) doesn't support post-quantum key types, so the TUF design couldn't be hybrid as written.
4. **No suites were pinned down** (which ML-DSA and SLH-DSA parameter sets, which digests), and the agent ↔ gateway link allowed a classical fallback it doesn't need, since both ends are Huxley's.

The review also found a design weakness not tied to quantum computing: a browser ceremony runs JavaScript served by the Huxley server, so a compromised server could show an approver or a root key holder one thing and have their key sign another.

## Decision

- **Build every agent phase (A0–A4) before 1.0**, behind a feature flag that is off by default. The one external pen test covers the agent, its gateway, its signing flows and its update channel.
- **Where Huxley controls both ends, the agent uses CNSA 2.0 parameter sets**, always hybrid: Ed25519 + ML-DSA-87 for dispatch, TUF online roles and release signatures; X25519 + ML-KEM-1024 (X-Wing-style combiner, HKDF-SHA-384, AES-256-GCM) for secrets sent to devices; SHA-384 for digests and the local audit chain.
- **Roots use Ed25519 + SLH-DSA-SHA2-256s** (ECDSA P-384 + SLH-DSA-SHA2-256s in KMSs without Ed25519). CNSA 2.0 names LMS/XMSS for software signing, but those are stateful, and these roots are deliberately copied (two or more hardware keys, Shamir shares, KMS wrapping). Copies of a stateful key reuse state and break it. SLH-DSA is stateless on the same hash assumptions.
- **Approvals are hybrid**: a WebAuthn assertion plus an ML-DSA-87 signature over the same SHA-384 digest. The ML-DSA seed is stored on the server encrypted under the passkey's PRF output, so it is unlocked by the same tap. Hybrid approvals are required by default; an org can allow classical-only approvals through a root-signed policy, shown in the portal.
- **Agent ↔ gateway TLS allows X25519MLKEM768 only**, moving to SecP384r1MLKEM1024 when rustls supports it. Certificates stay classical (P-384 CA, P-256 hardware-backed device keys) until rustls verifies ML-DSA certificates; they don't decide what runs.
- **Updates use TUF with hybrid keys.** A3 extends `tough` or implements the client side of the TUF spec. Release artifacts get a detached `ed25519+ml-dsa-87` signature next to the classical OS code signatures.
- **Root ceremonies run only in the `huxley` CLI**, which shows what it signs. `huxley agent approve` gives approvers the same independence, and a root-signed policy can require CLI approvals, which agents check through the assertion's origin.
- **Crypto agility is part of the format:** every signed object is `{suite, payload bytes, signatures}` with a domain label; policy lists the accepted suites per role and a minimum; agents report the suites they support.
- Packs stay on Ed25519 + ML-DSA-65 (ADR-120).

## Consequences

- 1.0 moves back by the size of the agent. The held Phase 13 items (API freeze, accessibility, i18n) still come last, so the agent's API is covered by the freeze.
- SLH-DSA comes from RustCrypto's `slh-dsa` crate, since aws-lc-rs doesn't offer it yet. Its signatures are about 29 KB and slow to make, which is fine for a key used a few times a year; the pen test reviews its use.
- Approvers need passkeys with PRF (current Chrome, Edge, Safari and Firefox, Windows Hello, and FIDO2 security keys with `hmac-secret`). The UI checks this when a passkey is enrolled for approvals.
- Envelopes are larger (about 4.6 KB for an ML-DSA-87 signature, 1.6 KB for an ML-KEM-1024 ciphertext). Negligible next to scripts and their output.
- A server compromise can still wait for an approver to approve something in the browser. Quorum, client co-approval, CLI-only rules and after-the-fact visibility are the mitigations; the design says so rather than claiming more.

## Amendment (2026-12-21): which secrets a script gets

The design said secrets are "a separate field, encrypted to the device's hybrid KEM key", but not how a script asks for one or who may fill it. Decided (sc-207):

- **A script version declares named secret slots** (up to 8; `[a-z][a-z0-9_]*`). The slots' names are part of the signed script statement (`secrets`), so approvers see and sign them, and a version that adds or renames one needs approving again. A statement with no slots leaves the field out and keeps its exact bytes, so existing approvals still verify.
- **Each slot is filled from a vault item at run time**, never from a value typed into the run or the workflow. The person, or the identity a workflow run acts as (who started it, or its run-as service account), needs `vault:reveal` where the item is, with the vault module on there. `core.agent.run_script` takes item IDs per slot; values never enter the workflow's context.
- **An item must belong to each target device's own client or its provider**, checked per device, so a run across clients can't carry one client's credential to another.
- **The server reveals each item once per run** (a vault reveal, recorded with the script as the reason), builds `{ slot: value }` in memory only, and **seals it to each device's `x25519+ml-kem-1024` key** with the task ID as context. The envelope names the sealed JSON's SHA-384. The values are never stored unsealed or logged; the run's audit record names the vault item per slot.
- **The device checks twice:** before accepting, that sealed secrets match the envelope's digest and that the approved statement declares slots at all (ad-hoc statements never do); after opening, just before the run, that every name is a declared slot. A failure there is reported as `rejected`, like any refused task.
- **Ad-hoc runs never carry secrets.** The server refuses them; the device would too.

## Amendment (2026-12-21): which vault items may fill a slot

The first amendment let a run fill a slot from any vault item the person running it may reveal, at the device's client or its provider. Vault items are flat per-organization lists that any technician with `vault:manage` can add to, and one approval covers a provider-wide script on every client's devices, so approvers couldn't say *which* credential a script may get. Decided (sc-227, option A now, option C later):

- **A script version may limit each slot to a list of vault item IDs** (up to 20 per slot), stored with the slot (`allowedItems`). The statement carries them as `secretItems: { slot: [item ids] }`, sorted, and leaves the field out when no slot is limited, so statements without limits keep their exact bytes. Adding, changing or removing a limit is a new version and needs approving again.
- **The server refuses a run** (API, its passkey confirmation, and the `core.agent.run_script` step) whose item for a limited slot isn't on the list. The existing checks still apply: `vault:reveal` at the item's organization, and the item at each device's client or its provider.
- **The device checks it too.** When the statement limits a slot, the dispatch-signed envelope carries `secretItems: { slot: item id }`; the verifier refuses the task (`rejected`) unless every limited slot names one of its approved items, and refuses items named for undeclared slots or without secrets. Only the slot's name is logged. The envelope leaves the field out when the statement limits nothing, so agents from before this change still read every task for unlimited scripts; a limited statement is one they can't parse, so they refuse it rather than run it unchecked.
- **The IDs are this installation's.** Packs and Git sync write slots without them; installing or syncing a script keeps the local limits for slots of the same name, and a new script arrives with none.
- This still trusts the server to tell the truth about which item a sealed value came from: the item ID is signed by the dispatch key, not by the vault. It stops a technician (or a workflow author) from pointing an approved script at another credential, which was the gap.
- **Planned: option C (sc-229), signed per-client bindings.** A provider-wide script that should use each client's own credential needs a different item per client, which a flat allow-list can only express by listing every client's item. Option C has approvers sign a binding per client (slot → that client's item), so the device checks that the item belongs to a binding for its own client.
