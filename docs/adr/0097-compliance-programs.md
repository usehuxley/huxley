# ADR-097: A compliance program's requirement status is derived from its controls' implementation

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

A compliance program (design doc §8.18) is one organization's compliance against chosen framework versions. It needs applicability (the Statement of Applicability), control status, owners and the shared responsibility matrix. Controls are shared across frameworks (ADR-096), so status could be kept on requirements, on controls, or on both.

## Decision

- **A program belongs to an organization** (a client, or the MSP itself), with frameworks in scope as specific versions, each optionally narrowed by a profile.
- **Applicability is a default plus exceptions.** A requirement applies if there's no profile, or if it's in the profile. Only decisions that differ are stored, and "doesn't apply" needs a justification. Removing a framework from a program removes its decisions.
- **Status lives on the control, per program.** Each control in scope (active, and mapped to an applicable requirement) has an implementation: status, responsibility (MSP, client, shared or a named third party), owner, target date and notes. A control with no row is "not started". Edits use optimistic concurrency (version 0 for a first save).
- **Requirement status is derived**, never stored, from the mapped controls, ignoring those not applicable in the program: all implemented is *met*; some implemented or partial is *partial*; otherwise *not met*; no mapped control is a *gap*.
- **The score** is met plus half of partial, over applicable, as a whole percentage.
- **Framework versions and controls a program uses can't be deleted** (`ON DELETE RESTRICT`): retire a control by making it inactive.
- Programs and their child rows carry `org_id` under row-level security, like other org-owned data. `grc:read` at the organization sees a program; `grc:assess` changes it. Callers without `grc:read` get 404.

## Consequences

- One status change on a control updates every requirement and framework it maps to, in every view, with nothing to keep in sync.
- Evidence and automated control tests (next slice) attach to the same per-program control implementation.
- Client sign-off of the responsibility matrix comes with the portal slice.
