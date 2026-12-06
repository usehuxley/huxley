# ADR-120: Post-quantum cryptography

- **Status:** Accepted (owner's decision)
- **Date:** 2026-12-03
- **Amended by:** ADR-123 (2026-12-06), for the agent's suites and hybrid approvals

## Context

In December 2026, Anthropic published a theoretical algorithm against the module-lattice problems behind ML-KEM and ML-DSA. The NSA, CISA and the main cloud and AI vendors then told system owners to move to post-quantum cryptography now, and to build systems whose algorithms can be changed later. The research doesn't break any deployed system: it is far from practical, and it doesn't touch RSA, elliptic curves, AES or SHA-2. It does lower long-term confidence in structured lattices, the basis of both new standards.

Two threats matter, and they differ in urgency:

- **Recorded traffic.** TLS recorded today can be decrypted once a quantum computer can solve its key exchange. This is a risk now, for anything still secret in ten years: credentials, client data, scripts and their output.
- **Forged signatures.** These need a quantum computer at the moment of the attack, so there is more time. But trust anchors (keys pinned in configs, on endpoints, in packs installed long ago) are hard to replace once deployed.

What Huxley used before this ADR:

| Use | Algorithm | Quantum exposure |
|---|---|---|
| TLS key exchange: runner gateway, outbound HTTPS, SMTP, IMAP, PostgreSQL | X25519 / P-256 through rustls's `ring` provider, which has no ML-KEM | Recorded traffic |
| Browser to Huxley | The reverse proxy's choice. Compose's Caddy 2.10+ already does X25519MLKEM768; the AWS ALB policy was classical | Recorded traffic |
| Pack and registry-index signatures | Ed25519 | Forgery |
| Runner CA and certificates | ECDSA P-256; 7-day runner certificates, 10-year CA | Forgery |
| Secrets at rest, signed links, webhooks, hashes, passwords | AES-256-GCM, HMAC-SHA-256, SHA-256, Argon2id | None that matters: Grover's algorithm at most halves their strength |
| Passkeys, identity provider tokens, third-party webhook schemes | ES256, RS256 and others | Forgery, but chosen by authenticators, IdPs and vendors, not by Huxley |

## Decision

- **Hybrid, never post-quantum alone.** Every public-key operation Huxley adds or changes pairs a classical algorithm with a post-quantum one, and requires both. If structured lattices fall, Huxley is no weaker than it is today.
- **TLS uses aws-lc-rs everywhere, with X25519MLKEM768 first.** `huxley` installs aws-lc-rs as rustls's provider for the whole process before anything else. The `ring` provider is removed from the TLS stack, including openidconnect's HTTP client, so no library can fall back to it. Peers without ML-KEM still connect with X25519.
- **Deployment templates turn it on at the edge.** The AWS ALB uses `ELBSecurityPolicy-TLS13-1-2-Res-PQ-2025-09`. Caddy already does it. The docs say what to check for other ingresses, proxies and PostgreSQL.
- **Signatures name their algorithm, and verifiers accept only what they are told to.** Packs and registry indexes move from Ed25519 to `ed25519+ml-dsa-65`. A signature is valid only if both halves verify. Instances trust a key by its fingerprint, which covers both halves, so trusted-key settings stay short.
- **Long-lived roots use hash-based signatures.** For keys that are rarely used and hard to replace, such as the agent's org root key (ADR-117, §6.10), the post-quantum half is SLH-DSA. It depends only on hash functions, not lattices, so it isn't affected by this research. Its large, slow signatures don't matter for a key that signs a few times a year. Keys that sign often, such as per-task envelopes, use ML-DSA.
- **Symmetric cryptography stays.** AES-256-GCM, HMAC-SHA-256, SHA-256 and Argon2id need no change. TOTP stays on HMAC-SHA1 because authenticator apps require it, and HMAC doesn't depend on SHA-1's collision resistance.
- **Out of Huxley's hands.** Passkeys, IdP tokens and third-party webhook schemes change when their ecosystems do. Huxley follows them, and its algorithm checks stay configurable.

## Consequences

- TLS recorded from Huxley's connections can't be decrypted later. A test checks that each connection type, the runner gateway included, negotiates X25519MLKEM768 with a server that offers nothing else.
- aws-lc-rs was already compiled in (object storage and the AWS SDK use it), so builds need nothing new, and `ring` is no longer used for TLS.
- Hybrid signatures are bigger: about 3.4 KB per pack or index signature, against 64 bytes for Ed25519. That's negligible next to a pack.
- Pack and registry keys change format, so existing signed packs and the published registry are re-signed. There are no installs to migrate before 1.0.
- The runner CA stays ECDSA until rustls and webpki can verify post-quantum certificates. Runner certificates last 7 days, and the CA lasts two years and rotates yearly (see below), so the exposure is small and switching algorithms later is an ordinary rotation.
- **Runner CA rotation (PQ3).** A CA is good for two years. After one, a new CA takes over issuing runner certificates, and the old one stays trusted for another year. Runners receive the bundle of trusted CAs when they renew (weekly). The gateway's own certificate keeps coming from the old CA until it has 120 days of trust left, by which time every active runner has the new one. The gateway checks hourly and switches certificate and trust without a restart. `huxley admin rotate-runner-ca --retire-previous` rotates at once and stops trusting the old CAs, for a suspected key leak; Huxley's runners then enrol again. CAs made before this get a ten-year expiry recorded and rotate a year after they were made.
- Passkey approvals for agent scripts (ADR-117) were to be ES256 until authenticators support post-quantum algorithms. ADR-123 makes them hybrid now: the passkey's PRF unlocks an ML-DSA-87 key that signs alongside the assertion.
