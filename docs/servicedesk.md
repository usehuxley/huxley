# Service desk

The **Service desk** module (`servicedesk`) adds tickets: the requests and incidents your clients raise, worked by your technicians in service queues. It needs **Clients and contacts** (`crm`), which turns on with it.

Turn it on under **Settings → Modules**. A provider organization can turn it off for itself and its clients. With it off, nothing here exists for them.

## Tickets

**Tickets** in the sidebar lists them by view (assigned to you, unassigned, all open, resolved, closed), with search and filters for priority and queue.

**Changing many at once.** Tick tickets on the list (or **Select all**) to change them together: assignee (you, someone, a team, or nobody), priority, queue and status. Each ticket is changed on its own, so one you can't change, or that can't take the status, is reported and the rest still change.

**Who else is here.** A ticket's page shows who else has it open, and who's writing a note or reply, so two people don't answer the same requester. It updates every few seconds while you're on the page.

**Saved views.** **Save View** keeps the filters you have now under a name, as a tab after the built-in views. The filters are the view, priority, queue, client and search. A saved view is yours, unless you share it with everyone, which needs `servicedesk:configure` (shared views show a people icon). A view holds filters, not tickets, so each person sees the tickets they're allowed to. A ticket's page shows its conversation: replies, internal notes and every change, oldest first. The bar across the top has its title (the pencil edits the title and description), reference, status, priority and SLA clock, with **Assign to Me**, **Ask the Assistant** and **Merge**. The side panel on the right holds its status, properties (assignee, queue, requester, impact, urgency, priority), who should take it, SLA, details (client, type, requester, dates), time, appointments and linked tickets. The button at the right of the top bar hides or shows the panel, and the browser remembers which you chose.

**Your layout.** Click a side panel section's heading to collapse or expand it. **Customize Layout** (the layout button in the top bar) arranges the page: drag the side panel's sections and the main column's cards, or use their arrows, to change their order; hide the ones you don't need and add them back from the Hidden list; **Reset to Default** puts everything back. The description always comes first and the conversation is always shown; the other cards can go above or below it. Sections that only some tickets have (such as SLA, Problem or Change) still only show on those tickets. Your layout and collapsed sections are kept for you, not per browser, so they apply on every ticket and every device you sign in from.

A ticket belongs to the organization it's for, usually a client, and is visible to the people who can see that organization. Each has:

- **A type and a status.** Incident, Service request, Problem or Change, each with its own statuses.
- **A title and a description.**
- **Impact, urgency and priority.** See [Priority](#priority).
- **A queue, a requester and an assignee.** The requester is a contact at the ticket's organization. The assignee is a person, a team, or both.
- **Where it came from:** web, email, portal, API, workflow or phone.

**Numbers.** Tickets are numbered from one sequence across the instance, with the organization's ticket prefix (**Settings → Organization settings → Numbering**), for example `ACME-1042`. A ticket keeps its number if the prefix changes later.

**Editing.** Edits send back the `version` that was read. If someone changed the ticket in between, the edit is refused with `409` rather than overwriting their change.

## My work

**My Work** in the sidebar is a technician's start of the day:

- **Assigned to me:** your open tickets, with what needs attention first:
  1. **SLA missed:** a response or resolution target has passed.
  2. **Requester replied:** their public note is the latest one.
  3. **Due soon:** the next SLA target is within 4 hours.
  4. **New:** not started yet.

  Within each group, the ticket due soonest comes first, then by priority and age.
- **My teams:** open tickets assigned to a team you're in, but to nobody in it yet.
- **Your queues:** each queue you're a member of (directly or through a team), with its unassigned open tickets, the most urgent first.

`GET /api/v1/my-work` returns the same.

## Statuses

Every status belongs to one of five categories: `new`, `open`, `pending`, `resolved` or `closed`. Views, SLAs and reports work with the category, so a status can be named anything.

Incidents and service requests start with this workflow:

| Status | Category | Notes |
|---|---|---|
| New | new | Where tickets start |
| In progress | open | |
| Waiting on client | pending | Pauses the SLA clock |
| Waiting on third party | pending | Pauses the SLA clock |
| Resolved | resolved | Needs a resolution note |
| Closed | closed | |

**What a status needs.** A status can require something before a ticket can enter it:

- **A resolution note:** a ticket can only move to **Resolved** if it already has one, or if one is given with the change.
- **An assignee:** the ticket must be assigned.

**Allowed changes.** A type can limit which status may follow which. A type with no limits allows any change.

**Timestamps.** Moving a ticket to a `resolved` or `closed` status records when it was resolved, and closing it records when it was closed. Reopening it clears both.

## Priority

Impact and urgency each run from 1 (high) to 3 (low). Together they set the priority:

| Impact \ Urgency | 1 | 2 | 3 |
|---|---|---|---|
| **1** | P1 | P2 | P3 |
| **2** | P2 | P3 | P4 |
| **3** | P3 | P4 | P4 |

You can choose a priority yourself instead. Your choice sticks when impact or urgency change later. Setting the priority to `auto` makes it follow the table again.

## SLAs

An SLA policy sets targets for each priority: how long until the first response, and until the ticket is resolved. Both are measured in business time.

**Business hours.** A policy counts one of these:

- **The client's site hours** (the default): the hours and timezone of the client's primary site. If that site has no hours, the policy's own hours apply.
- **The policy's own hours**, in its timezone. Without one, it uses the organization's time zone setting.
- **Around the clock.**

**Holidays.** A policy can list holidays: days its clocks don't count, such as public holidays, written one a line in its **Holidays** box (`2026-12-25 Christmas Day`). They apply to whichever hours the policy uses, but not to around-the-clock policies. A ticket keeps the hours and holidays it was opened under, including holidays up to two years ahead, so holidays added later apply to new tickets only.

**Which policy applies.** A policy can be set on any organization and applies to the organizations below it too. An [agreement](agreements.md#sla) in force can also bind one. The nearest wins, and an agreement wins over a policy set on the same organization. Without either, the default policy applies: the seeded **Standard** policy.

| Priority | First response | Resolution |
|---|---|---|
| P1 | 30 minutes | 4 hours |
| P2 | 1 hour | 8 hours |
| P3 | 4 hours | 24 business hours |
| P4 | 8 hours | 40 business hours |

**How the clocks run:**

- **Fixed terms.** A ticket keeps the terms it was opened under. Changing a policy affects new tickets only.
- **Priority changes.** Changing a ticket's priority switches it to that priority's targets.
- **First response.** This clock runs from creation, and the first public reply meets it. It doesn't pause.
- **Resolution.** This clock pauses in waiting statuses (*Waiting on client*, *Waiting on third party*), stops when the ticket is resolved, and resumes if it's reopened.

**Warnings and breaches.** At 75% of a target, and again when the target is missed, Huxley adds a line to the ticket's timeline. It also emits an event that workflows can be triggered by:

- `ticket.sla_warning` for a warning.
- `ticket.sla_breached` for a missed target.

The event's `clock` field is `response` or `resolution`.

**Setting up.** Managing policies and choosing them for organizations needs `servicedesk:configure`:

- `GET`, `POST /api/v1/servicedesk/sla-policies`, and `PUT`, `DELETE /api/v1/servicedesk/sla-policies/{id}` manage policies.
- `GET`, `PUT /api/v1/orgs/{id}/sla` reads or sets an organization's policy. Setting `null` makes it follow the one above.

## Notes and history

Notes are one of three kinds:

- **Public:** the requester will see it, through the portal and email once those arrive.
- **Internal:** for your team only.
- **Resolution:** how the ticket was resolved.

The first public note from a person sets the ticket's **first response** time.

**History.** Every change appears on the ticket's activity timeline and in the audit log. Changes also emit events that workflows can be triggered by: `ticket.created`, `ticket.updated`, `ticket.status_changed`, `ticket.assigned` and `ticket.note_added`.

## Time

**Logging time.** Log time on a ticket from its **Time** card. Give the time spent (`45m`, `1h 30m`), the day, a work type, whether it's billable, and notes. The card shows each entry and the total. Everyone logs their own time and can delete their own entries. Logging time on a ticket needs `ticket:write` on it.

**Work types.** These say what kind of work the time was, and whether it's billable by default. Set them up under **Settings → Work Types** (`servicedesk:configure`). Huxley starts with these:

- **On tickets:** Remote support, Onsite, Project work and Travel.
- **Non-ticket time:** Admin, Internal meeting and Training.

A work type can be archived; its entries keep it.

**My time.** **My Time** in the sidebar shows your week, day by day, with the total and how much is billable; the arrows move between weeks. Log time that isn't on a ticket there (admin, a meeting, a course, travel), and delete your entries.

**Timers.** **Start Timer** on My time, or **Timer** on a ticket's Time card, counts while you work; stopping it fills in the time spent (whole minutes, rounded up) for you to log. A timer is kept in your browser, so it survives a reload or closing the tab, but not a switch to another browser.

Timesheets, where people submit their week's time and a lead approves it, come with agreements.

## Linked and merged tickets

**Links.** On a ticket's page, **Linked tickets** connects it to another by reference (e.g. T-1042):

- **Related:** related tickets, even at different clients.
- **Parent and child:** for example, an outage and the tickets it caused.

A ticket has at most one parent, and a ticket can't end up as its own parent. Each link shows on both tickets, and either side can remove it.

**Merging.** **Merge** folds a duplicate into another ticket of the same organization:

- The duplicate's notes, attachments and emails move to the other ticket.
- The duplicate is closed, with a note that it was merged, and both tickets' histories say so.
- Replies to the duplicate's emails, by its subject token or its message ids, go to the ticket it was merged into.

## Ticket templates

A template sets up a common ticket: its type, title, description, impact, urgency and queue. Examples are a new starter, a leaver, or a password reset. Set templates up under **Desk → Ticket Templates** (`servicedesk:configure`).

On **New Ticket**, choose a template and its fields are filled in. Finish them (the title, say) and create the ticket. **Use** on a template opens New ticket with it chosen.

## Canned responses

Canned responses are replies and internal notes that technicians use again and again: a password reset, a request for more detail, a hand-off. Set them up under **Settings → Canned Responses** (`servicedesk:configure`), each with a name, an optional category, the kind of note it makes, and its text.

On a ticket, **Insert a response** puts one in the note box, after anything already written, and switches to its kind. Edit it before sending if you need to. Its placeholders are filled in for the ticket and for you:

| Placeholder | Becomes |
|---|---|
| `{{requester.first_name}}`, `{{requester.name}}` | The requester's first or full name |
| `{{ticket.reference}}`, `{{ticket.title}}` | The ticket's reference (e.g. T-1042) and title |
| `{{client.name}}` | The ticket's organization |
| `{{me.name}}`, `{{me.first_name}}` | Your name |

A placeholder that isn't on the list is left as written.

## Queues

A service queue is where tickets wait to be picked up. It belongs to an organization, usually your MSP, and its members are people and teams.

Set them up under **Settings → Service Queues**, which needs `servicedesk:configure`. Archiving a queue removes it from lists and from new tickets. Tickets already in it stay there until they're moved.

## Support tiers and escalation

**Support tiers** are the levels a ticket can be escalated through, such as Tier 1 (the helpdesk), Tier 2 (engineers) and Tier 3 (specialists and vendors). Keep them under **Settings → Support Tiers**, which needs `servicedesk:configure`. Each tier belongs to an organization (usually your MSP, like its queues) and has a **queue**, a **team**, or both: where escalated tickets go and who they're assigned to. A tier's queue is one of its organization's or one above it. Tiers are in order, lowest first; move them up and down to change it. A ticket uses the tiers of the nearest organization at or above its own that has any.

**Which tier a ticket is at.** The tier it was escalated to; otherwise the (lowest) tier its queue belongs to; otherwise none. Moving a ticket to another queue by hand forgets the tier it was escalated to, so it follows its queue again. The ticket page shows its tier under **Details**.

**Escalating** moves a ticket up one tier: to the tier above the one it's at or, when it's at no tier, to the second tier (a ticket at no tier counts as being at the first). The ticket takes the new tier's queue (it keeps its own when the tier has none) and the new tier's team (none when the tier has none), nobody is assigned until someone there picks it up, and the reason goes on its activity. There's nothing above the top tier, and closed tickets can't be escalated.

**Escalating, or asking to.** People with `ticket:escalate` (owners and administrators, or a role you give it to, such as a service desk lead) see **Escalate** on the ticket page, and escalate directly with a reason. Everyone else who works the ticket (`ticket:write`) sees **Request Escalation** instead: they give a reason, and the request waits on the ticket, shown at the top of its page. One request waits per ticket; whoever asked can withdraw it.

Those who may escalate it are told (`ticket.escalation_requested`): the ones in the next tier's team or queue when any of them may, otherwise everyone who may. They find waiting requests under **Tickets → Escalation Requests** (`GET /api/v1/tickets?escalation=requested`), and on the ticket **Approve** (which escalates it) or **Decline** with a note. Whoever asked hears the outcome (`ticket.escalation_decided`). Escalating a ticket directly approves a request waiting on it.

**From workflows.** The `core.ticket.escalate` step escalates a ticket in the same way, so workflows can escalate on, say, an SLA breach (see [workflows.md](workflows.md)). Nothing escalates automatically unless you build such a workflow. Escalations emit `ticket.escalated`; requests `ticket.escalation_requested`, and declined or withdrawn requests `ticket.escalation_closed`.

## Dispatch

A queue's **dispatch** setting says how its new tickets are assigned:

| Setting | Who gets the ticket |
|---|---|
| **Manual** (the default) | Nobody automatically; someone picks it up. |
| **Round-robin** | Members take turns: whoever dispatch hasn't given one of the queue's tickets for longest. |
| **By load** | Whoever has the fewest open tickets (assigned to them and not resolved), then by turn. |
| **By skills** | Whoever's skills best meet the queue's and ticket type's requirements, then by load and turn. Needs the [Workforce](workforce.md) module; without it, this works like *By load*. |

The candidates are the queue's members: its people, and the people in its teams. With the Workforce module on, dispatch skips anyone missing a certification the work requires, on approved time off that day, or outside their working hours, whatever the setting. When nobody can take a ticket, it stays unassigned.

Dispatch runs as a workflow, so it can be followed, changed or replaced like any other. The built-in **Service desk dispatch** pack (`huxley/servicedesk-dispatch`) adds *Dispatch tickets*. It runs when a ticket is created in a queue, or moved to another queue, without an assignee. Install it under **Settings → Packs → Built-in packs** and switch on its workflow's trigger. Its step, `core.ticket.dispatch`, can also be used in your own workflows, for example to dispatch by another strategy or to reassign.

Each dispatch run's output says who was chosen, or why nobody was, and what was considered about each member: their open tickets, skill match, and why anyone was skipped.

### Who should take it

An open ticket's page lists the three people best placed to take it, each with a score out of 100, the reasons and the cautions, and an **Assign** button (ADR-048). The score adds up:

| Part | Points |
|---|---|
| Skill match | 40 |
| Available now | 20 |
| Load: lighter than the others | 15 |
| History: tickets resolved in this queue in 90 days | 15 |
| Familiarity: the client's tickets worked in 180 days | 10 |

- **Skills:** the requirements are the ticket's own, its queue's and its type's (see [What work requires](workforce.md#what-work-requires)).
- **Certifications:** someone missing a required certification scores at most 30 and comes after everyone qualified.
- **Candidates** are the queue's members, or without any, the people who may work tickets there.
- **Without the Workforce module**, skills and availability aren't weighed.

`GET /api/v1/tickets/{id}/recommendations?limit=…` (`ticket:read`) returns the same list, and the `core.dispatch.recommend` step gives it to workflows, for example to assign the top pick or to tell a dispatcher why.

## Appointments and the dispatch board

**Appointments.** An appointment books someone for work on a ticket at a set time: an onsite visit, or a remote session the requester needs to be at. Book one from the ticket's **Appointments** card with who, the day, the start and how long. A booking can last up to 24 hours, and nobody can be booked twice at once, even across clients. Booking, moving and cancelling show in the ticket's history. Booking needs `ticket:write` on the ticket.

**The dispatch board.** **Dispatch** in the sidebar shows a week, one row per person:

- **Who's on it:** the members of a queue (or of every queue), and anyone with a booking that week.
- **Each day shows:**
  - their appointments, which link to the ticket
  - their working hours, or "Off" on days they don't work
  - their time off (both come from the [Workforce](workforce.md) module, when it's on)

It needs `ticket:read`. You see the appointments on tickets you can read, and the members of queues in organizations where you can read tickets. Calendar event titles (where an organization keeps them) show only to the person themselves and to dispatchers, those with `ticket:write`; everyone else sees the time as busy.

## Notifications

The built-in **Service desk notifications** pack (`huxley/servicedesk-notifications`) tells technicians about their tickets. Each workflow notifies the person a ticket is assigned to or, when no person has it, everyone in its team:

| Workflow | When | Kind |
|---|---|---|
| *Notify on assignment* | A ticket is created with an assignee, or assigned. Whoever assigned it isn't told, and dispatch counts as nobody. | `ticket.assigned` |
| *Notify on requester replies* | The requester replies by email. | `ticket.replied` |
| *Notify on SLA warnings and breaches* | A ticket is close to an SLA target, or misses one. | `ticket.sla` |

Install it under **Settings → Packs → Built-in packs** and switch on its workflows' triggers. They're ordinary workflows, so they can be changed: for example, to also post to a Teams or Slack channel. Each person chooses how they hear about each kind (in the app, by email, or neither) under **Notifications**.

**Chat alerts.** The built-in **Service desk chat alerts** pack (`huxley/servicedesk-chat`) posts **urgent** (P1 and P2) new tickets, and tickets that **missed an SLA target**, to a team channel:

- *Ticket alerts in Slack* posts through the Slack integration to the channel in the organization variable `servicedesk_slack_channel` (e.g. `#service-desk`). The Slack app needs `chat:write` and to be in the channel. If Slack refuses (a wrong channel, say), the run fails and says why.
- *Ticket alerts in Microsoft Teams* posts a card to a channel's incoming webhook. Make one with the channel's Workflows app (*Post to a channel when a webhook request is received*), and keep its URL as the organization secret `servicedesk_teams_webhook`.

Each does nothing until its variable or secret is set, so install the pack, publish the one you want, and set its channel.

Ticket events carry `actorId` (who made the change; none for the system or a requester) and the assignee's `assigneeUserId` and `assigneeTeamId`. The SLA events carry the assignee too.

## Email

Mail sent to a service desk mailbox becomes tickets and replies.

### Mailboxes

A mailbox belongs to an organization, usually your MSP, and has an address. **What it's for** is *Tickets* (the default) or *Sales email*. A sales mailbox never opens tickets: its messages are logged on contacts and deals instead (see [Sales](sales.md#logging-email)). A ticket mailbox's rules say what happens to its mail:

- **New tickets:** their type and queue.
- **Unknown senders:** what happens when the sender isn't a contact:
  - **Create a contact** (the default). The contact goes at the company whose contacts share the sender's email domain, or else at the mailbox's organization for unknown senders. Personal-mail domains such as gmail.com don't count.
  - **Open the ticket without a requester**, in that organization.
  - **Ignore the message.**
- **Strip quoted replies and signatures** (on by default).

**How mail arrives.** There are three ways.

**Fetched over IMAP.** For an `imap` mailbox, give the server (`host`, `port`, `security`, `username`, `folder`) and a password. The password is encrypted with your organization's key and is never shown again; leave it out when saving to keep it.

- **Security:** `tls` (the default, port 993), `start_tls` (port 143), or `none` for a server on your own network.
- **Folder:** `INBOX` by default.
- **Polling:** the *Poll mailboxes* workflow fetches every minute.
- **What gets fetched:**
  - The first time, it takes the folder's unread messages, not its whole history.
  - After that, it takes whatever is new, up to 50 messages per mailbox per run.
- **Read flags:** fetched messages are marked read.
- **Errors:** if a mailbox can't be reached (a wrong password, say), its error is kept on the mailbox, and the other mailboxes are still fetched.

**Microsoft 365.** For a `graph` mailbox, Huxley reads the mail through Microsoft Graph, using a Microsoft Graph connection (Huxley's Microsoft Graph pack, `huxley/msgraph`, from the [pack registry](packs.md#integration-packs)). The connection's app registration needs the **Mail.ReadWrite** application permission, and **Mail.Send** to send replies.

- **Settings:**
  - **Connection:** its key, or empty for the one the organization uses.
  - **Mailbox:** a user or shared mailbox's address, or empty for the mailbox's own address.
  - **Folder:** empty for the inbox.
- **Polling:** the *Poll mailboxes* workflow fetches every minute.
- **What gets fetched:** each run takes the folder's unread messages, oldest first, up to 50 per mailbox per run. Each message is downloaded whole (as MIME, like IMAP), kept, and then marked read in Microsoft 365, so it isn't fetched again.
- **Errors:** if Graph refuses (a missing permission, say), its error is kept on the mailbox, and the other mailboxes are still fetched.

**Posted to Huxley.** For a `forward` mailbox, mail arrives by being posted to it, the way a mail server's forwarding rule or a mail service's inbound webhook would:

```sh
curl -X POST https://huxley.example.com/api/v1/mailboxes/<id>/messages \
  -H "Authorization: Bearer $HUXLEY_TOKEN" -H "Content-Type: message/rfc822" \
  --data-binary @message.eml
```

Posting needs `mailbox:ingest`, so give that to a service account used only for this.

**What Huxley keeps.** Each message is kept once, by its `Message-ID`: the raw message in object storage, and what Huxley needs from it in the database. Huxley then emits `email.received` in the mailbox's organization.

### Email to ticket

Set it up in four steps:

1. Install the built-in pack **Service desk email** at your MSP, under **Settings → Packs → Built-in packs**.
2. Switch on its workflows' triggers. Like any pack's workflows, they arrive published with their triggers off.
3. Add a mailbox under **Settings → Mailboxes**.
4. Send it an email.

The pack (`huxley/servicedesk-email`) adds three workflows:

- *Poll mailboxes* fetches IMAP mail every minute.
- *Email to ticket* turns each email into a ticket or a reply (below).
- *Email replies* emails your public notes to the requester (see [Email replies](#email-replies)).

*Email to ticket* runs the `core.ticket.from_email` step for each email, which does this:

1. **Skips automatic mail:** out-of-office and other auto-replies, bounces, and list or bulk mail.
2. **Skips loops:** mail from one of Huxley's own mailboxes, or more than 20 messages from one sender to a mailbox in an hour.
3. **Threads replies.** It looks for the `[HX#1042]` token in the subject first, then the messages the email answers (`In-Reply-To` and `References`).
   - **An open ticket:** the reply becomes a public note from the sender.
   - **A resolved ticket:** it reopens, with the reply as a note.
   - **A closed ticket:** the reply opens a new ticket instead.
4. **Opens a ticket** for the sender's company if the email isn't a reply. The subject, without `Re:` or `Fwd:`, becomes the title, and the text becomes the description. Its source is *email*, and the SLA applies as usual.
5. **Attaches files.** The email's attachments go on the ticket. Images shown in the text don't.

What became of each email is recorded on it: `GET /api/v1/mailboxes/{id}/emails` lists a mailbox's latest emails. The workflow is an ordinary one: copy it to add steps, for example to triage new tickets with AI.

Mailboxes are managed with `servicedesk:configure`:

- `GET`, `POST /api/v1/mailboxes`
- `GET`, `PUT`, `DELETE /api/v1/mailboxes/{id}`

### Email replies

A public note written on a ticket is emailed to the ticket's requester by the *Email replies* workflow.

- **Who it's from:** the mailbox the ticket's mail came to. If no mail came, it's the nearest mailbox at the ticket's organization or above.
- **The subject:** it carries the ticket's `[HX#1042]` token.
- **Threading:** the message continues the email thread (`In-Reply-To`, `References`), so the requester's answer comes back to the same ticket, even if their mail client drops the token.
- **The text:** your note, your name and the mailbox's name, and a line saying that replying adds to the ticket.
- **What isn't emailed:** internal and resolution notes, notes that came from the requester by email, and notes already sent. A ticket without a requester address isn't emailed either.

Each note shows whether it was emailed, and to whom, or why sending failed. A failed send is retried by the workflow.

**How it's sent.** The email has the mailbox's address as its sender and as **Reply-To**. It goes out the first of these ways that applies:

- **The mailbox's own SMTP server**, if it has one. Tick **Send replies through this mailbox's own SMTP server** and give the server, security and port. It signs in with the IMAP username, or another one, and the mailbox's stored password. The reply then leaves from the mailbox's own account, which is often what its domain's SPF and DKIM already allow.
  - **Security:** TLS (port 465), STARTTLS (587), or none for a server on your own network.
- **Microsoft Graph**, for a Microsoft 365 (`graph`) mailbox without its own SMTP server. Huxley sends the whole message, threading headers included, through the mailbox's Graph connection: it's created as a draft in that mailbox and then sent, so it's kept in its **Sent Items**. The connection's app registration needs **Mail.Send** (and **Mail.ReadWrite**, which fetching already needs). No SMTP server is involved. If Graph won't send it (say, **Mail.Send** is missing), the draft is deleted and the send is retried like any other.
- **Otherwise, the instance's own email** (SMTP or Microsoft 365, set under **Settings → Email**: see [Running Huxley](operations.md#email)). That server must be allowed to send as the mailbox's address. If it isn't, the message may be rejected or marked as spam, so set up SPF and DKIM for that domain accordingly.

**Tickets as records.** Tickets now also take attachments, custom fields and tags, like organizations and contacts do.

## In workflows

Workflows can open, read, find, update, dispatch and escalate tickets and add notes, with the `core.ticket.*` steps (see [workflows.md](workflows.md)). Like the other record steps, they work with the run's organization and those below it. They refuse to write values derived from secrets.

## Permissions

| Permission | Allows | Built-in roles |
|---|---|---|
| `ticket:read` | Seeing tickets, their notes and their activity | Technician, Read-only |
| `ticket:write` | Creating and working tickets: editing, notes, status, assignment, asking for escalation | Technician |
| `ticket:escalate` | Escalating tickets to the next support tier, and approving or declining escalation requests | Owner, Admin |
| `servicedesk:configure` | Setting up queues, support tiers, SLA policies and mailboxes (instance-wide) | Owner, Admin |
| `mailbox:ingest` | Posting email to mailboxes (instance-wide) | Owner, Admin |

## API

| Method and path | What it does |
|---|---|
| `GET /api/v1/tickets` | List tickets. Filter with `orgId`, `queueId`, `assignee` (a person's id, `me` or `none`), `state` (`open`, the default, or `resolved`, `closed` or `all`), `priority` (e.g. `p1,p2`), `escalation=requested` (only tickets with an escalation request waiting) and `search` (title or number) |
| `POST /api/v1/tickets` | Create a ticket |
| `GET /api/v1/tickets/{id}` | Read a ticket |
| `POST /api/v1/tickets/bulk` | Change up to 100 tickets at once: `ids`, `changes` (`priority`, `queueId`, `assigneeUserId`, `assigneeTeamId`) and `status`. Reports each ticket |
| `PATCH /api/v1/tickets/{id}` | Edit a ticket. A field you leave out is unchanged. `null` clears the queue, requester or assignee |
| `POST /api/v1/tickets/{id}/status` | Change the status, with a `resolution` where it's needed |
| `GET`, `POST /api/v1/tickets/{id}/notes` | Read or add notes |
| `GET /api/v1/tickets/{id}/activity` | Read the timeline |
| `POST /api/v1/tickets/{id}/presence` | Say you're on the ticket (`typing`, or `leaving`); returns who else is there |
| `GET`, `POST /api/v1/canned-responses`, and `PUT`, `DELETE /api/v1/canned-responses/{id}` | Read and manage canned responses |
| `GET`, `POST /api/v1/tickets/{id}/links`, `DELETE /api/v1/tickets/{id}/links/{otherId}` | Read, add (by `otherId` or `reference`, as `related`, `parent` or `child`) and remove links |
| `POST /api/v1/tickets/{id}/merge` | Merge into another ticket (`intoId` or `into`, a reference) |
| `GET /api/v1/tickets/{id}/responses` | Canned responses filled in for a ticket and you |
| `GET`, `POST /api/v1/ticket-views`, and `PUT`, `DELETE /api/v1/ticket-views/{id}` | Your saved views and the shared ones |
| `GET`, `POST /api/v1/ticket-templates`, and `PUT`, `DELETE /api/v1/ticket-templates/{id}` | Read and manage ticket templates |
| `GET /api/v1/tickets/{id}/time`, `POST` the same | A ticket's time; log yours |
| `GET /api/v1/time-entries?from=…&to=…`, `POST /api/v1/time-entries` | Your time over up to 62 days; log non-ticket time |
| `PUT`, `DELETE /api/v1/time-entries/{id}` | Change or delete your entry |
| `GET`, `POST /api/v1/work-types`, and `PUT`, `DELETE /api/v1/work-types/{id}` | Read and manage work types |
| `GET`, `POST /api/v1/tickets/{id}/appointments`, and `PUT`, `DELETE /api/v1/appointments/{id}` | A ticket's appointments; book, move and cancel |
| `GET /api/v1/dispatch/board?from=…&days=…&queueId=…` | The dispatch board: people with their appointments, hours and time off |
| `GET /api/v1/my-work` | Your tickets (with why they need attention), your teams' unclaimed tickets, and what's unassigned in your queues |
| `GET`, `POST /api/v1/queues`, and `GET`, `PUT`, `DELETE /api/v1/queues/{id}` | Read and manage queues, including `dispatch` (`manual`, `round_robin`, `load` or `skills`) |
| `GET /api/v1/servicedesk/types` | Read ticket types, their statuses and allowed changes |
| `GET`, `POST /api/v1/servicedesk/tiers`, `PUT`, `DELETE /api/v1/servicedesk/tiers/{id}`, and `PUT /api/v1/servicedesk/tiers/order` | Read and keep support tiers, and put an organization's in order |
| `GET /api/v1/tickets/{id}/escalation` | A ticket's tier, the next one, the request waiting, and whether you may escalate or ask |
| `POST /api/v1/tickets/{id}/escalate` | Escalate a ticket (`reason`) |
| `POST`, `DELETE /api/v1/tickets/{id}/escalation-request` | Ask for escalation (`reason`); withdraw your request |
| `POST /api/v1/tickets/{id}/escalation-request/approve`, `…/decline` | Approve (escalating it) or decline (with a `note`) the request waiting |
| `GET /api/v1/servicedesk/priority-matrix` | Read the priority table |
| `GET /api/v1/search/tickets?q=…&orgId=…` | Tickets by meaning: `{ available, message, hits: [{ id, reference, title, orgName, statusName, score }] }` |

## Search by meaning

**Tickets → By Meaning** finds tickets about the same thing as your words, even when they use other words: "the printer is out of paper" finds *Toner light is on*. Results are ranked by how close they are in meaning, as a percentage.

To set it up:

1. **pgvector in the database.** Huxley installs the extension if the database has it and Huxley may install it: use a PostgreSQL image with pgvector, such as `pgvector/pgvector:0.8.2-pg18`, or install the `postgresql-18-pgvector` package. Without it, searching by meaning says so and nothing is embedded or spent.
2. **An embeddings provider** under **Settings → AI** (see [AI providers](ai.md#embeddings-provider)).
3. **The Service desk search by meaning pack** (`huxley/servicedesk-search`): install it and publish *Embed tickets*. Every 5 minutes it embeds new and changed tickets, up to 200 a run, so a backlog takes a few runs.

How it works:

- **What's embedded:** a ticket's title and description (its first 8,000 characters). A ticket is embedded again when either changes, when it moves organization, or when its provider's model changes. Merged tickets aren't embedded.
- **Searching:** your words are embedded by the embeddings provider of the organization you've picked in the switcher, and compared with the tickets that provider's model embedded. A search is an AI call: it's logged and counts toward the budget, and it needs `ai:use` there as well as `ticket:read`.
- **What you see:** only tickets you may read, the nearest 20.

## AI triage

The built-in **AI Triage** pack (`huxley/ai-triage`) suggests a queue and priority for each ticket a client raises, by email or in the portal, using your [AI provider](ai.md) and your queues (ADR-047).

- **Set up:** install it, publish *Triage new tickets with AI*, and give your queues descriptions. The AI reads them to choose.
- **What it does:** it picks a queue (or none), a priority and, with the [Workforce](workforce.md) module, the skills the ticket needs (from your skill catalog), with a one-line reason. While no one has changed the ticket, it applies them:
  - the queue, only if the ticket has none
  - the priority
  - the skills, as the ticket's own requirements at *working* level, if it has none (so [recommendations](#who-should-take-it) weigh them)

  Afterwards suggestions are only recorded.
- **Suggest only:** turn off **Apply AI triage automatically** in an organization's settings, and triage only records its suggestions there.
- **Settings → AI triage:**
  - **On live tickets:** how often suggestions matched where resolved tickets ended up (90 days).
  - **Labeled samples:** examples with the right queue and priority. Add them by hand, or **Add Recently Resolved Tickets** to take tickets as people left them.
  - **Run evaluation:** runs the workflow, as published, on every sample and scores it. You see queue and priority accuracy against the **AI triage accuracy target** (an organization setting, 80% by default), and each miss with the AI's reason or the failed run. Change the prompt or the model, publish, and run it again to compare.
- **API** (`servicedesk:configure`):
  - `GET /api/v1/triage/options?orgId=…`
  - `GET`/`POST /api/v1/triage/samples`, `POST /api/v1/triage/samples/from-tickets`, `DELETE /api/v1/triage/samples/{id}`
  - `GET`/`POST /api/v1/triage/evaluations`, `GET /api/v1/triage/evaluations/{id}`
  - `GET /api/v1/triage/agreement?orgId=…` (`ticket:read`)

## Ticket insights

A ticket's **Insight** card helps whoever picks it up (ADR-050):

- **Summary, entities and next step:** with the built-in **AI ticket insights** pack (and an [AI provider](ai.md)), each new note or reply refreshes a summary of at most 60 words. The card also shows the people, devices, applications and errors the ticket mentions, and a suggested next step. **Refresh** asks for a new one now. Summaries are only shown to staff.
- **Similar tickets:** the nearest tickets in meaning to this one, from its own embedding (the [search by meaning](#search-by-meaning) pack's), among those you can read. This needs no AI call. Before the ticket is embedded, the card leaves them out.

Knowledge articles and Actions suggested for the ticket appear in their own cards.

API (`ticket:read`):
- `GET /api/v1/tickets/{id}/insight`
- `POST /api/v1/tickets/{id}/insight/refresh` (raises `ticket.insight_requested`)
- `GET /api/v1/tickets/{id}/similar?limit=…`

## Auto-documentation

With the built-in **AI auto-documentation** pack (and an [AI provider](ai.md)), resolving a ticket drafts its paperwork (ADR-051):

- **A resolution note:** an internal note, "Resolution summary (AI draft): …", with the cause and the fix.
- **A knowledge article**, when the fix would help others: drafted, tagged `ai-draft`, linked to the ticket and **submitted for review** in the [knowledge base](knowledge.md). It's published only when a reviewer approves it. To have these articles follow one of your [knowledge templates](knowledge.md#templates), set the organization [variable](workflows.md#variables-and-secrets) `kb_draft_template` to its key: the AI writes to the template's headings, and the draft takes its category, visibility and tags.
- **Suggested time**, when whoever resolved it logged no time on it: **My Time** shows it under *Suggested from your tickets*. Check the minutes, pick a work type and **Log It** to make a real time entry, or **Dismiss** it. Suggestions never count toward timesheets or billing until logged.

API: `GET /api/v1/time-suggestions` (yours), `POST /api/v1/time-suggestions/{id}/accept` `{ workTypeId, minutes?, notes? }` (needs `ticket:write` on the ticket), `POST /api/v1/time-suggestions/{id}/dismiss`.

## Coming next

Sending replies through Microsoft Graph.
