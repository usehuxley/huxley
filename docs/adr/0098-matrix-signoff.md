# ADR-098: Clients sign off the responsibility matrix in the portal; the sign-off keeps what they signed

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

A compliance program's shared responsibility matrix (ADR-097) says which controls are the MSP's, the client's, shared, or a third party's. MSPs need the client to agree to it, and to be able to show later what the client agreed to, because it decides who was responsible when something goes wrong.

## Decision

- **Staff ask; the client signs in the portal.** Asking sets the program's request time and emits `grc.signoff_requested`, so a workflow can email them. Client approvers and admins (portal permission `portal.compliance:read`) see their company's active programs and the matrix, and sign by typing their full name and agreeing. There's no drawn signature: this is agreement to a division of work, not a contract.
- **A sign-off keeps the matrix as signed**, with the signer's contact, portal account, name, IP and time, and a SHA-256 digest of it.
- **The digest covers ref, name and responsibility (and the third party), not status.** Progress doesn't call for re-signing; moving a responsibility does. Staff see whether the latest sign-off still matches.
- **The client signs what they read.** The portal sends back the digest of the matrix it showed. If the matrix changed in between, signing is refused and they read it again.
- Sign-offs carry `org_id` under row-level security. Signing is audited and emits `grc.matrix_signed`.

## Consequences

- An MSP can prove what responsibilities a client accepted, and when.
- Changing a responsibility makes the old sign-off visibly stale, without deleting it.
- Risk acceptance (later slice) can use the same portal signing pattern.
