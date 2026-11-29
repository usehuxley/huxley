# ADR-105: Policies are versioned with approval; people attest the published version, and a new version asks again

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-29

## Context

Frameworks expect written policies that are approved, reviewed yearly, and read by the people they apply to, with a record of who has read which version (design doc §8.18). MSPs write them for clients, and for themselves, usually from a standard set.

## Decision

- **A policy** belongs to an organization (optionally a program), with linked controls, an owner, a review interval and a status (draft, published, retired). Five Markdown templates ship (acceptable use, access control, incident response, backup, business continuity), with `{organization}` filled in when one is started.
- **Versions:** the latest is a draft until approved (`grc:manage`), and approved until published (`grc:manage`). Editing an approved version sends it back to draft. Editing once one is published starts a new version, and the published one stays in force until the new one is published, which supersedes it. Publishing sets the next review a review interval from then.
- **Attestations belong to a version.** Staff with `grc:assess` ask contacts (named, or everyone with portal access) and staff users to read the published version. Each records it once, with their typed name (and portal account and IP). A newly published version has no attestations until people are asked again, and only the current version shows to readers.
- **Every portal user** can read the policies they're asked to, not only approvers and admins: policies apply to everyone.
- Policy text is rendered with the knowledge base's Markdown renderer, which escapes raw HTML.
- `core.grc.policy_reviews` announces reviews due once each (`policy.review_due`), and the **Compliance reminders** pack runs it weekly.

## Consequences

- "Who has read the current acceptable use policy" has an exact answer, per version.
- Asking people again after a new version is an explicit step, which a workflow on `policy.published` can automate.
