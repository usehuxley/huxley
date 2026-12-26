# ADR-146: Marketing: campaigns, audiences, consent and campaign email

- **Status:** Accepted
- **Date:** 2026-12-24

## Context

MSPs market to their clients and prospects: newsletters, webinars, events, security-awareness pushes, and paid ads that bring in leads. PSAs such as ConnectWise PSA have marketing groups and campaigns with member responses, and CRMs such as HubSpot add email with consent, lists and campaign attribution of deals. The product owner asked for a module to create and manage marketing campaigns, referring to those tools for the common features (sc-314). Huxley already has companies and contacts (`crm`), a sales pipeline (`sales`, ADR-063), system email (ADR-121), tags, and an unsubscribe pattern for portal email (ADR-135 addendum).

## Decision

**A module, `marketing`** ("Marketing"), requiring `crm`. Its pages are a **Marketing** group in the Sales space: **Campaigns** and **Lists**; its settings are **Settings → Marketing**. Permissions: **`marketing:read`** (see campaigns, lists, members and results), **`marketing:manage`** (create and change campaigns and lists, add members, record responses, write and send campaign email) and **`marketing:configure`** (instance-wide: the consent mode and sending settings). A new built-in **Marketing** role holds read, manage, `crm:read` and `org:read`; Sales and Read-only get `marketing:read`.

**Campaigns** (`marketing_campaigns`) belong to a provider organization: the one running it. A campaign has a number (`CMP-<n>`), a name, a type (**email**, **event**, **webinar**, **advertising**, **content**, **other**), a status (**planned**, **active**, **completed**, **cancelled**), start and end dates, an owner, a description, a budget, an actual cost, the expected revenue and a currency. Its reach is the contacts of organizations at and below its own, within the caller's scope.

**Members** (`marketing_campaign_members`) are contacts, each with a status: **targeted**, **sent**, **responded**, **registered**, **attended**, **no show**, **converted**, **unsubscribed** or **bounced**, when they first responded, and a note. Staff add contacts one at a time, by search, or from a list (a snapshot of who's on it then); they set statuses by hand (one or many at once), and campaign email sets **sent**, **unsubscribed** and **bounced** itself. Adding members and changing a member's status raise `marketing.member.added` and `marketing.member.status_changed`; campaigns raise `marketing.campaign.created`, `.updated` and `.status_changed`. Workflows react with an `event` trigger, as they do for tickets and opportunities.

**Lists** (`marketing_lists`) belong to a provider organization too, and are **static** (contacts added and removed by hand, `marketing_list_members`) or **dynamic** (a saved filter, resolved each time it's used): companies (with the organizations below them), company relationship (client, prospect, partner, vendor), company status, company tags, contact tags, job title, and whether the contact has opted in. Both only reach contacts of the list's organization and below, and only those the caller can see.

**Consent.** A contact's marketing consent (`marketing_consents`) is **opted in**, **opted out**, or not recorded, with its source (`manual`, `import`, `form`, `api`, `workflow`, `email_link`, `one_click`), when, and who; every change is kept in `marketing_consent_history` and audited (`marketing.consent_changed`). Settings → Marketing chooses the **consent mode**: **opt-out** (the default; email every contact who hasn't opted out, the usual basis for B2B email to existing clients) or **opt-in** (email only contacts who opted in).

**Suppressions are by address and global.** When someone unsubscribes from a campaign email, or an address hard-bounces, the address goes on the suppression list (`marketing_suppressions`, lower-cased), and every contact with that address is opted out. Campaign email is never sent to a suppressed address, whichever contact, campaign or organization it's for. The list is instance-wide and only readable in system scope; staff see a contact's suppression on the contact, not the whole list. **Staff can't opt a contact back in after they unsubscribed themselves**: only the person can, from the unsubscribe page of any campaign email they got. That keeps an unsubscribe from being undone by someone else.

**Attribution and ROI.** Opportunities and leads get a **source campaign** (`campaign_id`); converting a lead carries it to the opportunity. A campaign shows its leads, its opportunities (open, won, lost), the won value (one-time plus a year of recurring, as the pipeline's first-year value), the pipeline still open, the cost per lead and the ROI ((won − actual cost) ÷ actual cost). Those figures need `sales:read`; without the sales module they aren't shown.

**Contacts.** The contact page shows a **Marketing** card when the module is on: consent (with its source and date), whether the address is suppressed, and the campaigns the contact is in with their status.

**Campaign email** (second slice). A campaign can have emails (`marketing_emails`): subject, a Markdown body rendered on the server like knowledge articles (raw HTML is shown as text), merge fields (`{{contact.firstName}}`, `{{contact.lastName}}`, `{{contact.email}}`, `{{company.name}}`), and which members it goes to (all, or members with chosen statuses). An email is a **draft** until it's sent now or **scheduled**; staff can send a **test** to themselves first. When it goes out, recipients are resolved once (a snapshot), skipping contacts without an address, suppressed addresses, opted-out contacts and, in opt-in mode, contacts who haven't opted in, each recorded with why. The worker sends them **through the system mailer** at the rate set in Settings → Marketing (default 60 a minute), with retries like notification email; a permanent SMTP rejection marks the address bounced and suppressed. Each email ends with an unsubscribe link and carries `List-Unsubscribe` / `List-Unsubscribe-Post` (RFC 8058). The link is a random 256-bit token per recipient, of which only the SHA-256 is kept, served by the API at `/hooks/marketing/unsubscribe/<token>`: opening it changes nothing (mail scanners follow links), a button unsubscribes (and can subscribe again). Campaign email needs the API's public address (`auth.public_url`), so the link always works; without it sending is refused.

**Tracking is optional and off by default.** Settings → Marketing can turn on open tracking (a 1×1 image) and click tracking (links go through `/hooks/marketing/c/<token>/<n>`, which redirects to the email's _n_-th link as sent, so it can't be used to redirect anywhere else). Only the first open and first click per recipient are kept. Off, emails carry no tracking at all.

## Options considered

- **Sync to an external email platform (Mailchimp, HubSpot, Constant Contact) instead of sending.** Better deliverability tooling and templates, but another subscription, and contacts' consent would live elsewhere. Sending ourselves through the configured mailer covers newsletters and invitations for an MSP's own clients; syncing lists out can come later as integration steps.
- **Consent as columns on `crm_contacts`.** Simpler reads, but the contact record belongs to `crm` and would carry marketing state when the module is off, and there'd be no history. A separate table with history keeps it in the module.
- **Suppression per contact only.** The same person is often a contact at two companies; an unsubscribe must hold for the address.

## Consequences

- Campaigns, members, lists, consent, attribution and two analytics sources (**Campaigns**, **Campaign members**, and a **Campaign** field on Opportunities) come first; campaign email, the unsubscribe page and tracking follow; workflow steps (add a contact to a campaign, set a member's status) after.
- Email goes out with the system mailer's From address; a separate marketing sender (its own From and SMTP or Graph account) is a follow-up, as is reading bounce reports (DSNs) from a mailbox: only bounces the mail server reports while sending are caught.
- There's no drag-and-drop email designer or A/B testing; Markdown with merge fields is the first version.
- Public sign-up forms that opt contacts in, and campaign landing pages, can come later on the forms engine (public form links), setting consent with source `form`.
