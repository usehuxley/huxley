# ADR-112: Advisor and compliance dashboards are live queries; AI drafts cite numbered facts from the snapshot; meeting times come from staff calendars only

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

Advisors need one place for what's due across their clients. Compliance leads need posture and exceptions across programs. Preparing a review should be quicker with an AI-drafted summary, which must not invent numbers, and with meeting times that suit everyone (design doc §8.17, §8.18).

## Decision

- **Advisor workload** (`GET /advisory/workload`) is six live queries under the caller's `advisory:read` scope, optionally limited to clients where they're vCIO, vCISO or account manager:
  - reviews upcoming
  - preparation overdue
  - clients past their cadence
  - stale alignment
  - recommendations proposed 14+ days ago
  - overdue action items
- **Compliance overview** (`GET /grc/overview`): each program's lowest framework posture, plus evidence expiring within 30 days, overdue findings, risks above appetite, open evidence requests, policies due or unread, and vendors due or with expired documents. These are live queries under `grc:read`.
- **Report builder:** five catalog sources (recommendations, alignment scores, risks, compliance control implementations, evidence), each governed by its module and read permission like the existing sources.
- **AI summary:** the review's snapshot is turned into numbered facts (`reviews::facts`), deterministically and only from the snapshot. The prompt asks for a summary and talking points for the template's audience, citing facts as [n], using only those facts. The facts are fenced as outside data (they include client-entered text such as ticket titles), using the same fence as workflow AI steps. The answer is a structured draft returned with its facts, not saved, so the advisor edits and saves it. Without a provider, the endpoint answers 409.
- **Proposed times:** `free_slots` checks the review's staff attendees (or its owner). A slot must be inside everyone's working schedule (weekdays 09:00–17:00 UTC without one), outside approved time off, and clear of busy or out-of-office blocks synced from their calendars. Slots start on the half hour, at least an hour ahead, one per day, up to five. Client contacts' availability isn't known and isn't guessed.
- AI suggestions for GRC (evidence for controls, questionnaire answers, policy drafts, risks from findings) stay deterministic and cited, from slices G2 to G6. Model-written versions can follow on the same fact-and-fence pattern.

## Consequences

- Every number in an AI draft traces to a fact the advisor can see, and the facts trace to the frozen snapshot.
- Proposed times only cover the MSP's side. The client confirms through the invite.
