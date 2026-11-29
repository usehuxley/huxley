# ADR-109: Recommendations are decided one by one, by the client in the portal or recorded by staff, and link to the work made from them

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

A vCIO turns findings (misaligned standards, risks, ageing equipment) into recommendations. The client decides each one. Approved ones are grouped into initiatives on a multi-year roadmap and become sales, project or service work (design doc §8.17).

## Decision

- **Recommendations** (`adv_recommendations`) belong to a client. Each has:
  - a title and business-language description, and a category
  - a source (manual, standard, risk, asset, ticket trend) and the standard or risk it came from
  - a priority, one-time and monthly cost, currency, effort and target quarter (`YYYY-Qn`)
  - a status: draft, proposed, approved, deferred, declined, done
- **Suggesting** drafts one per misaligned standard (its remedy as the description) and per open risk being mitigated. Partial unique indexes on open recommendations per standard and per risk make suggesting idempotent.
- **Decisions** apply to proposed or deferred recommendations, and to approved ones until work is linked. They record who decided: a portal contact (`decided_by_contact_id`), or staff recording a meeting decision on someone's behalf. They raise `recommendation.approved`, `.deferred` or `.declined`. Decided recommendations can't be deleted, so the record of what the client declined stays.
- A declined recommendation can be **recorded as a risk** (grc), treated as accepted, with the decline quoted. Formal acceptance with an expiry then uses the existing risk acceptance flow (ADR-101), rather than a second acceptance mechanism.
- **Initiatives** (`adv_initiatives`) group recommendations. Each has start and end quarters, dependencies on other initiatives of the client, and a status. Costs are the sum of their non-declined recommendations. The **roadmap** is computed: for each quarter, the initiatives running then and the recommendations targeted at it outside an initiative. One-time costs fall in an initiative's first quarter.
- **Conversion:** an approved recommendation becomes an opportunity (with its costs), a project or a ticket. An initiative with approved recommendations becomes an opportunity or a project, its approved recommendations are linked too, and it moves to in progress (`initiative.status_changed`). Each target needs its module and permission at the client. The plan reads the linked work's status live instead of copying it.
- **Portal:** a new portal permission, `portal.plan:read`, for approvers and admins, shows the roadmap without drafts and takes decisions. The advisory module is added to the portal's module list.

## Consequences

- "What did the client decline, and when" has a durable answer, and it can become an accepted risk.
- Budgets (A3) build on recommendation costs and target quarters.
