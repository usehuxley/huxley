# Projects

Projects are client work bigger than a ticket: a migration, an office move, a new starter programme. A project has phases, tasks, milestones and a budget in hours. Each task is a ticket, so the people doing the work see it in **My Work** and log time on it as they would on any ticket.

**Who this is for:** project managers who plan and run projects, and the technicians and engineers who work their tasks.

**Before you start:**

- The **Projects** module must be on (**Settings → Modules**). It needs **Clients and contacts** and the **Service desk**.
- To see projects you need permission to view projects (`project:read`).
- To work tasks, check off QC items and mark milestones reached, you need permission to work projects (`project:write`).
- To create projects and templates, change budgets, phases and billing, and write status reports, you need permission to manage projects (`project:manage`).

Projects live in the **Desk** space, in the **Projects** group: **Projects**, **Capacity** and **Project Templates**.

## Set up a project template

A template is the shape a project starts from. Build one for each kind of project you run often, so every project of that kind starts with the same phases, tasks and checks.

1. Go to **Desk → Project Templates** and click **New Template**.
2. Give it a **Template name** and a **Description**.
3. Add **phases**. Each has a **Phase name** and, optionally, **Budget hours**.
4. Add **tasks** to each phase. For each task you can set:
   - **Hours**: the estimate.
   - **Starts on day**: counted from the project's start (day 0 is the start).
   - **Takes days**: how long it runs.
   - **After**: a task it waits for. Until that one is done, the task shows **Waiting on another task**.
   - **Needs skill**: a skill and level the work requires, used to suggest who could take it.
   - **Client sees it**: whether the task shows in the client portal.
5. Add **milestones**: a **Milestone** name, **Days after start**, and whether the **Client sees it**.
6. Under **QC Checklist**, add the items that have to be confirmed before the work counts as done: for the project as a whole here, or for one phase in that phase. See [Check off the QC checklist](#qc-checklist).
7. Click **Save Template**.

<Screenshot alt="A project template's page: two phases with budget hours, tasks with Hours, Starts on day, Takes days and the Client sees it checkbox, a Milestones card, and the QC Checklist card" />

### Run workflows for a template's projects

The **Workflows** card on a template lists the workflows that run for projects made from it. Click **New Workflow for This Template** to draft one that runs when such a project is created, ready to fill in: send a kickoff email, create a Teams channel, or order hardware. See [Workflows](workflows.md).

## Start a project

1. Go to **Desk → Projects** and click **New Project**.
2. Choose the **Client** and give it a **Name** and **Description**.
3. Set when it **Starts** and, optionally, when it **Ends (optional)**.
4. Choose how it's **Billing**: **Time and materials**, **Fixed fee**, **Fixed fee, by milestone**, **Not to exceed**, or **Covered by an agreement**. Pick the client's **Agreement** it bills against, if any.
5. Choose a **Template**. Its tasks appear under **Who Does What**: pick who does each one.
6. Check **Budget hours**. It starts as the template's phase budgets added up.
7. Click **Create Project**.

Huxley lays the project out: phases and milestones are dated from the start, and every task becomes a ticket of the **Project task** type, assigned as you chose. Assignees see their tasks in **My Work**.

## Work on a project

Open a project from **Desk → Projects**. You can search by project or client and filter by **Client**, **Status** and **Health**.

<Screenshot alt="A project's page: the Progress and Budget cards at the top with the health badge, the List, Board, Timeline and Calendar view switcher, and tasks grouped by phase with hours used against estimates" />

### See the tasks your way

Switch between four views:

- **List:** tasks by phase, with hours used against estimates. **Edit** on a task changes its phase, estimate, dates and whether the client sees it.
- **Board:** a column each for to do, in progress, blocked and done.
- **Timeline:** each dated task as a bar from its start to its due date, milestones as diamonds, and a line for today.
- **Calendar:** a month at a time, with milestones on their due dates and tasks on the days they start and are due.

### Add a task

Under **Tasks**, fill in the **New task** line: its name, **Phase**, **Hours**, **Assignee**, **Starts** and **Due**, then click **Add Task**.

### See related tickets

**Related Tickets** lists the service tickets about this project, with their priority, status and who has them. They aren't tasks: they're support tickets someone related to the project from the ticket's **Project** section (see [Relate a ticket to a project](servicedesk.md#relate-a-ticket-to-a-project)). Time on them doesn't count against the project's budget. You see the list if you can see tickets. **Open in Tickets** shows the open ones in the Tickets list, filtered to this project, where you can narrow them further or save the filter as a view.

### Mark a milestone reached

In the **Milestones** card, tick the milestone to mark it **Reached**. **Undo** takes it back. On a project billed **Fixed fee, by milestone**, the same card sets **What each bills when reached**.

### Change the phases

The **Phases** card (for project managers) lets you **Add Phase** with an optional budget, rename a phase or change its budget, move it up or down, or remove it. Removing a phase keeps its tasks: they show under **Other tasks** until you move them with **Edit** on the task.

### Change the billing or budget

The **Billing** card sets how the project is **Billed as**, its **Fee (fixed fee or not-to-exceed cap)** and its **Expense budget**. Click **Save Billing**. See [Invoicing](billing.md) for how projects are billed.

## Budget and health

The project page shows:

- **Budget:** hours logged on its tasks against its budget, overall and by phase.
- **Progress:** tasks done out of all of them.
- **Health:** **On track**, **At risk** when the budget is being used more than 25 points faster than tasks are being finished, or **Off track** with an overdue milestone or over budget. The reasons are listed.

When logged time first reaches 50, 75, 90 and 100% of the budget, Huxley raises an event a workflow can act on, for example to email the account manager at 90%.

## Plan capacity

**Desk → Capacity** shows, for each person and week, the hours they can work against what's booked:

- **Capacity:** their working schedule, less approved time off. Without a schedule, 40 hours a week.
- **Booked:** their appointments, plus the remaining estimates of their open project tasks spread over each task's dates. Tasks without dates count as **Undated**.
- Weeks booked beyond capacity are marked **(over)**.

Filter by **Team** and page through the weeks.

On a project page, each unassigned task lists who **Could take it**: up to three people who have the skill the task needs and free hours this week. Click one to assign them.

## QC checklist

The **QC Checklist** card lists what has to be confirmed before the work is done, grouped by phase, with how many are checked. Projects made from a template start with the template's items.

**To check off an item** (you need `project:write`):

1. Find the item in the **QC Checklist** card.
2. Add a note if you want (**Note (optional)**), then click **Check Off**.

The project records who checked it and when. **Undo** clears the check.

**To change the list** (you need `project:manage`): **Add QC Item** adds one, for the project or a phase. **Edit** rewords or moves an item, and the remove button deletes it.

By default a project can't be set to **Completed** until every item is checked. To allow it for one project, clear **Require every QC item checked before the project is completed** on the checklist.

## Scope changes

When the work grows or shrinks, record a scope change so the budget and the client stay in step.

1. On the project, in **Scope Changes**, click **Draft Scope Change**.
2. Describe the **Change**, give the **Hours (+/−)** it adds (negative to remove hours), an optional **Price**, and **Why**.
3. Click **Submit** to send it for approval. Until it's decided you can **Withdraw** it.

With the built-in **Project scope approvals** pack installed at the client (or above), submitted changes go to the client's approvers in the [client portal](portal.md). When they approve, the hours are added to the project's budget. Change the pack's workflow to add an approval by your own staff first, or to approve small changes automatically.

## Status reports

Status reports tell the client, and your own team, how a project is going.

**To write one** (you need `project:manage`):

1. On the project, find **Status Reports** and **Write a report**.
2. Write what got done, what's next and anything in the way. A line in `**bold**` becomes a heading, and lines starting with `- ` become a list.
3. Tick **Share with the client** to show it in the client portal straight away, or leave it for your team.
4. Click **Save Report**.

Each report has **Share with the Client** or **Stop Sharing**, and **Delete**.

**To have them drafted for you,** install the built-in **AI project status reports** pack (it needs an [AI provider](ai.md)). Every Monday at 07:00 its *Draft weekly project status reports* workflow gathers each active project's last week: tasks done, hours, budget, milestones reached and coming up, overdue and waiting tasks, and scope changes waiting for approval. It saves a draft with a summary, highlights, risks and next steps on the project, not shared, and tells the project's manager. Change the workflow to run on another day or to email the report.

<Video title="Running a project from a template" summary="60–90s: create a project from a template and assign its tasks, switch between the List, Board and Timeline views, check off a QC item, draft and submit a scope change, then write and share a status report" />

## What the client sees

In the [client portal](portal.md), client approvers and admins see **Projects**: the company's projects marked for the portal (all but cancelled ones, by default), with their progress, the milestones and tasks marked for the client, scope changes sent to them, the latest status report shared with them, and the support tickets related to the project (client admins see all of the company's; approvers only the ones they raised). Hours used and the budget never show there.

## Technical details

### Events

Workflows can start on these events. The subject is the project, at the client company.

| Event | When | Payload |
|---|---|---|
| `project.created` | A project is created | `name`, `templateId` |
| `project.status_changed` | Its status changes | `name`, `from`, `to` |
| `project.milestone_reached` | A milestone is marked reached | `name`, `milestone`, `milestoneId`, `actorId` |
| `project.task_completed` | A task is resolved | `taskId`, `title` |
| `project.budget_threshold` | A budget threshold is reached | `name`, `threshold`, `percent`, `usedHours`, `budgetHours` |
| `project.scope_change_submitted` | A scope change is submitted | `scopeChangeId`, `projectName`, `number`, `title`, `description`, `hours`, `amount`, `currency` |
| `project.scope_change_approved`, `project.scope_change_rejected` | It's decided | `scopeChangeId`, `projectName`, `number`, `title`, `hours`, `amount`, `by`, `comment` |
| `project.status_report` | A report is saved | `reportId`, `projectName`, `health`, `clientVisible`, `author` |

Every project event also carries `projectId`, `templateId`, `managerUserId` (the project's manager, if it has one) and `link`. A template's workflows are those on a project event whose trigger filter names the template, for example `{{ event.payload.templateId == '<id>' }}`.
Workflow steps: **Create a project** (`core.project.create`, from a template if given), **Get a project** (`core.project.get`), **Update a project** (`core.project.update`), **Mark a milestone reached** (`core.project.milestone`), **Gather project status** (`core.project.status`) and **Save a status report** (`core.project.report`). See [Workflows](workflows.md).

**Budget thresholds** are 50, 75, 90 and 100% by default. Each fires once, when time logged on a task first reaches it. If the burn drops back under a threshold (time deleted, or a bigger budget), it can fire again. With the built-in **Project budget alerts** pack (installed for you when the module is turned on), the project's manager is told each time (without a manager, the people who manage projects there), and when someone else marks a milestone reached. Copy its workflow and add a trigger filter (for example `{{ event.payload.threshold >= 75 }}`) to hear about fewer. See [Packs](packs.md#built-in-packs).

**QC checks** are audited as `project.qc_checked` and `project.qc_unchecked`, and changes to the items are audited too.
