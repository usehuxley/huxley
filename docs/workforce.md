# Workforce

Workforce is where Huxley keeps track of your people: what they can do (skills), what they're certified in, when they work, when they're away, and the time they submit each week. [Dispatch](servicedesk.md#dispatch) uses it to send work to people who can do it and are there to do it.

**Who this is for:** everyone on staff (to keep your own skills, certifications, hours and time off, and to submit your timesheet), team leads (to approve time off and timesheets), and managers or HR who keep the skills and certifications lists.

**Before you start:**

- The **Workforce** module must be on (**Settings → Modules**).
- To see the **People** pages you need **see people's skills and certifications** (`workforce:read`). Technicians have it.
- Keeping the **Skills** and **Certifications** lists, verifying skills and approving time off needs **manage workforce** (`workforce:manage`).
- Submitting your own timesheet needs `timesheet:submit`; reviewing your team's needs `timesheet:approve` and being a team lead.

The pages are under **Business → Team**: **People**, **Skills**, **Certifications** and **Timesheets**. You see only the ones your permissions allow.

## Keep your own record

Your own record holds your skills, certifications, working hours and time off. To open it, click your account button at the bottom of the rail, choose **Profile and Security**, and click **Your Skills and Certifications →**. You can also find yourself on **Business → Team → People**.

<Screenshot alt="A person's record under People: the Skills card with three rated skills and a Verify button, the Certifications card with one Valid and one Expiring soon badge, the Working hours card, and the Time off card with a request Waiting for approval" />

### Rate your skills

Each skill has a level from 1 to 4:

| Level | Meaning |
|---|---|
| 1 | Learning |
| 2 | Working |
| 3 | Proficient |
| 4 | Expert |

1. On your record, under **Skills**, pick a skill in **Add a skill**.
2. Choose a **Level** and click **Add**.
3. To change a level later, pick a new one from the skill's list. It saves straight away.

Levels you set yourself are *self-assessed*. A manager can verify them (see below). If you change a verified level, it goes back to self-assessed.

### Add a certification

1. On your record, under **Certifications**, click **Add**.
2. Choose the **Certification**, and fill in **Earned**, **Expires**, **Credential ID** and **Verification link** (a link starting `https://` where someone can check it).
3. Click **Save**.

If you leave **Expires** empty, Huxley works it out from the certification's validity period. Each certification shows as **Valid**, **Expiring soon** (within 30 days) or **Expired**. When you renew one, click **Edit** next to it and change the dates; it becomes valid again. **Remove** deletes it.

With the built-in **Certification reminders** pack (installed for you when the module is turned on), you and your team leads are told 30 days before a certification expires, and again when it has. To warn earlier or later, change the **Days ahead** input's default in its **Remind people about expiring certifications** workflow (click **Start**, then **Inputs**). See [Packs](packs.md#built-in-packs).

### Set your working hours

1. On your record, under **Working Hours**, pick your **Time zone**.
2. Set your **Hours** for each weekday.
3. Click **Save Hours**. **Remove Hours** clears them.

Someone without working hours counts as available at any time.

### Request time off

1. On your record, under **Time Off**, click **Request**.
2. Fill in **From** and **To (inclusive)**, choose the **Kind** (**Vacation**, **Sick**, **Training** or **Other**) and add a **Note** if you like.
3. Click **Request**. It shows as **Waiting for approval** until a manager approves or declines it.

You can't approve your own time off. To cancel time off that hasn't ended, click **Cancel** next to it.

## Submit your timesheet {#timesheets}

A **timesheet** is your logged time for one period, weekly from Monday unless your administrator changed it. You log time on tickets and in **Home → My Time** (see [Service desk](servicedesk.md)); the timesheet collects it for your lead to approve.

1. Go to **Home → My Time**. The timesheet card at the top shows each day's logged time against what your working hours expect, and entries without notes. Use the arrows to move between weeks.
2. When the period is done, add a **Note for your lead** if you like and click **Submit Timesheet**.
3. While it's submitted, you can't add, change or delete time on its days. To change something, click **Withdraw to Change It**, fix it, and submit again. If a workflow was asking for its approval, that approval is cancelled.
4. If your lead rejects it, their comment tells you what to change. Fix it and click **Resubmit**.

Approved time stays locked. A reviewer can reopen it if it needs to change.

<Screenshot alt="Home → My Time with the timesheet card at the top: seven days with logged and expected hours, two entries flagged with no notes, the Note for your lead field and the Submit Timesheet button" />

## Review timesheets

Team leads review the timesheets of the people in their teams. Someone with `workforce:manage` reviews timesheets for people nobody leads. Nobody reviews their own.

1. Go to **Business → Team → Timesheets**. **To Review** lists submitted timesheets; **Rejected** and **Approved** show the others.
2. Click a person's timesheet. You see **Days** (logged, billable and expected time per day), **Entries**, and **History**.
3. Click **Approve** to lock the time, or type a **Comment** saying what to change and click **Reject**.
4. To reopen a submitted or approved timesheet, type a **Comment** with the reason and click **Reopen**. It goes back to open and through review again.

Every step is recorded in the timesheet's history and the audit log (**Settings → Audit Log**).

<Video title="Submitting and approving a timesheet" summary="45–60s: a technician opens My Time, checks the days, submits with a note; the lead opens Business → Team → Timesheets, opens it from To Review, rejects with a comment; the technician fixes an entry and resubmits; the lead approves" />

## Approve time off

When someone asks for time off, it shows on **Business → Team → People** under **Time Off Waiting for Approval**.

1. Click **Review** next to the request. The person's record opens.
2. Under **Time Off**, click **Approve** or **Decline**.

When you book time off for someone else (open their record and click **Book** under **Time Off**), it's approved straight away.

**Who sees why.** Others' time off shows only as "Time off", with no kind or note, unless you can see reasons (`time_off_reason:read`) or manage workforce. People always see their own.

## Find who has which skills

**Business → Team → People** has three tabs:

- **People**: everyone, with how many skills and certifications they have. Badges show **Away today** and certifications **expiring soon**.
- **Skills Matrix**: a grid of people against skills, grouped by category. Each cell shows the level; a tick means a manager verified it.
- **Skill Gaps** (managers only): where your team is thin. See [Skill gaps](#skill-gaps).

Click a name to open the person's record. Managers can change anyone's record there, and click **Verify** next to someone's skill level to confirm it. Nobody can verify their own.

## Plan capacity

**Desk → Projects → Capacity** (with the **Projects** module) shows, for each person and week, the hours they're booked against the hours they can work. Capacity is their working hours, less time off and busy time in their calendar. Booked time is their appointments and sales meetings (with the **Sales** module), plus their project tasks' remaining estimates, spread over the tasks' dates. Appointments and meetings at organizations you can't see still count, as hours **elsewhere**, with no other details. Weeks over capacity show in red.

Pick a **Team** and click **Show**, or **Everyone**. The arrows move six weeks at a time. See [Projects](projects.md).

## Skill gaps {#skill-gaps}

The **Skill Gaps** tab on **Business → Team → People** (`workforce:manage`) shows where your team is thin:

- **What to Act On**: one line per finding, most serious first:
  1. work nobody is qualified for
  2. certifications expiring soon that would leave work with nobody qualified
  3. work only one person can do
  4. recent tickets worked without their requirements
  5. other certifications expiring within 60 days
- **Who Can Do the Work**: each queue and ticket type with requirements, and who meets all of them.
- **Work Done Without Its Requirements**: of the last 200 tickets resolved in 90 days, which requirements their assignees didn't meet.
- **Certifications Expiring in 60 Days**, with the work nobody else is qualified for.

The built-in **Skill gaps** pack emails administrators this summary every Monday when there's something in it.

## For administrators

### Keep the skills list

1. Go to **Business → Team → Skills** (needs `workforce:manage`).
2. Click **New Skill**, give it a **Name**, a **Category** (for example Microsoft 365, Networking, Security) and a **Description**, and click **Save**.
3. **Edit** changes a skill. **Archive** retires it.

People then rate themselves against these skills.

### Keep the certifications list

1. Go to **Business → Team → Certifications** (needs `workforce:manage`).
2. Click **New Certification** and fill in **Vendor** (for example Microsoft), **Code** (for example AZ-104), **Name** (for example Azure Administrator), **Valid for (months)** and **Description**. Click **Save**.
3. **Edit** changes it. **Archive** retires it.

<Screenshot alt="Business → Team → Certifications with the New Certification dialog open: Vendor Microsoft, Code AZ-104, Name Azure Administrator, Valid for (months) 12" />

### Set what work requires {#what-work-requires}

A queue, a ticket type or a single ticket can require:

- **Skills at a minimum level.** These are weighed: someone at *working* level in a skill that needs *proficient* meets two-thirds of that requirement.
- **Certifications.** These are hard requirements: only people holding the certification, unexpired, get the work.

To set a queue's requirements: go to **Settings → Service Queues**, click **Requirements** on the queue, choose skills and levels under **Skills, at least at a level** and certifications under **Certifications**, and click **Save**. Set the queue's assignment to **By skills** so dispatch picks whoever fits best. For a kind of ticket, go to **Settings → Ticket Type Requirements** (in the **Service desk** group, with the Service desk module on; needs `workforce:manage`) and click **Requirements** on the type. For a single ticket, open it and click **Requirements** in its **Who Should Take It** section (needs `ticket:write` there and `workforce:read`); it shows what the ticket requires on top of its queue and type. A ticket's work needs what its queue, its type and the ticket itself require together.

When Huxley ranks people for work it puts, in order: people holding every required certification; then people who are available (not on approved time off, and within their working hours, and not busy in their calendar); then people whose skills best meet the levels. [Recommendations](servicedesk.md#who-should-take-it) use the same ranking.

### Make someone a team lead

Team leads review their team's timesheets. Go to **Settings → Teams**, open the team, and click **Make Lead** next to a member. They also need `timesheet:approve`.

### Timesheet settings and payroll

Both need `workforce:manage`. **Business → Team → Timesheets** links to them.

- **Settings → Timesheets** (in the **Workforce** group): **Periods** (**Weekly** or **Every two weeks**) and **A period starts on** (the first day of a period). Click **Save**. Whether only approved time is billed is set in **Settings → Billing** (**Bill only time on approved timesheets**), which the page links to; it applies to billing runs and [agreement usage](agreements.md) alike. See [Billing settings](billing.md#billing-settings).
- **Business → Finance → Payroll Export** (also a button on **Billing**): pick **From** and **To** and click **Download CSV**. It holds approved timesheets' time by person, day and work type, and approved time off as each scheduled day's hours (8 hours on weekdays for someone without working hours).

The built-in **Timesheet reminders** pack (`huxley/timesheet-reminders`) adds three workflows. Install it and switch on their triggers; you can change their schedules and wording like any workflow:

- **Remind people to submit their timesheets**: every weekday at 9:00, for people whose last timesheet isn't submitted or was rejected. From three days late, their team leads are told too.
- **Remind people about days logged short**: every morning, for people who logged less yesterday than their hours expect, unless they were on time off.
- **Remind people to add notes to their time**: on Fridays, with how many of this period's entries have no notes.

The built-in **Workforce approvals** pack (`huxley/workforce-approvals`) tells people about approvals. Huxley installs it when the workforce module is turned on:

- **Tell leads about submitted timesheets**: the person's team leads, or the people who manage the workforce if they have none.
- **Tell people how their timesheet went**: when it's approved, rejected or reopened, with the reviewer's note.
- **Tell managers about time off requests**: the people who manage the workforce, and the person's team leads.
- **Tell people how their time off request went**: when it's approved or declined.

Deciding stays on the **Timesheets** page and people's records. To decide in a workflow instead, for example to approve time off of a day or less automatically, or to ask in an approval step, use the `core.timesheet.decide` and `core.time_off.decide` steps. Whoever approves through an approval step must be allowed to in the app (a lead with `timesheet:approve`, or `workforce:manage`). While such a workflow waits, the app's **Approve** and **Reject** (or **Decline**) buttons decide its approval.

### Connect work calendars {#availability}

Huxley can read people's work calendars so dispatch, the dispatch board and capacity know when they're actually free. Set it up under **Settings → Calendars** (needs `workforce:manage`):

1. Choose the **Microsoft 365 connection**: a Microsoft Graph integration whose app has `Calendars.Read` (or `Calendars.ReadBasic.All`). Only free/busy is read, so private events show only as busy.
2. Tick **Keep event subjects (never private ones)** if you want subjects kept.
3. Tick **Put booked appointments in people's calendars (needs Calendars.ReadWrite)** to write appointments back. Click **Save**.
4. Under **People**, set each person's **Source**: **Microsoft 365** (read at their email, or at the **Calendar address** you set), **iCalendar feed** (paste the **Feed URL**, such as Google Calendar's secret iCal address; it's stored sealed and never shown again) or **Not synced**. Click **Save**.
5. Install the built-in **Calendar sync** pack. It reads calendars every five minutes, from a day back to 60 days ahead. Each person's last sync, or why it failed, shows on the settings page.

**What busy time changes:**

- Someone busy or out of office at a moment isn't offered for work then. Tentative and working-elsewhere time doesn't block.
- The **dispatch board** shows busy time beside appointments.
- **Capacity** subtracts busy and out-of-office hours.

**Appointments in calendars.** With write-back on, the Calendar sync pack's **Put appointments in calendars** workflow creates an event in the person's Microsoft 365 calendar when an appointment is booked (subject: the ticket reference and title; location: the client; with a link to the ticket), moves it when the appointment moves, moves it between calendars when it's reassigned, and removes it when it's cancelled. Huxley's own events aren't counted as extra busy time.

**Sales meetings in calendars.** The same pack's **Put sales meetings in calendars** workflow does the same for meetings on deals and leads: the event goes in the meeting owner's calendar, with the meeting's subject and place and a link to the deal or lead (see [Meetings in calendars](sales.md#meetings-in-calendars)). If you installed the pack before it had this workflow, update it from **Packs**.

**Conflicts.** When a sync finds busy or out-of-office time overlapping someone's upcoming appointment, it raises `calendar.conflict` once for that clash, so a workflow can tell the dispatcher.

## Permissions

| Permission | Allows | Built-in roles |
|---|---|---|
| `workforce:read` | See people's skills, certifications and availability. Must be granted at the root or at a provider; a grant at a client organization isn't enough | Technician, Read-only |
| `time_off_reason:read` | See the kind of others' time off (for example sick) and its notes. Without it, others' time off shows as private, here and on the dispatch board | Owner, Admin |
| `workforce:manage` | Keep the skills and certifications lists, verify skills, keep anyone's record, decide time off, set requirements, review timesheets of people nobody leads, **Settings → Timesheets**, **Payroll Export**, **Settings → Calendars** | Owner, Admin |
| `timesheet:submit` | See and submit your own timesheets | Technician |
| `timesheet:approve` | Review the timesheets of people in teams you lead | Owner, Admin |

Everyone can keep their own skills, certifications, hours and time off.

## Technical details

### Events

Workflows can react to these events, for example to remind someone or update a calendar:

- `certification.expiring` (once, as many days before as the workflow that looks asks: `core.workforce.expiring_certifications`, 30 in the Certification reminders pack) and `certification.expired` (once, when it lapses, checked hourly). Both carry `user_id`, `person`, `held_id`, `vendor`, `certification`, `expires_on`, `days_left` and `lead_recipients` (the person's team leads, for `core.notify`). Renewing a certification re-arms both.
- `time_off.requested`, `time_off.approved`, `time_off.declined`, `time_off.cancelled`, with `time_off_id`, `user_id`, `person`, `starts_on`, `ends_on`, `kind`, `status`, `decided_by` (a name) and `lead_recipients`.
- `timesheet.submitted`, `timesheet.approved`, `timesheet.rejected`, `timesheet.reopened`, `timesheet.withdrawn`, with `timesheet_id`, `user_id`, `person`, `period_start`, `period_end`, `status`, `total_minutes`, `note`, `by` (who acted, if a person did) and `lead_recipients`.
- `calendar.conflict`, with `ticketId`, `userId`, `appointmentStartsAt`, `appointmentEndsAt`, `busyStartsAt`, `busyEndsAt` and `busyStatus`.

Workflow steps: `core.timesheet.check` finds whom to remind about timesheets, `core.timesheet.decide` and `core.time_off.decide` decide them (with an approval step's decision, `approval: <step id>`, or the workflow's own, `decision`), and `core.workforce.insights` (with `days`) returns the skill-gap findings. See [the step reference](workflows.md).

### API

See the [API reference](https://docs.usehuxley.io/api/reference/) for request and response shapes.

| Method and path | What it does |
|---|---|
| `GET`, `POST /api/v1/workforce/skills`; `PUT`, `DELETE …/skills/{id}` | The skills list |
| `GET`, `POST /api/v1/workforce/certifications`; `PUT`, `DELETE …/certifications/{id}` | The certifications list |
| `GET /api/v1/workforce/people`, `GET …/people/{userId}`; `GET /api/v1/workforce/matrix` | People, one person's record, and the skills matrix |
| `PUT …/people/{userId}/skills/{skillId}` | Set a level, with `{ level, verified }`. A `null` level removes the skill |
| `POST …/people/{userId}/certifications`; `PUT`, `DELETE …/certifications/{heldId}` | Certifications someone holds |
| `GET`, `PUT /api/v1/workforce/requirements/{queue, ticket_type or ticket}/{id}` | What work requires. Setting a ticket's needs `ticket:write` on the ticket; a skill asked for twice counts at the higher level |
| `GET /api/v1/workforce/fit?queueId=…&ticketTypeId=…&at=…` | Who fits a kind of work at a moment, best first, with what each person is missing and why they're unavailable (`away` or `off_hours`) |
| `GET /api/v1/workforce/insights?days=…` | Skill-gap findings |
| `GET`, `PUT …/people/{userId}/schedule` | Working hours. `null` removes them |
| `POST …/people/{userId}/time-off`; `GET /api/v1/workforce/time-off` | Request or book time off; list it (by `userId` and `status`) |
| `POST /api/v1/workforce/time-off/{id}/decision`; `…/cancel` | Approve or decline (`{ approve, note }`); cancel |
| `GET`, `PUT /api/v1/workforce/calendars/settings`; `GET /api/v1/workforce/calendars`; `PUT …/calendars/people/{userId}` | Calendar settings, sync status, and each person's source |
| `GET /api/v1/timesheets/mine?date=` | Your timesheet for the period containing a day |
| `POST /api/v1/timesheets/submit` | Submit yours: `{ periodStart, note }` |
| `GET /api/v1/timesheets?status=`; `GET …/{id}` | Timesheets you review (submitted by default), and one timesheet |
| `POST …/{id}/decision`; `POST …/{id}/reopen` | Approve or reject (`{ approve, note }`); reopen or withdraw (`{ note }`) |
| `GET`, `PUT /api/v1/timesheets/settings`; `GET …/payroll.csv?from=&to=` | Settings, and the payroll export |
| `PUT /api/v1/teams/{id}/members/{userId}` with `{ lead }` | Make a member a team lead, or not |
