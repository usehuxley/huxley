# ADR-101: Risks are scored on configurable matrices; only the client accepts a risk, and acceptance lapses

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

The `grc` module needs a risk register per organization (design doc §8.18). MSPs score risks differently (3 × 3, 5 × 5, their own labels and appetite). The most valuable record for an MSP is that a client chose not to fix something, with when and who. That choice shouldn't stand forever without being reviewed.

## Decision

- **Matrices are instance-wide data**: levels numbered from 1, bands (score ranges with a label and tone), and an appetite. A 5 × 5 (the default) and a 3 × 3 ship. A matrix can't be changed so that risks on it fall outside its levels.
- **A risk** belongs to an organization, and optionally to a compliance program there. It has inherent and residual scores (likelihood × impact; residual both or neither), a treatment (mitigate, transfer with who to, avoid, accept), a plan, linked controls and assets (of the same organization), an optional yearly loss range, an owner, and a review interval. Its current score is the residual if set, and it's *above appetite* when that score exceeds the matrix's appetite. Bands and appetite are worked out when read, so changing a matrix rescores every risk on it.
- **Only the client accepts a risk.** Staff can't set the status to accepted. They ask a named contact of the organization, with a business-terms statement and a lapse date (one open request per risk). The contact accepts in the portal with their typed name (stored with their account, IP and time) or declines. Accepting sets the status to accepted and the treatment to accept. Staff can withdraw an acceptance.
- **Acceptances lapse.** `core.grc.risk_reviews` announces reviews due and acceptances expiring (once each), and expires lapsed acceptances, putting their risks back to identified with the review due. The **Compliance reminders** pack runs it daily and notifies risk owners.
- Events: `risk.created`, `risk.score_changed`, `risk.review_due`, `risk.accepted`, `risk_acceptance.requested`, `.declined`, `.expiring`, `.expired`. New permission `risk:manage` (organization); matrices need `grc:manage`.

## Consequences

- Risk acceptance is evidence of the client's decision, and can't be made on their behalf.
- Raising risks automatically from failed control tests, findings and declined recommendations comes with those features: `source` and `source_ref` are ready for it.
