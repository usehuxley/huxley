# ADR-111: Business reviews are assembled into a snapshot from live data and frozen at delivery; cadence creates them ahead of time

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

QBRs, EBRs and security reviews present a client's service, health, alignment, security and plans for a period, decide what's proposed, and agree next steps. A review delivered last quarter must read the same next year, even though the data behind it keeps changing (design doc §8.17).

## Decision

- **Templates** (`adv_review_templates`) are instance-wide, with an audience (QBR, EBR, security) and an ordered list of sections, each of a known kind (summary, service, health, alignment, security, roadmap, recommendations, actions, text). Three ship. A section kind is a fixed query, not a free-form report. Report-builder widgets and dataset queries as sections are left for later.
- **Cadence** (`adv_tier_cadences`): per tier and template, every N months, with a lead time. `core.advisory.reviews_due` creates the next review for each client due within the lead time that has none being prepared. The period runs from the end of the last review's period, or N months back. The review is assigned to the vCIO, and `review.due` is raised. A built-in pack runs the step on weekday mornings.
- **Snapshot:** assembling a review writes `{ sections: [{ kind, title, data }] }` into `adv_business_reviews.snapshot` from live data for its period, reading the service desk, CX, advisory, GRC, plan and budget tables. It's rebuilt on demand while preparing or ready, and once more on delivery, after which it can't change (409). The PDF, presentation and portal all render the snapshot. Templates changing later doesn't alter delivered reviews.
- **Around the snapshot:** summary and talking points (frozen at delivery), notes (editable after, staff only), meeting time and place (`review.scheduled`), attendees (users or the client's contacts, with attendance), and whether it's shown to the client.
- **Decisions** in a review use the normal recommendation decision, recording `decided_in_review_id`.
- **Action items** (`adv_action_items`) belong to the client, optionally to the review they were agreed in, with a side (MSP or client), an owner and a due date. Open items appear in every later review until done. Overdue ones raise `action_item.overdue` once.
- **Delivery** raises `review.delivered` with attendees, summary and action items, so a workflow (email, a ticket) can send the follow-up. Huxley doesn't send it itself.
- **Portal:** approvers and admins (`portal.plan:read`) see delivered, shared reviews without talking points or notes, and can download the PDF.
- AI-drafted summaries with citations, and proposing meeting times from calendars, come in the next slice.

## Consequences

- A delivered review is a record of what was shown and decided, independent of later data.
- Section kinds are code. A new kind of section is a code change, not configuration.
