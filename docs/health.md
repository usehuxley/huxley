# Client health

Huxley gives each client company a health score from 0 to 100 every day, with the reasons behind it. It brings together satisfaction ratings, SLA performance, ticket trends, renewals and more, so account managers hear about an unhappy client early, before they decide to leave.

**Who this is for:** account managers and service managers who look after client relationships, and administrators who set up the scoring.

**Before you start:**

- The **Customer experience** module must be on (**Settings → Modules**). It needs the **Service desk**.
- To see a client's health you need permission to view companies (`crm:read`). To change how the score is weighted you need permission to manage companies (`crm:manage`).
- The built-in **Client health** pack, which Huxley installs for you when the module is turned on (below).

## Turn on health scores

Huxley installs the built-in **Client health** pack, with its triggers on, when the **Customer experience** module is turned on (see [Required packs](packs.md#built-in-packs)). If it was removed, install it again from **Settings → Packs** and switch on the triggers of its two workflows. They are:
- **Score client health** scores every client each morning at 06:00. You can also run it by hand.
- **Tell account managers about a declining client** notifies the client's account managers when its score drops 10 points or more in a week (once, when the decline starts, not each day it lasts): the people in the **Account Manager** role on its [account team](crm.md#account-teams). If the client has none, it notifies your administrators instead.

Scores appear from the next run onward.

## Read a client's health

Open the client (**Clients → Clients**, then the client). On the **Overview** tab, the **Health** card shows:

- the score **out of 100**, and whether the client is **Healthy** (75 or more), **Needs attention** (50 to 74) or **At risk** (under 50);
- a line showing the score over the last 90 days;
- **Why**: the factors scoring under 60, worst first;
- **All factors**: every factor, with what it's based on.

If there isn't enough data for any factor, the card says **Not enough data**.

<Screenshot alt="A client's Overview tab with the Health card: a score of 62 marked Needs attention, the 90-day trend line, the Why list naming low satisfaction and SLA misses, and the All factors list" />

## What goes into the score

| Factor | Based on |
|---|---|
| Satisfaction surveys | The share of satisfied answers in 90 days (see [Satisfaction and NPS](csat.md)) |
| Net promoter score | The NPS in 180 days |
| Client sentiment | The average tone of the client's messages in 30 days, judged by AI (see [Sentiment](#sentiment)) |
| SLA targets met | The share of tickets that missed an SLA target in 90 days |
| Tickets staying resolved | The share of resolved tickets that were reopened in 90 days |
| Ticket volume | Tickets in the last 30 days compared with the usual 30 days |
| Agreement renewals | An agreement ending within 60 days that doesn't renew automatically |
| Alignment with standards | The latest alignment score in 180 days (see [Advisory](advisory.md)) |

A factor without enough data (only a few survey answers, or a handful of tickets) doesn't count either way. The score is the weighted average of the rest.

## Change how factors are weighted

You might care more about SLA performance than ticket volume, or not use NPS at all. You need `crm:manage`.

1. Go to **Settings → Organizations** and open your MSP (or a client, to weight it differently).
2. Under **Organization Settings**, find **Client Health Model**.
3. Give each factor a weight from 0 to 10: 0 leaves it out, 10 counts most.
4. Click **Save Weights**.

The weights apply to the clients of that organization and those below it, unless they're set again further down.

## Sentiment

Sentiment is the tone of what a client writes to you: annoyed, neutral or pleased. With it, Huxley can spot a client getting frustrated before anyone fills in a survey.

**To turn it on:** set up an [AI provider](ai.md), then install the built-in **AI sentiment** pack (**Settings → Packs**) and switch on its workflows' triggers.

- **What's judged:** every client message: tickets raised by clients, and their public replies by email or in the portal. Each gets a score from −2 (very negative) to 2 (very positive) and a one-line reason.
- **Where you see it:** the ticket page's **Sentiment** card lists each judged message. The client's health score uses the average over 30 days.
- **Falling sentiment:** when a client's last 30 days average 0.75 or more below the 60 days before (with at least 3 messages in each), the pack's *Tell account managers when a client's tone turns negative* workflow notifies the client's account managers (or, without one, your administrators), with the most negative recent messages. A client is flagged at most once a week.
- **Changing how it judges:** the *Judge the tone of client messages* workflow holds the prompt and rubric, so you can change them. Each AI call is in the AI log.

<Screenshot alt="A ticket page's Sentiment card listing three client messages, each with a score from -2 to 2 and a one-line reason" />

## Act on a declining client

When a client's score drops, or their sentiment falls, Huxley raises an event. The built-in packs notify the client's account managers (or your administrators when it has none), but you can change those workflows to do more: open a task for the account manager, schedule a call, or post to a Teams channel. See [Workflows](workflows.md).

## Technical details

### Reporting sources

- `health`: each client's daily score. See [Reporting data](analytics.md).
- `sentiment`: every judged message.

### Events

- `client.health_declining` carries `name`, `score`, `previous` and `reasons`. It's raised once per decline: when a client's score first drops 10 points or more under the week before. It's raised again only after a day that isn't a decline.
- `client.sentiment_declining` carries `recent`, `previous` and `explanations` (the most negative recent messages, as "T-123: reason").

### Workflow steps

- `core.health.compute` scores the client companies of the run's organization and below for today. Running it again the same day replaces that day's score. By default a drop of 10 points or more from a week before counts as declining; `decline_points` (1 to 100) and `window_days` (1 to 90) change that. Its output is `{ companies, declining: [{ org_id, name, score, previous, reasons }], sentiment_falling: [{ org_id, name, recent, previous, explanations }] }`.
- `core.sentiment.record` stores a message's sentiment: `ticket_id`, `note_id` (empty for the ticket's description), `score` (−2 to 2) and `reason`.

### API

- `GET /api/v1/orgs/{id}/health` (`crm:read`): the latest score, factors, reasons, and 90 days of history
- `GET`/`PUT /api/v1/orgs/{id}/health-model` `{ weights }` (`crm:read`; `crm:manage` to set)
- `GET /api/v1/tickets/{id}/sentiment` (`ticket:read`): a ticket's judged messages
