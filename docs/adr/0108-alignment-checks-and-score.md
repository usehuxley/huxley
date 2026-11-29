# ADR-108: Alignment is current state per client and standard, set by reviews and checks, and scored by priority

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

Alignment reviews check a client against the standards, automatic checks keep that current between reviews, and the result is a score that feeds client health (design doc §8.17, §8.9).

## Decision

- **Current alignment** (`adv_alignments`, one row per client and standard): status (aligned, misaligned, not applicable, not reviewed), notes, who reviewed it and when, the next review (now plus the standard's interval), and the last automatic check.
- **Checks are workflows**, like control tests (ADR-099). A workflow records a result with `core.advisory.record_check` (standard key or id, aligned, summary, data, optionally the client). The result sets the status unless the standard is not applicable there, but doesn't set a review date, so the standard still comes up in the next review, prefilled. The recording workflow is remembered, and **Run checks** starts its published version again. That needs `advisory:advise` at the client, not `workflow:run`. Dataset-query checks are left to the workflow: a workflow can query a dataset and record the result.
- **Reviews** (`adv_alignment_reviews` with `adv_alignment_review_items`) snapshot the standards due (or all) with answers prefilled from current alignment. Answers can change while the review is open. Completing it writes the answered items into current alignment, records the score on the review, and raises `alignment_review.completed`. Cancelling leaves alignment untouched.
- **`standard.misaligned`** is raised when a check or a completed review changes a standard to misaligned from anything else, so a client that stays misaligned doesn't raise it again each night.
- **Score:** weighted by priority (critical 4, high 3, medium 2, low 1), over standards answered aligned or misaligned. It's computed when shown and kept per day in `adv_alignment_scores` whenever alignment changes, for the trend. Client health reads the latest score in 180 days as its **alignment** factor (default weight 2).

## Consequences

- The score reflects drift as soon as a check records it, while a person still confirms each standard at review time.
- Health models saved before this keep their weights. The new factor gets its default weight until it's changed.
