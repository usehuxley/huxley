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

## Amendment (2026-12-26): approvals on the approval step

- An approval a module asks for goes through the engine's `approval` step, in a required pack: purchase orders (Purchase approvals, `core.purchase_order.decide`), next to quotes, invoices and expenses. Code works out who may decide and puts it on the event (`approvers`, as approval targets); the workflow asks them and a module `decide` step applies the decision.
- A `decide` step takes the decision from an approval step of its run (`approval: <step id>`), so the approver it records is whoever really decided, and re-checks the module's own rule (a permission, no self-approval). A workflow may add approvals or decide automatically, but asking someone else doesn't let them decide: who may approve stays code's.
- In-app Approve and Reject buttons decide the open approval when a workflow asks for one, so the workflow's steps aren't bypassed; with no workflow waiting, they decide directly.
- Decisions people make in the app by design keep their buttons and gain `decide` steps for workflows that approve automatically or ask first: dashboards (`core.dashboard.decide`, with an optional approval workflow in Dashboard publishing), timesheets and time off (`core.timesheet.decide`, `core.time_off.decide`). Their notices move into packs (Workforce approvals).
- A client's approval of a storefront request (sc-350) is on the approval step too, in the Storefront pack (`approve-storefront-request`, `core.storefront.decide`). `approvers` are `contact:<id>` targets, the company's active client approvers and admins other than the requester; `core.storefront.decide` takes only a portal decider who is still one of them (staff can't approve for the client), and a workflow may approve by itself. The portal's **Approve** and **Reject** decide the open approval, and cancelling a request closes it.

## Amendment (2026-12-26): upgrades, input defaults (sc-333, sc-347)

- Required packs upgrade themselves when untouched (see **Upgrades** above). Edited ones are the org's to review: an automatic upgrade never replaces a change someone made.
- A scheduled run gets the workflow's input defaults for the inputs its schedule doesn't give, as a run started by hand does. So a lead time is the workflow's `days` input (Certification reminders, Warranty reminders), changed in the workflow's inputs rather than on a step.
- **Client health** is a required pack of Customer experience. **Compliance reminders** stays opt-in: opening a ticket on every failed control is too big a default.

## Amendment (2026-12-26): hidden automations (sc-333 slice 5)

Automations that were fixed rules in code are workflows in required packs:

- **Development Git** (`huxley/dev-git`, with Development): a merged pull request moving its story to done. The Git webhook raises `story.git_link_changed` (new links and pull request state changes) and the pack's workflow calls `core.story.move`. The Git source's `move_on_merge` setting is gone: the workflow's trigger is the switch. `core.story.update` changes a story's fields.
- **Agent inventory** (`huxley/agent-inventory`, with Assets and CMDB): a device's changed inventory merged into its asset, by `core.agent.sync_inventory` on `agent.inventory_changed`, instead of the agent upkeep loop.
- **Sales fulfilment** (`huxley/sales-fulfilment`, with Sales): an accepted quote's sales order, by `core.sales_order.from_quote` on `sales.quote.accepted`, so an MSP can wait for a deposit or hand off first. Winning the opportunity and "signing a quote accepts it" stay in code: the pipeline and the signature's meaning depend on them.
- **Marketing bounces** (`huxley/marketing-bounces`, with Marketing): bounce reports read by `core.marketing.process_bounce` on `email.received` from the bounce mailbox, instead of inline as mail arrives. The forgery guard (a report must name a send by its VERP token or Message-ID, ADR-157; for sends without a token, an address a campaign emailed in the last 30 days) is inside the action, and the action refuses mail from any other mailbox. Suppressions raise `marketing.email.bounced`.
