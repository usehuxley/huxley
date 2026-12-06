# ADR-117: An optional Huxley agent, which a server compromise alone can't use to run code

- **Status:** Accepted (owner's decision)
- **Date:** 2026-12-02
- **Extends:** ADR-013
- **Amended by:** ADR-123 (2026-12-06): built before 1.0, CNSA 2.0 suites, hybrid approvals, CLI-only root ceremonies. The placement and Ed25519 + ML-DSA-65 below are superseded.

## Context

ADR-013 sends work inside customer networks through integrations (RMM script execution, Intune, Azure Arc) and leaves a first-party agent as a future possibility. Two cases aren't served well by that: MSPs, or clients, without an RMM, and RMMs whose integrations are too limited (no script output, no parameters, slow polling, poor scoping). An agent fixes both, but it would make Huxley a way to run code on every endpoint of every client at once. Kaseya VSA (2021) is the case to design against.

## Decision

- **Build an optional agent after 1.0** for Windows, macOS and Linux (design §6.10). Integrations stay the default. Scope: inventory, approved signed scripts, self-update. No remote control, shell, patching or AV.
- **Compromising the Huxley server alone must not be enough to run code on an endpoint.** Endpoints decide from trust roots pinned at install:
  - an **org root key** per provider org signs policy (approvers, dispatch keys, revocations, limits). Custody is the implementor's choice: offline hardware (at least two keys, optional Shamir 2-of-3 backup) or an external KMS under a separate identity;
  - scripts are approved with **passkeys** (WebAuthn assertions over the script's hash, schema and scopes), verified offline by agents; ad-hoc scripts need a passkey per run;
  - each run is a **task envelope** signed by the server's dispatch key, bound to device, org, nonce and expiry, with parameters as typed data;
  - each device has a **capability ceiling** (`inventory`, `scripts`, `scripts+adhoc`) set at install. It can be lowered remotely, but only raised locally or by root-signed policy. Unset means `inventory`.
- **Hybrid post-quantum signatures from the start** (ADR-120): Ed25519 + SLH-DSA for the org root and TUF root, Ed25519 + ML-DSA-65 for the dispatch key and TUF online roles. Both halves must verify.
- **A separate gateway service and CA**, with its own database role. Agents connect outbound only. Everything they send is hostile input, and identity comes from the cert.
- **Binaries are never built per org.** Per-org config goes next to the signed release build. Implementors may re-sign releases with their own code-signing cert, off the server (`huxley agent sign`). Updates use TUF.
- **Clients see and limit the agent** in the portal: devices, ceilings, root custody mode and fingerprint, run history, lowering ceilings, co-approval.
- **A blast-radius guard** asks for a passkey above 25 devices or more than one client, counts over a sliding window, and uses expiring standing approvals for scheduled workflows. It guards against mistakes and stolen accounts, not server compromise.
- **Free, with no device limits**, under Huxley's license.
- **Order:** threat model, envelope spec and external review before 1.0 (A0); inventory only in 1.1 (A1); signed scripts in 1.2 after a pen test (A2); updates and own signing (A3), then ad-hoc scripts and client co-approval (A4). Relays and OpenRC wait until asked for.

## Consequences

- MSPs without an RMM get inventory and script execution, and those with one get a hardened path where its integration falls short. Workflows use the same actions either way.
- The agent is a large, security-critical component: three platforms, code signing on two of them, an update channel, and external reviews. It's kept off the road to 1.0, except the paper work and the API shape check.
- The offline root mode adds friction when approvers or policies change, and losing every root key means redeploying config to devices. That's the price of the server not being able to sign policy.
- The server-side guards (blast radius, quotas) don't hold against a compromised server, and the design doesn't claim they do.
