# ADR-011: System automations ship as packs of workflows

- **Status:** Accepted
- **Date:** 2026-11-21

## Context

Modules need automation (mailbox polling, SLA escalation, AI triage). Hidden background code would make the platform hard to customize.

## Decision

Module automations are system workflows shipped in built-in packs. They can be viewed, copied, and overridden per org. Upgrades ship new versions.

## Consequences

MSPs change platform behavior without forking. The engine must be capable enough for every module's needs.

## Amendment: required packs (2026-12-26, sc-333)

Built-in packs are opt-in: the setup wizard offers them. A module whose automation is a pack would quietly stop doing it on an instance that didn't install it, which pushed newer modules towards hard-coding their notices instead (a review's outcome, a task's owner, a storefront request).

- **Required packs.** Each module lists the built-in packs it relies on (`crates/huxley-api/src/required_packs.rs`, `PACKS`). Huxley installs each one at the top organization with its triggers on, the first time its module is on: when it's turned on (including in the setup wizard), and at startup for modules already on. It's recorded once in `builtin_pack_auto_installs` and audited as `pack.auto_installed`.
- **Removed stays removed.** A required pack is installed this way once. If someone archives its workflows or switches a trigger off, it isn't put back; the module's page says it isn't set up, with an **Install** button for people who may install packs (`GET /api/v1/packs/module-packs/{module}`).
- **No hidden notices.** A module's code raises domain events with the fields a notice needs (who to tell, a reference, a link) and doesn't notify people about outcomes itself; the required pack's workflow does, with `core.notify`. Security and access notices (a password changed, a role granted, being impersonated), @mentions and the signing protocol's own messages stay in code: they aren't business automations.
- **Upgrades** of a required pack are installed automatically (at startup, and when its module is turned on) when nothing the pack installed was changed here: no item edited since, no unpublished draft, no workflow archived, no changed settings or overlay (`packs::untouched`, `required_packs::upgrade_in`), audited as `pack.auto_upgraded`. Otherwise the newer version waits as **Update available**, to review with its diff like any pack's (sc-333, amended below). A removed one stays removed.
- **Moved so far (sc-333):** invoice, expense and quote review outcomes; sales tasks and a client's answer to a quote (Sales notifications); storefront notices and approval emails (Storefront); escalation requests and decisions (Service desk escalations); a secret request's answer (Secret links, from an event that never carries the secret); and how a signing envelope ended (Signing).
- **Exceptions** stay in code where the module's own state depends on them, for example a storefront request opening its opportunity, or a quote's acceptance winning its opportunity.

## Amendment (2026-12-26): default reactions and lead times

- An event a module's docs promise a default reaction to ships a built-in pack that reacts to it, and that pack is one of the module's required packs: certification reminders, agreement renewals, warranty reminders, project budget alerts, credit hold notices, low stock alerts and knowledge reviews (sc-333). Code raises the event; the pack tells people.
- How far ahead to warn is the workflow's, not code's: a scheduled workflow calls a finder step with `days` (`core.workforce.expiring_certifications`, `core.asset.expiring_warranties`, like `core.grc.expiring_evidence`), which announces each item once. Sweepers keep only facts that don't depend on a lead time, such as "it has expired".
- `core.notify` accepts `permission:<key>`, the active people holding a permission at the run's organization, so a pack can reach "whoever can act on this" without naming a role.

## Amendment (2026-12-26): upgrades, input defaults (sc-333, sc-347)

- Required packs upgrade themselves when untouched (see **Upgrades** above). Edited ones are the org's to review: an automatic upgrade never replaces a change someone made.
- A scheduled run gets the workflow's input defaults for the inputs its schedule doesn't give, as a run started by hand does. So a lead time is the workflow's `days` input (Certification reminders, Warranty reminders), changed in the workflow's inputs rather than on a step.
- **Client health** is a required pack of Customer experience. **Compliance reminders** stays opt-in: opening a ticket on every failed control is too big a default.
