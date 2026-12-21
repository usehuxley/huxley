# Satisfaction and NPS

Find out how your clients feel about your service. **Satisfaction surveys** (CSAT) ask a requester how it went each time their ticket is resolved. **Net promoter surveys** (NPS) ask your clients' people, every so often, how likely they are to recommend you. The answers show on tickets and contacts, in dashboards, and feed each client's [health score](health.md).

**Who this is for:** service managers and account managers who follow client satisfaction, and administrators who set the surveys up. Technicians see the ratings on their tickets.

**Before you start:**

- The **Customer experience** module must be on (**Settings → Modules**). It needs the **Service desk**.
- Huxley must be able to send email (**Settings → Email**), and the [client portal](portal.md) needs an address, because the survey links open there.
- To install the survey packs you need permission to install packs (`pack:install`). To change survey settings for an organization you need permission to manage organization settings (`org:settings:manage`).

## Turn on satisfaction surveys

1. Go to **Settings → Packs** and install the built-in **Satisfaction surveys** pack.
2. Switch on the triggers of its two workflows:
   - **Ask how it went** emails the requester when a ticket is resolved.
   - **Tell the technician about a poor rating** tells the ticket's assignee when someone answers 1 or 2, or thumbs down.
3. Optionally, adjust the settings below.

### Choose who's asked

Go to **Settings → Organizations**, open an organization, and find the **Customer experience** settings under **Organization settings**:

- **Satisfaction surveys:** on or off for this organization.
- **Survey this share of tickets:** the percentage of resolved tickets to ask about, picked at random. 100 by default.
- **Thumbs up or down:** ask for a thumbs up or down instead of a rating from 1 to 5.

Like other organization settings, they apply to the organization and everything below it, unless set again lower down, and you can lock them. So set them once at your MSP, and change them for a client that wants something different.

A requester isn't asked when:

- their company has satisfaction surveys turned off;
- sampling leaves the ticket out;
- they were asked about it in the last week (for example, when a ticket is reopened and resolved again);
- the ticket has no requester.

To ask only about some tickets (one queue, one type, or after a delay), edit the **Ask how it went** workflow, for example with a filter on its trigger.

## How requesters answer

- **From the email:** there's one link per rating. The link opens a page with that rating chosen, where they can add a comment and press **Send**. Just opening a link doesn't answer, because email security scanners open links too.
- **In the portal:** on the resolved ticket, under **Your rating**.

Each survey takes one answer, within 30 days.

## See the ratings

- **On a ticket:** the **Satisfaction** card shows the rating, the comment and how it was answered, or that the survey is still waiting.
- **In dashboards:** the prebuilt **Customer satisfaction** dashboard shows the satisfaction score and its trend, by technician and by client. See [Reports](reports.md).

<Screenshot alt="The prebuilt Customer satisfaction dashboard: the satisfaction score with its trend line, and the score split by technician and by client" />

The **satisfaction score** is the share of answers that are a 4 or 5, or a thumbs up.

## Net promoter surveys

A net promoter survey asks: how likely are you to recommend us, from 0 to 10?

- **Promoters** answer 9 or 10, **passives** 7 or 8, and **detractors** 0 to 6.
- The **NPS** is the promoters' share minus the detractors' share, from −100 to 100.

### Turn on net promoter surveys

1. Go to **Settings → Packs** and install the built-in **Net promoter surveys** pack.
2. Switch on the triggers of its two workflows:
   - **Ask the net promoter question** runs on the first day of each quarter. You can also run it by hand.
   - **Tell account managers about a detractor** notifies the client's account managers when someone answers 0 to 6: the people in the **Account Manager** role on its [account team](crm.md#account-teams). If the client has none, it notifies your administrators instead.

### Choose who's asked

These are also **Customer experience** settings on an organization:

- **Net promoter surveys:** on or off for the organization.
- **Ask people who raised a ticket within:** only contacts who raised a ticket recently are asked. 180 days by default.
- **Ask the same person at most every:** 90 days by default.

Only contacts with an email address are asked.

### How people answer

By the links in the email (the page records the score when they press **Send**), or on the portal's home page, under **A quick question**. One answer, within 30 days.

### See the results

- **On a contact:** the **Net promoter** card.
- **In dashboards:** the prebuilt **Net promoter score** dashboard shows the score, the mix of promoters, passives and detractors, and the score by client.

<Video title="Setting up satisfaction surveys" summary="30–45s: install the Satisfaction surveys pack, switch on its two workflows, set Survey this share of tickets on a client, resolve a ticket, open the survey email and answer it, then see the rating on the ticket's Satisfaction card" />

## Technical details

### Reporting sources

- `csat`: one row per survey. Its `satisfaction` field is 100 for a 4 or 5 (or a thumbs up), 0 otherwise, and empty when unanswered, so its average is the CSAT score.
- `nps`: one row per answer. Its `nps` field is 100, 0 or −100, so its average is the NPS.

See [Reporting data](analytics.md).

### Events

- `csat.responded` carries `rating`, `scale`, `positive`, `comment`, `channel` (`email` or `portal`), `contactId` and `assigneeUserId`.
- `nps.responded` carries `score`, `category`, `comment`, `channel` and `campaign`.

### Workflow steps

- `core.csat.survey` with `{ ticket }` asks about a resolved ticket. Its output is `{ sent, skipped, survey, emailed }`, where `skipped` says why it didn't ask: `opted_out`, `no_requester`, `already_asked`, `sampled_out` or `not_resolved`.
- `core.nps.send` asks the contacts of the run's organization and those below it. It takes an optional `campaign` (default: the month) and `limit` (default 500), and outputs `{ asked, emailed, campaign }`. Save a workflow at one client to ask only that client's people.

### Settings keys

`csat.enabled`, `csat.sample_percent`, `csat.thumbs`, `nps.enabled`, `nps.interval_days` and `nps.active_days`.

### API

- `GET /api/v1/tickets/{id}/csat`: a ticket's latest survey (`ticket:read`)
- `GET /api/v1/contacts/{id}/nps`: a contact's answers (`crm:read`)
- Portal: `POST /api/portal/v1/tickets/{id}/rating` `{ rating, comment }`; `GET`/`POST /api/portal/v1/me/nps` `{ score, comment }`
- The answer links: `GET`/`POST /api/portal/v1/surveys/{token}` and `GET`/`POST /api/portal/v1/nps/{token}`

The portal's address comes from the organization's portal domain, or else `HUXLEY_HTTP__PORTAL_PUBLIC_URL`.
