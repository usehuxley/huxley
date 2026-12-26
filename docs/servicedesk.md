# Service desk

The service desk is where your clients' requests and problems become **tickets**, and where your technicians work them: reply to the requester, log time, escalate, and resolve. This page follows a ticket from start to finish, then covers how administrators set the service desk up.

**Who this is for:** technicians, dispatchers and service managers. The second part, [For service desk administrators](#for-service-desk-administrators), is for whoever sets up queues, tiers, SLAs and mailboxes. [Technical details](#technical-details) at the end lists events, permissions and the API.

**Before you start:**

- The **Service desk** module must be on (**Settings → Modules**). It turns on **Clients and contacts** with it.
- To see tickets you need permission to view tickets (`ticket:read`). To create and work them you need permission to work tickets (`ticket:write`). The built-in **Technician** role has both.
- To escalate tickets directly, or approve escalation requests, you need permission to escalate (`ticket:escalate`). Without it you can still ask for escalation.

## How tickets work

A few words you'll see everywhere on the service desk:

- **Ticket.** One request or problem from a client. It has a reference such as `T-1042`, a title, a description and a conversation. A ticket belongs to an organization, usually a client, and anyone who can see tickets for that client can see it.
- **Type.** **Incident** (something is broken), **Service request** (someone needs something), **Problem** (the cause behind incidents) or **Change** (a planned change). Problems and changes are covered in [Changes and problems](changes.md).
- **Requester.** The contact at the client who raised the ticket.
- **Queue.** Where a ticket waits to be picked up, such as *Helpdesk* or *Network*. Your administrator sets up the queues and who works each one.
- **Assignee.** The person, the team, or both, who has the ticket now.
- **Status.** Where the ticket is in its life: **New**, **In Progress**, **Waiting on Client**, **Waiting on Third Party**, **Resolved** or **Closed**.
- **Priority.** P1 (critical) to P4 (low). Huxley works it out from the ticket's **impact** (how many people or how much is affected) and **urgency** (how soon it matters). See [Priority](#priority).
- **SLA.** The service level agreement: how soon the requester must get a first response, and how soon the ticket must be resolved. Huxley counts down both and warns you before a deadline. See [SLAs](#slas).
- **Support tier.** The level of support a ticket is at, such as Tier 1 (helpdesk) or Tier 2 (engineers). Tickets move up a tier when they're escalated. See [Support tiers and escalation](#support-tiers-and-escalation).

Tickets arrive from your clients by email and the [client portal](portal.md), from your own staff, and from workflows and other systems.

## Start your day in My Work

**Home → My Work** shows what's yours, most urgent first.

- **Assigned to me:** your open tickets. Those that need attention come first, in this order:
  1. **SLA missed:** a first response or resolution deadline has passed.
  2. **Requester replied:** the requester's reply is the latest thing on the ticket.
  3. **Due soon:** the next SLA deadline is within 4 hours.
  4. **New:** nobody has started on it yet.

  Within each group, the ticket due soonest comes first, then by priority and age.
- **My teams:** open tickets assigned to a team you're in, but to nobody in it yet.
- **Your queues:** one card for each queue you work (directly or through a team), with its unassigned open tickets. Click the card's link to see them all on the ticket list.

<Screenshot alt="Home → My Work: the Assigned to me card with tickets grouped as SLA missed, Requester replied and Due soon, then the My teams card and a Helpdesk queue card with two unassigned tickets" />

## Find tickets

**Desk → Tickets** lists tickets. The tabs across the top are **views**:

| View | Shows |
|---|---|
| **Assigned to Me** | Your open tickets (the default) |
| **Unassigned** | Open tickets nobody has |
| **All Open** | Every open ticket you can see |
| **Escalation Requests** | Open tickets waiting for someone to approve an escalation |
| **Resolved** | Resolved tickets |
| **Closed** | Closed tickets |

Under the tabs you can narrow the list:

- **Search:** type words from the title, or a reference such as `T-1042`, and click **Search**.
- **Priority:** for example **P1 and P2**.
- **Queue:** one queue, or **All queues**.
- **Project:** type a project's name and pick it, to see the tickets related to that project. Click **show all** to drop it. You need to read projects (`project:read`) to have this filter.

Each row shows the ticket's client, status, priority, assignee, a bar for its SLA, and when it last changed. When a ticket on the page is related to a project you can read, a **Project** column shows it. An **SLA missed** badge marks tickets that are already late.

<Screenshot alt="Desk → Tickets with the Assigned to Me view selected, the search box, the priority and queue filters, Save View on the right, and a list of tickets with their status, priority, assignee and SLA bar" />

### Save a view

If you check the same filters every day, save them as your own view:

1. Pick a view tab and set the filters you want.
2. Click **Save View**.
3. Type a **Name**, for example "Urgent, unassigned". Tick **Share with everyone** if you want your colleagues to have it too (you need permission to set up the service desk, `servicedesk:configure`, to share).
4. Click **Save**.

Your view appears as a tab after the built-in ones; shared views show a people icon. A view saves filters, not tickets, so everyone sees only the tickets they're allowed to. To remove one, open it and click **Delete View**.

### Find tickets by meaning

**By Meaning**, next to **Search**, finds tickets about the same thing even when they use other words: "the printer is out of paper" finds *Toner light is on*. Describe what you're looking for and click **Search**. Results show how close each one is, as a percentage.

This needs setting up first; see [Search by meaning](#search-by-meaning).

## Create a ticket

1. Go to **Desk → Tickets** and click **New Ticket**.
2. To start from a [template](#ticket-templates), choose it under **Template**. Its fields are filled in for you.
3. Choose the **Client**, then the **Type**.
4. Give the ticket a **Title** and a **Description**.
5. Set the **Impact** and **Urgency** (**High**, **Medium** or **Low**). Huxley works out the priority from them.
6. Optionally choose a **Queue**, the **Requester** and an **Assignee**.
7. Under **Received by**, say how the request came in: **Web**, **Phone**, **Email**, **Portal**, **API** or **Workflow**.
8. Click **Create Ticket**.

The ticket gets its reference and its SLA deadlines straight away. If its queue assigns tickets automatically, it may be assigned to someone within a moment (see [Dispatch](#dispatch)).

## Work a ticket

Click a ticket to open it. Like other records, it opens as a tab in the top bar.

<Screenshot alt="A ticket page: the top bar with the reference, title, status, priority and SLA badges and the Assign to Me and Ask the Assistant buttons and the Actions menu; the description and the conversation in the main column; the side panel with Status, Properties, Who Should Take It, SLA and Details" />

The page has three parts:

- **The top bar:** the title, reference, status, priority and the SLA countdown, with the buttons for the whole ticket: **Assign to Me**, **Ask the Assistant**, and the **Actions** menu, which holds **Escalate** (or **Request Escalation**), **Merge** and **Download PDF**. Open it with a click, or with Enter or Space when it has focus; the arrow keys move through it and Escape closes it. The two buttons at the far right are **Customize Layout** and the button that hides or shows the side panel.
- **The main column:** the **Description**, then the **Conversation** (every reply, internal note and change; see [Read the conversation](#read-the-conversation)) with the reply box. Other cards, such as **Insight**, **Actions**, **Assets** or **Knowledge**, sit above or below the conversation.
- **The side panel:** **Status**, **Properties**, **Who Should Take It**, **SLA**, **Project**, **Details**, **Time**, **Appointments** and **Linked Tickets**.

**Who else is here.** If someone else has the ticket open, a line at the top of the conversation says so, and says when they're writing a reply. Check it before you answer, so two people don't reply to the same requester.

### Take a ticket

Click **Assign to Me** in the top bar. To give it to someone else, use **Properties** (below) or **Who Should Take It**.

### Read the conversation

The conversation holds two kinds of entry:

- **Messages** are cards, each with who wrote it and a label saying whose voice it is:
  - **Client:** the requester or another contact, from the portal or by email. Teal edge.
  - **Technician:** a reply from your team, which the requester sees. Accent-coloured edge.
  - **Internal Note:** only your team sees it. Lock icon, yellow edge and background.
  - **Resolution:** how the ticket was resolved. Green edge and background.
- **Activity** is what was done to the ticket, one short line each with an icon: created, status changes, assignments and other edits, links, merges, escalations, SLA alerts and Actions run. Lines from workflows, schedules and integrations show the Huxley mark.

Above the conversation:

- **All**, **Messages** and **Activity** choose what's shown, for this visit.
- **Oldest First** and **Newest First** choose the order. Your choice is kept for every ticket, in every browser. Newest first, the reply box moves to the top, where the next entry goes.

### Reply to the requester or add an internal note

The reply box (under the conversation, or above it when it's newest first) writes either kind of note:

- **Reply:** the requester sees it. It's emailed to them, and they see it in the portal. Your first reply meets the ticket's first response deadline.
- **Internal note:** only your team sees it. Internal notes are labelled **Internal Note**, with a lock icon and a yellow background, in the conversation.

1. Choose **Reply** or **Internal note**.
2. Write it in the box.
3. Click **Reply** (or **Add Note** for an internal note).

Under a reply that was emailed you'll see who it was emailed to, or why sending failed. Replies that came from the requester by email have a **By email** badge.

**Send a password.** Don't type a password into a reply: it would stay in the ticket and the requester's mailbox. Click **Secret Link** under the box instead, type the password (or **Generate a Password**), choose how many views and how long, and click **Insert Link**. A one-time link goes into your reply where the cursor is. See [Secret links](secret-links.md).

**Use a canned response.** If your team has saved responses, **Insert a response** above the box lists them. Choosing one adds its text to the box (after anything you've already written) and switches to its kind of note. Names, the ticket's reference and similar details are filled in for you. Edit it before you send it if you need to.

### Change the status

1. In the side panel, under **Status**, choose the new status. Only the statuses the ticket can move to next are offered.
2. If you're resolving it, describe how under **Resolution**. A ticket can't be resolved without a resolution note.
3. Click **Change Status**.

While a ticket is **Waiting on Client** or **Waiting on Third Party**, its resolution deadline is paused. Resolving it stops the clock, and reopening it starts the clock again.

### Change the assignee, queue, requester or priority

Under **Properties** in the side panel, change the **Assignee**, **Queue**, **Requester**, **Impact**, **Urgency** or **Priority**, then click **Save**.

**Priority** is **From impact and urgency** unless you choose one yourself. A priority you choose stays, even if impact or urgency change later; choose **From impact and urgency** again to go back. Changing the priority changes the SLA deadlines to that priority's.

### Edit the title or description

Click the pencil next to the title in the top bar, change the **Title** or **Description**, and click **Save**.

If someone else changed the ticket while you had it open, Huxley won't overwrite their change. Reload the page and make your change again.

### Log time

Under **Time** in the side panel:

1. Type the time spent, such as `45m` or `1h 30m`.
2. Check the day, and choose the **work type** (for example *Remote support* or *Onsite*).
3. Optionally say what was done, and untick **Billable** if the time shouldn't be billed.
4. Click **Log Time**.

To time yourself instead, click **Timer** before you start. When you stop it, the time spent is filled in (in whole minutes, rounded up) for you to log. The timer is kept in your browser, so it survives a reload, but not a switch to another browser.

The card lists each entry and the total. If the client has an [agreement](agreements.md), each entry shows how the agreement treats it, for example whether it's covered or billable. You can delete your own entries with the **×** next to them.

**Time that isn't on a ticket.** **Home → My Time** shows your week, day by day, with your total and how much is billable. Log admin, meetings, training or travel there with **Log Time**, or use **Start Timer**. Under **Suggested From Your Tickets** you'll find time drafted for tickets you resolved without logging any (see [Auto-documentation](#auto-documentation)): check the minutes, choose a work type and click **Log It**, or **Dismiss** it.

Submitting your week for approval happens on **Timesheets**; see [Workforce](workforce.md).

### Book an appointment

An appointment books someone for a ticket at a set time: an onsite visit, or a remote session the requester needs to attend.

1. Under **Appointments** in the side panel, choose who.
2. Set the day, the start time and how long (for example `1h`). Add notes if you like.
3. Click **Book**.

A booking can last up to 24 hours, and nobody can be booked twice at the same time, even for different clients. The error says they have another ticket appointment then, but not which ticket (it may be one you can't see), unless it's on this ticket. Nor can someone be booked over one of their [sales meetings](sales.md#meetings-in-calendars): the error says they're in a sales meeting, but not what it's about. Click the **×** next to an appointment to cancel it. Appointments show on the [dispatch board](#use-the-dispatch-board).

### Link related tickets

Under **Linked Tickets** in the side panel:

1. Type the other ticket's reference, such as `T-1042`.
2. Choose how they're linked:
   - **Related:** about the same thing, even at different clients.
   - **Parent** or **Child:** for example, an outage (the parent) and the tickets it caused (its children). A ticket has at most one parent.
   - **Problem (its cause)** or **Incident (caused by this)**: links an incident to the problem behind it. See [Changes and problems](changes.md).
3. Click **Link**.

The link shows on both tickets, and either side can remove it with the **×**.

### Relate a ticket to a project

When a support ticket comes in about a project that's under way (a printer that stopped working after the office move, say), relate it to the project. Under **Project** in the side panel:

1. Type part of the project's name.
2. Pick it from the list. Only the client's own projects show, and only those not completed or cancelled.

The project's name links to the project, and the ticket shows under **Related Tickets** on the project's page. Pick another project to change it, or click the **×** to remove it. A ticket is related to one project at most.

You need to be able to change tickets and to see projects at the client, with the Projects module on. Without project access the **Project** section doesn't show. Project tasks don't have it either: they're in their project already.

To see every ticket related to a project, filter the Tickets list by **Project**, or click **Open in Tickets** under the project's **Related Tickets**. Reports and dashboards can group and filter tickets by `project` too (see [analytics](analytics.md)).

Workflows can set it too: `project_id` on [`core.ticket.create` and `core.ticket.update`](workflows.md), and `core.ticket.find` finds a project's related tickets. Ticket events carry `projectId`.

### Merge a duplicate

When the same request arrives twice, merge the duplicate into the ticket you're keeping:

1. Open the duplicate and choose **Actions → Merge** in the top bar.
2. Under **Merge into**, type the reference of the ticket to keep. It must be for the same client.
3. Click **Merge**.

The duplicate's notes, attachments and emails move to the other ticket, and the duplicate is closed with a note saying where it went. If the requester replies to the duplicate's emails, the reply goes to the ticket it was merged into.

### Run an Action

The **Actions** card lists the tasks your team has automated for tickets, such as *Reset MFA*. Click one, fill in its form, and it runs a workflow for the ticket's client and requester. The ticket's history records which Action was run. See [Forms](forms.md#actions).

### Download a ticket as a PDF

Choose **Actions → Download PDF** in the top bar. Anyone who can view the ticket can download it. The PDF holds the ticket's details and its public conversation, with your brand at the top. Your administrators can change how it looks; see [Reports](reports.md#record-pdfs).

### Ask the assistant

**Ask the Assistant** opens the [assistant](assistant.md) with this ticket as its subject, so you can ask it to summarize the ticket, suggest a next step or draft a reply. You need permission to use AI (`ai:use`).

## Change many tickets at once

On **Desk → Tickets**:

1. Tick the tickets you want to change, or tick the box in the header to select all of them on the page.
2. In the bar that appears, choose what to change: the assignee (**Me**, someone, a team, or **Nobody**), the priority, the queue or the status. Leave the others at "keep".
3. Click **Apply**.

Each ticket is changed on its own. If some can't be changed (for example, a ticket that can't move to that status), Huxley tells you how many, and changes the rest.

## Support tiers and escalation

Your MSP may organise support in **tiers**, for example:

- **Tier 1:** the helpdesk, who take every ticket first.
- **Tier 2:** engineers, for what Tier 1 can't fix.
- **Tier 3:** specialists and vendors.

Each tier has a queue, a team, or both. **Escalating** a ticket moves it up one tier: into that tier's queue, to that tier's team, with nobody assigned until someone there picks it up.

**Which tier a ticket is at.** The **Tier** line under **Details** in the side panel shows it. A ticket is at the tier it was last escalated to. If it was never escalated, it's at the tier its queue belongs to, or at none. Moving a ticket to another queue by hand resets this, so it follows its new queue.

### Escalate a ticket

If you're allowed to escalate (`ticket:escalate`), you'll see **Escalate** in the ticket's **Actions** menu, even if you can't otherwise edit the ticket:

1. Choose **Actions → Escalate**.
2. Under **Reason**, say what's been tried and why the ticket needs the next tier.
3. Click **Escalate**.

The ticket moves to the next tier's queue and team, nobody is assigned, and your reason goes on its history. A ticket at no tier escalates to the second tier. **Escalate** isn't in the menu for a ticket at the top tier, for closed tickets, or when no tiers are set up.

### Ask for escalation

If you work tickets but can't escalate them yourself, you'll see **Request Escalation** in the **Actions** menu instead:

1. Choose **Actions → Request Escalation**.
2. Under **Reason**, say what's been tried and why it needs the next tier.
3. Click **Request Escalation**.

The request shows in a banner at the top of the ticket, and the people who can approve it get a notification. You'll be notified when it's approved or declined. Only one request can wait on a ticket at a time. To take yours back, click **Withdraw** on the banner.

### Approve or decline a request

Requests reach the people who can escalate who are in the next tier's team or queue. If none of them can, the request goes to everyone who can escalate at your MSP (the provider that owns the ticket's client, or the MSP itself for its own tickets). People who can escalate everywhere only because of a role given above your MSP aren't told. To see every request waiting, open the **Escalation Requests** view on **Desk → Tickets**.

1. Open the ticket. The banner at the top says who asked, and when.
2. Click **Approve** to escalate the ticket now, or click **Decline**, write a **Note** (for example, what to try first) and click **Decline**.

Whoever asked is notified either way. Escalating a ticket directly also approves a request waiting on it.

These notifications come from the built-in **Service desk escalations** pack, which Huxley installs at the top organization when the service desk is turned on (see [Packs](packs.md#built-in-packs)). Its **Tell people about escalation requests** workflow is yours to open, copy or change, for example to also post requests to a chat channel. Approving and declining stay on the ticket. If the pack has been taken away (its workflow archived or its trigger switched off), the **Tickets** page says **Service desk escalations isn't set up**, and people who can install packs click **Install** there to put it back.

<Video title="Escalating a ticket" summary="45–60s: a technician opens a ticket, clicks Request Escalation and gives a reason; the banner appears; a service desk lead opens the Escalation Requests view, opens the ticket and clicks Approve; the Tier line under Details changes to Tier 2 and the ticket is unassigned in the Tier 2 queue" />

Nothing escalates on its own. Your administrators can build a [workflow](workflows.md) that escalates tickets, for example when an SLA is missed; see [Escalating from workflows](#escalating-from-workflows).

## Customise the ticket page layout

You can arrange the ticket page to suit the way you work. Your layout applies to every ticket and follows you to any device you sign in on. It doesn't change anyone else's.

**Collapse a section.** Click a heading in the side panel, such as **Appointments**, to fold it away. Click it again to open it. Huxley remembers which sections you've collapsed.

**Hide the side panel.** The button at the far right of the top bar hides or shows the whole side panel. This choice is kept in your browser.

**Rearrange the page:**

1. Click **Customize Layout** (the layout button next to the side panel button in the top bar).
2. The dialog has two lists, **Main Column** and **Side Panel**. To move a section, drag it, or use its **Move Up** and **Move Down** arrows.
3. To hide a section you never use, click its **Hide** button. It moves to the **Hidden** list; click its add button there to bring it back.
4. Click **Done**. Your changes are saved as you make them.

Some sections can't move or be hidden: the **Description** always comes first, and the **Conversation** is always shown, marked **Always shown**. The other cards can go above or below it. Sections that only some tickets have, such as **SLA**, **Problem** or **Change**, still only appear on those tickets wherever you put them; the dialog says which tickets each one appears on.

**Start again.** In **Customize Layout**, click **Reset to Default** to put every section back where it started, show any you hid, and expand any you collapsed.

<Screenshot alt="The Customize Layout dialog: the Main Column list with Conversation marked Always shown and the Insight card being dragged above it, the Side Panel list with Move Up, Move Down and Hide buttons, a Hidden list with Appointments in it, and the Reset to Default and Done buttons" />

## Use the dispatch board

**Desk → Dispatch** shows who's booked, away or off for the week, one row per person.

- Each day shows the person's appointments (click one to open its ticket), their [sales meetings](sales.md#meetings-in-calendars) (click one to open its deal or lead), and, with the [Workforce](workforce.md) module, their working hours ("Off" on days they don't work) and their time off.
- People appear once they're members of a queue, are booked on a ticket, or have a sales meeting that week (with the **Sales** module, so salespeople get a row without a queue). Choose a **Queue** to see only its members.
- Use the arrows to move between weeks.

You see appointments on tickets you can see. Titles from people's calendars show only to the person themselves and to dispatchers (who can work tickets); everyone else sees the time as busy.

<Screenshot alt="Desk → Dispatch: a week with one row per technician, appointment blocks linking to tickets, a day marked Off, a day of time off, and the Queue filter and week arrows at the top" />

### Who should take it

On an open ticket, the **Who Should Take It** section suggests the three people best placed to take it, each with a score out of 100, the reasons for it and any cautions. Click **Assign** next to someone to give them the ticket.

The score adds up:

| What's weighed | Points |
|---|---|
| Skills: how well they meet what the ticket needs | 40 |
| Available now | 20 |
| A lighter load than the others | 15 |
| Tickets they've resolved in this queue in the last 90 days | 15 |
| Tickets they've worked for this client in the last 180 days | 10 |

- The skills needed are the ticket's own, its queue's and its type's (see [What work requires](workforce.md#what-work-requires)). With the Workforce module, the section shows what the ticket itself requires, and **Requirements** changes it.
- Someone missing a required certification scores at most 30 and comes after everyone qualified.
- The people considered are the queue's members or, for a ticket with no queue members, everyone who can work tickets there.
- Without the [Workforce](workforce.md) module, skills and availability aren't weighed.

## Priority

Impact and urgency each run from **High** (1) to **Low** (3). Together they give the priority:

| Impact \ Urgency | High | Medium | Low |
|---|---|---|---|
| **High** | P1 · Critical | P2 · High | P3 · Medium |
| **Medium** | P2 · High | P3 · Medium | P4 · Low |
| **Low** | P3 · Medium | P4 · Low | P4 · Low |

You can choose a priority yourself instead; see [Change the assignee, queue, requester or priority](#change-the-assignee-queue-requester-or-priority).

## SLAs

Each ticket gets two deadlines from its client's **SLA Policy**, by priority:

- **First response:** your first reply to the requester meets it. This clock never pauses.
- **Resolution:** resolving the ticket meets it. This clock pauses while the ticket is **Waiting on Client** or **Waiting on Third Party**.

The **SLA** section of the side panel shows each deadline as **Due** (with how long is left), **Overdue**, **Met**, **Missed**, or **Paused while waiting**. A ticket's tab and list row show a countdown too.

Deadlines count **business hours** (usually the client's site hours, without public holidays), unless the policy runs around the clock. A ticket keeps the targets and hours it was opened under, so later changes to a policy only affect new tickets. Changing a ticket's priority switches it to that priority's targets.

The built-in **Standard** policy, which applies unless your administrators set another:

| Priority | First response | Resolution |
|---|---|---|
| P1 | 30 minutes | 4 business hours |
| P2 | 1 business hour | 8 business hours |
| P3 | 4 business hours | 24 business hours |
| P4 | 8 business hours | 40 business hours |

At 75% of a deadline, and again when it's missed, Huxley adds a line to the ticket's history. With the [notifications pack](#notifications-and-chat-alerts), the assignee is notified too.

## AI help on tickets

These features use your organization's [AI provider](ai.md) and need a built-in pack installed (see [For service desk administrators](#for-service-desk-administrators)). If you don't see them, they aren't set up.

### Ticket insights

The **Insight** card on a ticket helps whoever picks it up:

- **A summary** of at most 60 words, refreshed after each new note or reply, with the people, devices, applications and errors the ticket mentions, and a suggested **Next step**. Click **Refresh** to ask for a new one now. Only staff see summaries.
- **Similar tickets:** the tickets closest in meaning to this one, among those you can see. These need [search by meaning](#search-by-meaning) set up, but no AI call.

Knowledge articles suggested for the ticket appear in the **Knowledge** card; see [Knowledge base](knowledge.md).

### Auto-documentation

When you resolve a ticket, Huxley can draft its paperwork for you:

- **A resolution summary:** an internal note, "Resolution summary (AI draft): …", with the cause and the fix.
- **A knowledge article**, when the fix would help others. It's drafted, tagged `ai-draft`, linked to the ticket and submitted for review in the [knowledge base](knowledge.md). It's only published once a reviewer approves it.
- **Suggested time**, when you logged no time on the ticket. It waits under **Suggested From Your Tickets** on **Home → My Time** until you **Log It** or **Dismiss** it. Suggestions never count toward timesheets or billing until you log them.

### Triage

With [AI triage](#ai-triage), tickets that clients raise by email or in the portal may arrive with a queue and priority already chosen.

## For service desk administrators

Everything in this part is under **Settings**, in the **Service desk** group, unless it says otherwise. It needs permission to set up the service desk (`servicedesk:configure`), which the built-in **Owner** and **Admin** roles have.

Several service desk features run as workflows from **built-in packs**: email, dispatch, notifications, search by meaning and the AI features. To use one, go to **Settings → Packs**, install it from **Built-In Packs**, then switch on its workflows' triggers (they arrive switched off). See [Packs](packs.md).

### Set up queues

1. Go to **Settings → Service Queues** and click **New Queue**.
2. Choose which organization it **Belongs to** (usually your MSP), and give it a **Name** and **Description**. Write the description for people and for AI triage, which reads it to choose a queue.
3. Choose how new tickets are assigned under **Dispatch** (see [Dispatch](#dispatch)).
4. Tick its **Members**: the people and teams who work it.
5. Click **Create Queue**.

Use **Edit** to change a queue and **Archive** to retire it. An archived queue is no longer offered for new tickets; tickets already in it stay until they're moved. With the Workforce module, **Requirements** sets the skills (at a minimum level) and certifications the queue's work needs.

### Dispatch

A queue's **Dispatch** setting says how its new tickets are assigned:

| Setting | Who gets the ticket |
|---|---|
| **Manual** (the default) | Nobody automatically; someone picks it up. |
| **Round-robin** | Members take turns: whoever hasn't had one of the queue's tickets for longest. |
| **By load** | Whoever has the fewest open tickets, then by turn. |
| **By skills** | Whoever's skills best fit the queue's and the ticket type's requirements, then by load and turn. Needs the [Workforce](workforce.md) module; without it, this works like **By load**. |

The people considered are the queue's members and the people in its teams. With the Workforce module, dispatch also skips anyone missing a required certification, on approved time off that day, or outside their working hours. When nobody can take a ticket, it stays unassigned.

Automatic dispatch needs the built-in **Service desk dispatch** pack. Its *Dispatch tickets* workflow runs when a ticket without an assignee is created in a queue or moved to another queue. Each run's output says who was chosen, or why nobody was, and what was considered about each member.

### Set up support tiers

1. Go to **Settings → Support Tiers** and click **New Tier**.
2. Choose which organization it **Belongs to** (usually your MSP), and give it a **Name** such as "Tier 2".
3. Choose its **Queue** (where escalated tickets go) and its **Team** (who escalated tickets are assigned to). You can choose one or both. With **No queue**, an escalated ticket keeps its queue; with **No team**, it has no team.
4. Click **Add Tier**. A new tier goes on top of the others.

Tiers are listed lowest first. Use the up and down arrows to change the order, **Edit** to change a tier and **Delete** to remove one. A tier's queue must belong to the tier's organization or an organization above it: for tiers at your MSP, one of your MSP's queues (or, if your MSP sits under another provider, one of theirs). A client's tiers can use the client's queues or your MSP's.

Tickets use the tiers of the nearest organization at or above their own that has any, so tiers set up at your MSP apply to all your clients.

**Who can escalate.** Give permission to escalate (`ticket:escalate`) to whoever should escalate tickets and approve requests, for example a "Service desk lead" role (see [Users and access](accounts.md)). Owners and administrators have it already. Everyone else who works tickets gets **Request Escalation**.

### Set up SLA policies

1. Go to **Settings → SLA Policies** and click **New Policy**.
2. Give it a **Name** and **Description**.
3. Under **Targets**, set the **First response** and **Resolution** times for each priority.
4. Choose which hours count under **Business hours**:
   - **The client's site hours** (the usual choice): the opening hours and time zone of the client's primary site. Where a site has no hours, the hours below are used.
   - **These hours:** the hours you set, in the **Time zone** you choose. With no time zone, the organization's time zone setting applies.
   - **Around the clock:** every hour of every day counts.
5. Under **Holidays**, list days the clocks don't count, one a line, a date then a name: `2026-12-25 Christmas Day`. Holidays don't apply to around-the-clock policies.
6. Tick **The default policy** if it should apply everywhere no other policy is chosen.
7. Click **Save Policy**.

**Choose a policy for a client.** Go to **Settings → Organizations**, open the organization, and under **SLA Policy** choose the **Policy** and click **Save**. A policy chosen for an organization applies to the organizations below it too. An [agreement](agreements.md#sla) can also set a client's SLA; the nearest one wins, and an agreement wins over a policy set on the same organization. Where nothing is chosen, the default policy applies.

A ticket keeps the hours and holidays it was opened under (including holidays up to two years ahead), so changes to a policy only affect new tickets.

### Work types

**Settings → Work Types** lists the kinds of work time is logged as. Click **New Work Type**, give it a **Name**, and choose:

- **Billable unless said otherwise:** whether its time starts out billable.
- **Offered on tickets:** whether technicians can choose it on a ticket. Untick it for non-ticket time such as admin or training.

Huxley starts with *Remote support*, *Onsite*, *Project work* and *Travel* for tickets, and *Admin*, *Internal meeting* and *Training* for other time. **Archive** retires a work type; time already logged keeps it.

### Canned responses

**Settings → Canned Responses** keeps replies and notes technicians use again and again: a password reset, a request for more detail, a hand-off.

1. Click **New Response**.
2. Give it a **Name**, and a **Category** such as "Accounts" to group it.
3. Under **Inserted as**, choose **Reply to the requester** or **Internal note**.
4. Write the **Text**. Use placeholders for details that change:

   | Placeholder | Becomes |
   |---|---|
   | `{{requester.first_name}}`, `{{requester.name}}` | The requester's first or full name |
   | `{{ticket.reference}}`, `{{ticket.title}}` | The ticket's reference and title |
   | `{{client.name}}` | The ticket's organization |
   | `{{me.name}}`, `{{me.first_name}}` | The technician's name |

   Any other placeholder is left as written.
5. Click **Save**.

### Ticket templates

A template sets up a common ticket, such as a new starter, a leaver or a password reset: its type, title, description, impact, urgency and queue.

1. Go to **Desk → Ticket Templates** and click **New Template**.
2. Give it a **Name**, then fill in the ticket's **Type**, **Title** (for example "New starter: ", for the technician to finish), **Description**, **Impact**, **Urgency** and **Queue**.
3. Click **Save**.

Technicians choose it under **Template** on **New Ticket**, or click **Use** next to it on **Ticket Templates**.

### Email

Mail sent to a service desk mailbox becomes new tickets and replies, and your technicians' replies are emailed back.

**Set it up:**

1. Install the **Service desk email** built-in pack at your MSP, and switch on the triggers of its three workflows: *Poll mailboxes*, *Email to ticket* and *Email replies*.
2. Go to **Settings → Mailboxes** and click **New Mailbox**.
3. Fill in the mailbox (below) and click **Add Mailbox**.
4. Send it a test email and check that a ticket appears.

<Video title="Turning email into tickets" summary="60–90s: install the Service desk email pack and switch on its triggers, add an IMAP mailbox under Settings → Mailboxes, send it an email, see the new ticket, reply on the ticket and see the reply arrive in the mail client" />

**A mailbox's settings:**

- **Belongs to**, **Name** and **Address**.
- **What it's for:** **Tickets** (each message opens or updates a ticket), **Sales email** or **Bounce reports**. A sales mailbox never opens tickets; its messages are filed on contacts and leads instead (see [Sales](sales.md#logging-email)). A bounce reports mailbox never opens tickets either; Huxley reads campaign email's bounce reports from it (see [Marketing](marketing.md#bounces)).
- **How mail arrives:**
  - **Fetched over IMAP:** give the **IMAP server**, **Port**, **Security**, **Username**, **Password** and **Folder** (the inbox if empty). The password is encrypted and never shown again; leave it empty when saving to keep it.
  - **Microsoft 365 (Microsoft Graph):** give the **Microsoft Graph connection** (empty for the one the organization uses), the **Mailbox** to read (a user or shared mailbox; empty for the address above) and the **Folder**. The connection comes from the Microsoft Graph pack (`huxley/msgraph`, from the [pack registry](packs.md#integration-packs)); its app registration needs the **Mail.ReadWrite** application permission, and **Mail.Send** to send replies.
  - **Forwarded to Huxley:** mail is posted to Huxley by your mail server's forwarding rule or a mail service's inbound webhook. The mailbox's page shows the address to post to. See [Posting email to a mailbox](#posting-email-to-a-mailbox).
- **New tickets are** of this type, **In queue** this queue.
- **When the sender isn't a contact:** **Add them as a contact** (at the company whose contacts share the sender's email domain, or else at the organization under **Otherwise, at**; personal domains such as gmail.com don't count), **Open the ticket without a requester**, or **Ignore the message**.
- **Strip quoted replies and signatures** (on by default).
- **Sending replies:** see below.

A mailbox's page shows its **Recent Email**: what arrived and what became of it. **Archive Mailbox** stops it taking mail; its email and tickets stay.

**What happens to each email:**

1. Out-of-office replies, bounces and list or bulk mail are skipped.
2. Mail loops are stopped: mail from one of Huxley's own mailboxes, or more than 20 messages from one sender to a mailbox in an hour, is skipped.
3. A reply to a ticket is found by the `[HX#1042]` token in its subject, or by the emails it answers. On an open ticket it becomes a reply from the requester; a resolved ticket reopens; a reply to a closed ticket opens a new ticket.
4. Anything else opens a new ticket: the subject (without `Re:` or `Fwd:`) becomes the title, and the text the description.
5. Attachments go on the ticket. Images shown inside the text don't.

IMAP and Microsoft Graph mailboxes are checked every minute, up to 50 messages a mailbox each time. The first time, only unread messages are fetched, not the whole history. Fetched messages are marked read. If a mailbox can't be reached (a wrong password, say), its error shows on the mailbox, and the others are still fetched.

**Replies by email.** Every **Reply** written on a ticket is emailed to the requester, from the mailbox the ticket's mail came to (or the nearest mailbox at the ticket's organization or above). The subject carries the ticket's `[HX#1042]` token and the email continues the thread, so the requester's answer comes back to the same ticket. Internal notes, resolution notes and replies that came in by email aren't sent. Failed sends are retried.

How replies are sent, in order:

- **The mailbox's own SMTP server**, if you tick **Send replies through this mailbox's own SMTP server** and give the **SMTP server**, **SMTP security** and **SMTP port** (and an **SMTP username** if it isn't the IMAP one). Replies then leave from the mailbox's own account, which its domain's SPF and DKIM usually already allow.
- **Microsoft Graph**, for a Microsoft 365 mailbox without its own SMTP server. Replies are saved in the mailbox's **Sent Items**.
- **Otherwise, Huxley's own email** (**Settings → Email**; see [Operations](operations.md#email)). That server must be allowed to send as the mailbox's address, or replies may be rejected or marked as spam.

### Notifications and chat alerts

The **Service desk notifications** built-in pack tells technicians about their tickets. Each workflow notifies the person the ticket is assigned to or, if no person has it, everyone in its team:

| Workflow | When | Notification kind |
|---|---|---|
| *Notify on assignment* | A ticket is created with an assignee, or assigned, including by dispatch. Whoever made the assignment isn't told | `ticket.assigned` |
| *Notify on requester replies* | The requester replies by email | `ticket.replied` |
| *Notify on SLA warnings and breaches* | A ticket nears or misses an SLA deadline | `ticket.sla` |

Each person chooses how they hear about each kind in their profile (see [Huxley basics](basics.md#notifications)). Escalation requests and their outcomes are always notified, without a pack.

The **Service desk chat alerts** built-in pack posts urgent (P1 and P2) new tickets, and tickets that miss an SLA deadline, to a team channel:

- *Ticket alerts in Slack* posts through the Slack integration to the channel in the organization variable `servicedesk_slack_channel` (for example `#service-desk`). The Slack app needs `chat:write` and must be in the channel.
- *Ticket alerts in Microsoft Teams* posts a card to a channel's incoming webhook. Create one with the channel's Workflows app (*Post to a channel when a webhook request is received*) and keep its URL as the organization secret `servicedesk_teams_webhook`.

Each does nothing until its variable or secret is set. Both packs' workflows are ordinary workflows, so you can change them.

### AI triage

The **AI Triage** built-in pack suggests a queue and priority for each ticket a client raises by email or in the portal, using your [AI provider](ai.md) and your queues' descriptions.

**Set it up:** install the pack, publish *Triage new tickets with AI*, and give every queue a description of what it handles.

**What it does:** it picks a queue (or none), a priority and, with the [Workforce](workforce.md) module, the skills the ticket needs, with a one-line reason. If nobody has changed the ticket yet, it applies them: the queue (only if the ticket has none), the priority, and the skills (as the ticket's own requirements, if it has none, so [Who should take it](#who-should-take-it) weighs them). Otherwise it only records its suggestion.

To only record suggestions for an organization, turn off **Apply AI triage automatically** in its **Organization Settings** (**Settings → Organizations**, then the organization).

**Check how well it works** under **Settings → AI Triage**:

- **On live tickets:** how often its suggestions matched where resolved tickets ended up, over 90 days.
- **Labeled samples:** examples with the right queue and priority. Click **Add Sample** to add one, or **Add Recently Resolved Tickets** to use tickets as your team left them.
- **Accuracy evaluation:** **Run Evaluation** runs the published workflow on every sample and shows queue and priority accuracy against the **AI triage accuracy target** (an organization setting, 80% by default), with each miss and the AI's reason. Change the prompt or model, publish, and run it again to compare.

### Search by meaning

Search by meaning finds tickets by what they're about rather than their exact words. It powers **By Meaning** on the ticket list and the similar tickets in the **Insight** card.

To set it up:

1. **pgvector in the database.** Use a PostgreSQL image with pgvector, such as `pgvector/pgvector:0.8.2-pg18`, or install the `postgresql-18-pgvector` package; Huxley installs the extension when it's available. Without it, searching by meaning says so, and nothing is embedded or spent.
2. **An embeddings provider** under **Settings → AI** (see [AI providers](ai.md#embeddings-provider)).
3. **The Service desk search by meaning pack:** install it and publish *Embed tickets*. Every 5 minutes it embeds up to 200 new and changed tickets, so a backlog takes a few runs.

A ticket's title and description (the first 8,000 characters) are embedded, and embedded again when they change, when the ticket moves organization, or when the provider's model changes. Merged tickets aren't embedded. A search is an AI call by the embeddings provider of the organization picked in the switcher: it's logged, counts toward the budget, and needs permission to use AI (`ai:use`) as well as to view tickets. You see only the nearest 20 tickets you may read.

### AI insights and auto-documentation

- [Ticket insights](#ticket-insights) need the **AI ticket insights** built-in pack, an AI provider, and for similar tickets, [search by meaning](#search-by-meaning).
- [Auto-documentation](#auto-documentation) needs the **AI auto-documentation** built-in pack and an AI provider. To have its knowledge articles follow one of your [knowledge templates](knowledge.md#templates), set the organization [variable](workflows.md#variables-and-secrets) `kb_draft_template` to the template's key: the AI then writes to the template's headings, and the draft takes its category, visibility and tags.

### Escalating from workflows

The `core.ticket.escalate` workflow step escalates a ticket just as **Escalate** does, so a workflow can escalate, for example, every P1 ticket that misses its SLA (trigger it on `ticket.sla_breached`). See [Workflows](workflows.md).

Each escalate step in a run escalates a ticket once. If the same step runs again, for example because the server restarted just after it escalated or because of a retry policy, it doesn't move the ticket up another tier: it returns the same result as the first time. A new run of the workflow escalates again.

## Technical details

### Statuses and types

Huxley's ticket types are **Incident**, **Service request**, **Problem**, **Change** and **Project task** (made by [projects](projects.md)). Every status belongs to one of five categories, which views, SLAs and reports use:

| Status | Category | Notes |
|---|---|---|
| New | `new` | Where tickets start |
| In Progress | `open` | |
| Waiting on Client | `pending` | Pauses the resolution clock |
| Waiting on Third Party | `pending` | Pauses the resolution clock |
| Resolved | `resolved` | Needs a resolution note |
| Closed | `closed` | |

A status can require a resolution note or an assignee before a ticket enters it, and a type can limit which status may follow which. Moving a ticket to a resolved or closed status records when it was resolved; closing it records when it was closed; reopening clears both.

**Numbers.** Tickets are numbered from one sequence across the instance, with the organization's **Ticket prefix** (**Settings → Organizations**, then the organization, under **Organization Settings**; `T` by default), for example `ACME-1042`. A ticket keeps its number if the prefix changes later.

**Editing.** Edits send back the `version` they read. If the ticket changed in between, the edit is refused with `409` rather than overwriting the other change.

**Records.** Tickets take attachments, custom fields and tags, like organizations and contacts.

### Events

Ticket changes emit events that [workflows](workflows.md) can be triggered by:

- `ticket.created`, `ticket.updated`, `ticket.status_changed`, `ticket.assigned`, `ticket.note_added`
- `ticket.sla_warning` and `ticket.sla_breached`, with `clock` set to `response` or `resolution`
- `ticket.escalated`, `ticket.escalation_requested`, and `ticket.escalation_closed` (`closed` says `declined` or `withdrawn`). `ticket.escalation_requested` has `requestedById`, `requestedByName` and `approverIds` (who should hear of it: the approvers closest to the next tier, as above). Once a request is decided, `ticket.escalated` and `ticket.escalation_closed` have `requestedById` and `decidedByName`. The reason, tier and note are under `change`.
- `ticket.insight_requested` (from **Refresh** on the Insight card)
- `email.received` in a mailbox's organization, for each email kept

Ticket events carry `actorId` (who made the change; none for the system or a requester), the assignee's `assigneeUserId` and `assigneeTeamId`, and the `projectId` of the project it's related to (if any).

### In workflows

The `core.ticket.*` steps create, get, find and update tickets, add notes, dispatch (`core.ticket.dispatch`), escalate (`core.ticket.escalate`), turn email into tickets (`core.ticket.from_email`) and email replies (`core.ticket.email_reply`). `core.dispatch.recommend` gives the [Who should take it](#who-should-take-it) list. Like the other record steps, they work in the run's organization and those below it, and refuse to write values derived from secrets.

### Posting email to a mailbox

A forwarding mailbox takes each message as raw MIME:

```sh
curl -X POST https://huxley.example.com/api/v1/mailboxes/<id>/messages \
  -H "Authorization: Bearer $HUXLEY_TOKEN" -H "Content-Type: message/rfc822" \
  --data-binary @message.eml
```

Posting needs permission to post email to mailboxes (`mailbox:ingest`); give it to a [service account](accounts.md) used only for this. Each message is kept once, by its `Message-ID`: the raw message in object storage, and what Huxley needs in the database.

### Permissions

| Permission | Allows | Built-in roles |
|---|---|---|
| `ticket:read` | Seeing tickets, their notes and activity | Technician, Read-only |
| `ticket:write` | Creating and working tickets: editing, notes, status, assignment, time, appointments, asking for escalation | Technician |
| `ticket:escalate` | Escalating tickets, and approving or declining escalation requests | Owner, Admin |
| `servicedesk:configure` | Setting up queues, support tiers, SLA policies, work types, canned responses, templates, mailboxes and AI triage; sharing ticket views (instance-wide) | Owner, Admin |
| `mailbox:ingest` | Posting email to mailboxes (instance-wide) | Owner, Admin |

### API

See the [API reference](https://docs.usehuxley.io/api/reference/) for request and response details.

| Method and path | What it does |
|---|---|
| `GET /api/v1/tickets` | List tickets. Filter with `orgId`, `queueId`, `assignee` (a person's id, `me` or `none`), `state` (`open`, the default, or `resolved`, `closed` or `all`), `priority` (e.g. `p1,p2`), `escalation=requested` and `search` (title or number) |
| `POST /api/v1/tickets` | Create a ticket |
| `GET`, `PATCH /api/v1/tickets/{id}` | Read or edit a ticket. A field you leave out is unchanged; `null` clears the queue, requester or assignee |
| `POST /api/v1/tickets/bulk` | Change up to 100 tickets: `ids`, `changes` (`priority`, `queueId`, `assigneeUserId`, `assigneeTeamId`) and `status`. Reports each ticket |
| `POST /api/v1/tickets/{id}/status` | Change the status, with a `resolution` where needed |
| `GET`, `POST /api/v1/tickets/{id}/notes` | Read or add notes (`public`, `internal` or `resolution`) |
| `GET /api/v1/tickets/{id}/activity` | Read the timeline |
| `POST /api/v1/tickets/{id}/presence` | Say you're on the ticket (`typing`, or `leaving`); returns who else is there |
| `GET /api/v1/tickets/{id}/pdf` | The ticket as a PDF |
| `GET`, `POST /api/v1/tickets/{id}/links`, `DELETE /api/v1/tickets/{id}/links/{otherId}` | Read, add (by `otherId` or `reference`) and remove links |
| `POST /api/v1/tickets/{id}/merge` | Merge into another ticket (`intoId`, or `into`, a reference) |
| `GET /api/v1/tickets/{id}/responses` | Canned responses filled in for a ticket and you |
| `GET`, `POST /api/v1/canned-responses`, `PUT`, `DELETE /api/v1/canned-responses/{id}` | Manage canned responses |
| `GET`, `POST /api/v1/ticket-views`, `PUT`, `DELETE /api/v1/ticket-views/{id}` | Your saved views and the shared ones |
| `GET`, `POST /api/v1/ticket-templates`, `PUT`, `DELETE /api/v1/ticket-templates/{id}` | Manage ticket templates |
| `GET`, `POST /api/v1/tickets/{id}/time` | A ticket's time; log yours |
| `GET /api/v1/time-entries?from=…&to=…`, `POST /api/v1/time-entries` | Your time over up to 62 days; log non-ticket time |
| `PUT`, `DELETE /api/v1/time-entries/{id}` | Change or delete your entry |
| `GET /api/v1/time-suggestions`, `POST …/{id}/accept`, `POST …/{id}/dismiss` | Your suggested time; log it (`workTypeId`, `minutes`, `notes`) or dismiss it |
| `GET`, `POST /api/v1/work-types`, `PUT`, `DELETE /api/v1/work-types/{id}` | Manage work types |
| `GET`, `POST /api/v1/tickets/{id}/appointments`, `PUT`, `DELETE /api/v1/appointments/{id}` | A ticket's appointments; book, move and cancel |
| `GET /api/v1/dispatch/board?from=…&days=…&queueId=…` | The dispatch board |
| `GET /api/v1/tickets/{id}/recommendations?limit=…` | Who should take it |
| `GET /api/v1/my-work` | My Work |
| `GET`, `POST /api/v1/queues`, `GET`, `PUT`, `DELETE /api/v1/queues/{id}` | Manage queues, including `dispatch` (`manual`, `round_robin`, `load` or `skills`) |
| `GET /api/v1/servicedesk/types` | Ticket types, their statuses and allowed changes |
| `GET /api/v1/servicedesk/priority-matrix` | The priority table |
| `GET`, `POST /api/v1/servicedesk/sla-policies`, `PUT`, `DELETE /api/v1/servicedesk/sla-policies/{id}` | Manage SLA policies |
| `GET`, `PUT /api/v1/orgs/{id}/sla` | An organization's SLA policy; `null` follows the one above |
| `GET`, `POST /api/v1/servicedesk/tiers`, `PUT`, `DELETE /api/v1/servicedesk/tiers/{id}`, `PUT /api/v1/servicedesk/tiers/order` | Manage support tiers and their order |
| `GET /api/v1/tickets/{id}/escalation` | A ticket's tier, the next one, the request waiting, and whether you may escalate or ask |
| `POST /api/v1/tickets/{id}/escalate` | Escalate (`reason`) |
| `POST`, `DELETE /api/v1/tickets/{id}/escalation-request` | Ask for escalation (`reason`); withdraw your request |
| `POST /api/v1/tickets/{id}/escalation-request/approve`, `…/decline` | Approve, or decline with a `note` |
| `GET`, `POST /api/v1/mailboxes`, `GET`, `PUT`, `DELETE /api/v1/mailboxes/{id}` | Manage mailboxes |
| `GET /api/v1/mailboxes/{id}/emails` | A mailbox's latest emails and what became of them |
| `POST /api/v1/mailboxes/{id}/messages` | Post a raw email (`mailbox:ingest`) |
| `GET /api/v1/search/tickets?q=…&orgId=…` | Tickets by meaning |
| `GET /api/v1/tickets/{id}/insight`, `POST …/insight/refresh`, `GET …/similar?limit=…` | A ticket's insight and similar tickets |
| `GET /api/v1/triage/options?orgId=…`, `GET`, `POST /api/v1/triage/samples`, `POST …/samples/from-tickets`, `DELETE …/samples/{id}` | AI triage options and labeled samples (`servicedesk:configure`) |
| `GET`, `POST /api/v1/triage/evaluations`, `GET …/evaluations/{id}`, `GET /api/v1/triage/agreement?orgId=…` | AI triage evaluations, and agreement on live tickets |
