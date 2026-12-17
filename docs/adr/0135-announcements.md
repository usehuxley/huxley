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
- Portal contacts can't turn announcement emails off themselves; a per-contact preference can come with portal notification settings (since added: see the addendum).

## Addendum: portal email preferences (sc-166)

Client contacts can now turn announcement emails off.

- **Preferences.** `portal_email_preferences` holds a contact's choice per kind of portal email; kinds are registered in `huxley_notify::portal_email::KINDS` (only `announcement` so far, on by default), so more can be added without a schema change. The portal's **Profile → Notification Settings** page (`GET`/`PUT /api/portal/v1/me/email-preferences`) lists every kind with a checkbox. Turning email off never hides anything in the portal: the banner and the bell stay.
- **Critical overrides it**, as for staff: a critical announcement is emailed to every active contact when the sender asks for email. Otherwise opted-out contacts' copies are recorded with email `skipped`, and the dispatcher checks again before sending, so opting out after an announcement was queued still stops its email.
- **Manage link.** Every announcement email ends with an unsubscribe link to `/email-preferences/{token}` in the portal (the company's portal domain, else `portal_public_url`). The token is 256 random bits; only its SHA-256 is kept (`portal_email_links`), with the one portal account and the one kind it's for. A new one is issued per email; it lapses after 180 days (the retention sweep removes lapsed ones) and goes with the account, and links of disabled accounts don't work. The page needs no sign-in and shows only that kind, the company and a masked address (`a•••@example.com`); opening it changes nothing (mail scanners follow links), a button turns the email off or back on (`GET`/`PUT /api/portal/v1/email-preferences/{token}`). Unknown, tampered, expired and retired-kind tokens all answer 404, and the routes share the sign-in rate limit, so links can't be used to discover accounts.
- **List-Unsubscribe.** Each email carries `List-Unsubscribe` and, when the API's public address (`auth.public_url`) is known, `List-Unsubscribe-Post: List-Unsubscribe=One-Click` (RFC 8058) pointing at `POST /hooks/email/unsubscribe/{token}`. That route sits with the webhooks, outside the portal API, because mail providers send no anti-forgery header and the portal's own server refuses cross-site form posts; it can only turn email off. A `GET` there redirects to the manage page. Without a public address, the header is the manage page (no one-click).
- **Audit.** Changes are audited as `portal.email_preferences_changed`, with the kinds changed and how (`portal`, `email_link` or `one_click`).
