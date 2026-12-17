# ADR-135: Announcements: notifications staff send to staff and to clients

- **Status:** Accepted
- **Date:** 2026-12-16

## Context

Notifications (design doc §8.3) were only ever sent by Huxley itself or by workflows (`core.notify`): ticket assignments, security notices, mentions. The product owner asked for a way to send notifications by hand (sc-161): to internal teams of people, and to clients (all of them, or specific ones) in the client portal. Typical uses are maintenance windows, outages, phishing warnings, office moves and policy changes.

## Decision

**An announcement** (`announcements`) has a title, a markdown body, an optional link (a path in the app the recipient uses, or an `https://` address), a severity (**info**, **warning** or **critical**), whether to also email it, an optional expiry, and its audience. Recipients are resolved when it's sent, in the sender's transaction, and each gets a copy; it isn't edited afterwards.

**Audiences.** Staff: everyone, members of chosen teams, holders of chosen roles (directly or through a team, at any organization), and chosen people; only active people, not service accounts. Clients: every client the sender may reach, or chosen client organizations (with their sub-organizations), optionally only their client admins. Portal accounts that are invited or active are included (an invited contact sees it when they first sign in); disabled ones aren't. One announcement may go to both.

**Who may send.** A new permission, **`notification:send`** (organization-scoped). Held at the top, it sends to staff (staff belong to the instance, not an organization, so a sub-provider's administrator can't message every staff member). Held at an organization, it sends to the contacts of the client organizations at and below it where the portal module is on. Built-in Owner and Administrator roles hold it (`*`); custom roles can be given it. The API resolves client recipients only from the organizations where the sender holds the permission: a chosen organization outside them is refused (403), and "all clients" means all clients in the sender's reach, so a provider's administrator never reaches another provider's clients. Row-level security checks it again: portal copies carry the recipient's organization, and an announcement carries the client organizations it reached and is visible only to a scope that covers all of them.

**Delivery to staff** is an ordinary notification of a new kind, `announcement.message` ("Announcements"), linking to `/notifications/announcements/{id}`, where the full text is shown (reading it there marks the notification read). The in-app copy follows the person's preference for announcements; email goes out only when the sender ticks *Also email*, and then only if the person hasn't turned announcement emails off. **Critical announcements ignore both preferences**: they always arrive in the app, and are always emailed when the sender asks for email. The kind isn't mandatory, so people can quiet routine announcements, and it can't be sent by workflows' `core.notify`.

**Delivery to clients** is a portal notification (`portal_announcements`): the portal shows unread ones as a banner at the top of every page (coloured by severity) until the contact dismisses it (which marks it read) or it expires, and lists them all on a new **Notifications** page with an unread count in the top bar. When the sender asks for email, active accounts are emailed with a link to it in the portal (the company's portal domain, else `portal_public_url`), queued and retried by the worker's notification email dispatcher like staff emails. Portal accounts have no notification preferences yet, so a client contact can't opt out of announcement emails other than by asking.

**Sent history** (Notifications → Sent, `GET /api/v1/announcements`) lists announcements the sender's scope covers, newest first, with how many staff and client contacts each reached and how many have read it. Reads are counted when they happen (a trigger), so the retention sweep removing old read notifications doesn't change them. A sender can **end** an announcement early, which takes its banner down. Sending and ending are audited (`announcement.sent`, `announcement.expired`).

**API.** `POST /api/v1/announcements` sends; `POST /api/v1/announcements/audience` counts who an audience reaches without sending; `GET /api/v1/announcements/options` lists the teams, roles, people and client organizations the caller may choose; `GET /api/v1/announcements/{id}` and `POST …/{id}/expire`. The portal reads its own under `/api/portal/v1/notifications`.

## Consequences

- One place to tell staff and clients about an outage or change, with a record of who was told and who has read it.
- Recipients are a snapshot: someone who joins a team, or a contact given portal access, after it was sent doesn't get it.
- There's no scheduling yet (send later), no editing after sending, and no workflow step for client announcements; workflows keep `core.notify` for staff. A `core.announce` step can come later on the same module, if it's wanted, with the run's organization bounding which clients it reaches.
- Portal contacts can't turn announcement emails off themselves; a per-contact preference can come with portal notification settings.

## Addendum: the `core.announce` step (sc-167)

Workflows can send announcements with a `core.announce` step (title, markdown body, severity, link, expiry, also email; clients `all` or chosen organizations, optionally only client admins; staff `everyone`, users, teams or roles). It calls the same `announcements::send_from_run` as the API, so recipients, delivery, read counts and row-level security are the same; it runs in the transaction that records the step's result, so it's sent exactly once.

**Reach.** The client organizations it may reach are the run's organization and those below it where the portal is on, the same bound every other step has; `all` means those, and a chosen organization outside them fails the step (`kind: scope`). So a run at a client reaches that client and its sites, a run at a provider reaches its clients, and no run reaches another provider's. Staff belong to the instance, so only a workflow at the top organization may announce to staff, matching `notification:send` being needed at the top to send to staff by hand.

**No `notification:send` check on the run.** Steps act for the workflow's organization, not for a person: a run's identity (the starter, or the run-as service account, or no one) only fills `actor.id`, and no other step that reaches clients (`core.email`, public ticket notes and replies, portal-visible project reports) checks its permissions. What authorises the step is putting it in a workflow at that organization: `workflow:publish` there (or `workflow:write` for a test run). Checking the run-as account would make scheduled and event runs (which mostly act as no one) unable to announce, without stopping anyone who can publish workflows there. An announcement sent by a workflow has no sending person; it records the workflow and run (`workflow_id`, `run_id`, migration 269), and the sent history shows the workflow's name.
