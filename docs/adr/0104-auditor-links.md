# ADR-104: Auditors read a program through a short-lived, hashed, audited link, not an account

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

External auditors need to read one client's compliance program (its Statement of Applicability, controls and evidence) for the length of an audit (design doc §8.18). They aren't staff or client contacts. Giving them accounts would mean user management, MFA and roles for a few weeks' access.

## Decision

- **A link, not an account.** Staff with `grc:assess` make a link for a program with a label (the auditor or firm) and a lifetime of 1 to 90 days. The token (`hxau_` and 256 random bits) is shown once and stored as its SHA-256.
- **Read only, one program.** `/public/audit/{token}` (outside `/api/v1`: no session or CSRF, rate limited per address like public form links) shows the frameworks with their posture and Statement of Applicability rows, the controls matrix with notes, and current evidence. `/public/audit/{token}/evidence/{id}` downloads a current file of that program, always as an attachment.
- **Audited.** Each view and download is an audit event on the program, and the link counts views. Unknown, revoked and expired links all answer 404. Staff can turn a link off at any time.
- The staff app serves the auditor's page at `/audit/{token}`, outside the signed-in area, with `noindex`.

## Consequences

- No accounts to clean up after an audit, and nothing an auditor can change.
- A forwarded link works for whoever has it until it ends. That's stated in the UI and the threat model, and the short lifetime and audit trail limit it.
