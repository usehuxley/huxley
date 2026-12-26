# Dashboards and reporting data

Dashboards show your numbers on screen: open tickets by queue, billable hours this month, what's overdue. This page shows you how to read and download dashboards, build your own, share them, choose each person's Home dashboard, and put numbers on client pages. The last part describes the data behind them, for people who query it directly.

**Who this is for:** anyone who reads dashboards; team leads and managers who build them; administrators who choose Home dashboards and set up shared dashboards. For PDF reports, see [Reports](reports.md).

**Before you start:**

- To see dashboards and keep your own personal ones, you need permission to view dashboards (`dashboard:read`). Technicians and read-only users have it.
- To create, change and publish shared dashboards and library widgets, and to approve dashboards others submit, you need permission to manage dashboards (`dashboard:manage`). Owners and administrators have it.
- Every number respects your own access. A widget about invoices shows only invoices you may see, and a widget over a module that's turned off shows nothing. So two people can see different numbers on the same dashboard.

## Open a dashboard

1. Go to **Home → Reports & Dashboards**. It lists every dashboard and report you can open, with its **Kind**: **Built-In Dashboard**, **Shared Dashboard**, **Personal Dashboard** or **Report**.
2. Search, or use the **Kind** filter, to find the one you want, and click it.

<Screenshot alt="A dashboard open: the Range and Show numbers for pickers, the Refresh, Download, Email Regularly and Edit buttons at the top, and a grid of widgets below (counters, a bar chart and a table)" />

At the top of the dashboard:

- **Range**: the period the numbers cover, such as **Last 30 days**, **This month** or **Last quarter**. Some widgets, such as "open now" counters, ignore it.
- **Show numbers for**: **Everyone you can see**, or one organization (a client and the organizations below it).
- **Refresh** (the circular arrow) fetches the latest numbers.

### Built-in dashboards

Huxley comes with these dashboards. **Sales**, **Expenses** and **Finance** appear only while their module is on:

- **Service desk overview**: what's open, where it sits and what's coming in.
- **Customer satisfaction** and **Net promoter score**: how clients rate your work.
- **SLA performance**: whether first responses and resolutions met their targets.
- **Technician utilization** and **Time and utilization**: hours logged, and how much is billable.
- **Client overview**: tickets, time and assets across your clients.
- **Sales**: the open pipeline, weighted and by stage, and what was won.
- **Expenses**: what was spent, what's billable and what's to be paid back, by person, category, client and project.
- **Finance**: what was billed, what's owed and overdue, and billable time billed or not.

To change a built-in dashboard for yourself, click **Copy to Change It** to make a personal copy.

#### Customize a built-in dashboard for an organization

If you manage dashboards (`dashboard:manage`) at a provider or client, you can change a built-in dashboard for that organization and the organizations below it, without changing it for anyone else:

1. Open the built-in dashboard and click **Customize for an Organization**.
2. Pick the **Organization** and click **Customize**. Huxley copies the version that organization sees now and opens it in the dashboard designer.
3. Change it, then click **Save Draft** and **Publish v…**.

From then on, everyone at that organization and below sees its version instead of the built-in, unless an organization below has its own. That includes links, the **Email Regularly** schedules and workflows that send the dashboard. Its page says whose version it is, and the built-in's page lists the organizations with their own version. In **Engine → Dashboards**, each one shows **Customized for** and the organization's name.

When Huxley ships a newer version of a built-in dashboard, it updates the built-in but not your organization's version. Your version then shows **A newer built-in version is available**. To take the newer version, or to go back to the built-in for any reason, open your version, click **Edit**, and choose **Reset to Built-In** from the menu. Your organization's version is removed and the organizations it covered see the version above them again.

Your organization's version isn't exported in packs or Git sync. To share it, click **Copy** to make a dashboard of its own.

At the top organization there's no separate version: people who manage dashboards there edit the built-in itself, for everyone who has no version of their own.

## Download and email

**Download** a dashboard as it looks now, for the range and organization you picked:

1. Open the dashboard and click **Download**.
2. Pick **PDF**, **Excel (XLSX)** or **CSV**.

The PDF shows the grid as on screen, on landscape pages (A4, or Letter where your browser's locale uses it). The Excel workbook has a sheet per widget, and the CSV holds each widget's numbers as a table.

**Email Regularly** sends a shared or built-in dashboard by email on a schedule. You need permission to create workflows (`workflow:write`).

1. Open the dashboard and click **Email Regularly**.
2. Choose **How often** (**Every day**, **Every Monday** or **On the 1st of the month**), the hour **At**, the format **As**, and who it goes **To**: **Me**, **Administrators** or a team.
3. Click **Schedule**.

Huxley creates a workflow with a schedule that sends the dashboard. Follow **see or change it** to change or pause it under Workflows. Recipients get the numbers of your current organization and those below it.

## Make your own dashboard

1. Go to **Engine → Dashboards** and click **New Dashboard**. Huxley creates a personal dashboard that only you see, and opens it in the **dashboard designer**.
2. Under **Add**, choose:
   - **Add From Library** to place a published widget, such as "Open tickets". Search with **Find a widget**.
   - **Add a One-Off Widget** to build a widget just for this dashboard (see [Build a widget](#build-a-widget)).
   - **Add Text** for a heading and a paragraph.
3. Arrange the cells on the 12-column grid: drag a cell by its handle to move it, and by its corner to resize it. Or focus a cell and use the arrow keys (hold Shift to resize). Click a cell to change its title and contents in the side panel.
4. Under **Dashboard**, pick the **Range it opens with**.
5. Click **Save Draft** to keep your changes, then **Publish v…** (it shows the next version number) to make them the version people see, with optional **Release notes**. **View** shows the dashboard as people see it, and **Versions** shows earlier versions.

On a phone, the cells stack in reading order.

<Screenshot alt="The dashboard designer: the grid of cells in the middle with one cell selected, and the side panel showing the Add buttons (Add From Library, Add a One-Off Widget, Add Text), the Range it opens with, and Where It Shows" />

<Video title="Building a dashboard" summary="60–90s: Engine → Dashboards → New Dashboard, add two library widgets and a one-off bar chart of tickets by queue, resize and move them, save the draft, publish, then open it from Home → Reports & Dashboards" />

## Share a dashboard

A personal dashboard is yours alone. To share it with colleagues, submit it for approval:

1. Open your dashboard and click **Submit for Sharing**.
2. Tick the **Teams** and **Roles** who should see it. Leave both empty to share it with everyone who can see dashboards.
3. Optionally tick **Show it in the client portal too**, so client admins see it with their own company's numbers. Only widgets over tickets, time entries and assets can show in the portal.
4. Add a **Note for the reviewer** and click **Submit**.

What's submitted is the dashboard as it is now; later changes aren't included. While it waits, a banner says **Waiting for approval**, and **Withdraw** takes it back. If it's sent back, you see the reviewer's comment on the dashboard: change it and submit again.

### Review a submitted dashboard

If you manage dashboards, submissions waiting for you appear under **Waiting for Your Approval** at the top of **Engine → Dashboards**.

1. Click the dashboard's name. The review page shows it as submitted, with your own numbers.
2. Click **Approve and Publish** to share it with the chosen audience, or write a **Comment** and click **Send Back**. A comment is required to send it back.

You can't decide your own submission: someone else has to.

If you manage dashboards yourself, you can skip the review: in the designer, under **Where It Shows**, click **Share With Its Organization**.

## Widgets

A **widget** is one question and how to show its answer: a number, a table, bars, a line, an area, a donut, or your own drawing. **Library widgets** live in **Engine → Widgets** and can be placed on any dashboard; change a library widget and every dashboard using it changes too. A widget at an organization can be placed by the organizations below it.

### Build a widget

1. Go to **Engine → Widgets** and click **New Widget**, or click **Add a One-Off Widget** in the dashboard designer.
2. In the **Data** panel:
   - **Source**: what you're counting, such as tickets, time entries or invoices.
   - **Measures**: **How many**, **Total of**, **Average of**, **Lowest or earliest** or **Highest or latest**, and of which field.
   - **Grouped By**: up to two groupings, such as queue, or created date per **Day**, **Week**, **Month**, **Quarter** or **Year**.
   - **Only Where**: conditions, such as "billable is true".
   - **Order and Rows**: the order (**Biggest first** or **Smallest first**) and **Rows at most**.
   - Tick **Ignore the page's range** for numbers that should always be "now", such as open tickets.
3. In the **Visual** panel:
   - **Show As**: **Number**, **Bars**, **Line**, **Area**, **Donut**, **Table** or **Code**. It must suit the data: a number is one measure and no grouping; a donut is one measure by one grouping; bars, lines and areas take one or two groupings.
   - **Colors**, and **Numbers** (decimal places; **Money** with a currency; **Percent**).
   - **Colors by Value**: thresholds that colour a number once it reaches them, for example red above 10.
   - **Size When Placed**: its width in **Columns (of 12)** and its height in **Rows**.
   - **May show in the client portal** (tickets, time entries and assets only).
4. The preview shows the widget live at its placed size. Pick a **Range** and **Numbers for** above it to try it with other data.
5. Save the draft and publish it.

**Code** shows the widget as YAML (`kind: Widget`), as packs and Git sync write it. Changing it there changes the draft.

<Screenshot alt="The widget designer: the live preview of a bar chart of open tickets by queue, beside the Data panel showing Source tickets, Measure How many, Grouped By queue" />

### Code visuals

For a chart Huxley doesn't have, choose **Code** under **Show As** and write a minijinja template that draws one `<svg>`. It sees the answer as `rows` (each a map by column key, such as `r.count`, `r.client`), `columns` (`key`, `label`, `kind`), `maxima` (each numeric column's largest value), `colors`, `title`, `range`, `width` (400) and `height` (240), and the `number`, `money`, `percent` and `date` filters.

```jinja
<svg viewBox="0 0 {{ width }} {{ height }}">
  {% for r in rows %}
    {% set w = r.count / maxima.count * (width - 120) %}
    <text x="110" y="{{ loop.index * 24 }}" font-size="12" text-anchor="end">{{ r.client }}</text>
    <rect x="116" y="{{ loop.index * 24 - 12 }}" width="{{ w }}" height="16" rx="3" fill="{{ colors[0] }}"/>
  {% endfor %}
</svg>
```

It's drawn on the server and cleaned: only shapes, paths, text and groups survive (`svg`, `g`, `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon`, `path`, `text`, `tspan`, `title`), with their geometry, colours, strokes, transforms and text placement. Scripts, links, images, styles, `url(…)` references and event handlers are refused, and the designer says what and where. Pages show the drawing as an image; downloads and emails show the query's rows.

### Panels

Besides widgets and text, a dashboard can hold **panels**: live parts of a page that show each person's own work rather than numbers from a query. In the designer, click **Add a Panel**:

| Panel | Shows | Who sees it |
|---|---|---|
| **Work Summary** | Four counters: tickets that need you, assigned to you, unassigned in your queues and teams, and approvals waiting on you | People who work tickets |
| **Needs You Now** | Your open tickets, the ones that need you first | People who work tickets |
| **Waiting on Your Approval** | Workflow approvals waiting on you | Everyone |
| **Runs You Started** | Your recent workflow runs | People who can see workflows |
| **Get Started** | Where to go first | People who don't work tickets |
| **Links** | The [links](links.md) meant for your teams | People who can see links |

A panel someone can't use isn't shown to them, and the cells below it move up into the space. The list panels (**Needs You Now**, **Waiting on Your Approval**, **Runs You Started** and **Links**) also shrink to fit what they hold, never taller than you made them, and the cells below move up. A dashboard can hold up to 40 widget and text cells plus up to 12 panels. Panels show on staff pages only: not in the client portal, on client pages, or in downloads and emailed dashboards.

### Home dashboards

The Home page keeps its greeting, and below it shows a **Home dashboard**. Administrators who manage dashboards choose which one, for everyone at an organization (and the organizations below it), for a role, for a team, or for one person.

To set one, either:

- Open the dashboard and click **Set as Home for…**. Pick the organization, then who it's for: **Everyone (the organization's default)**, **A role**, **A team** or **A person**. The dialog lists who the dashboard is already Home for, with **Remove**.
- Or go to **Settings → Home Dashboards**, pick the organization, and click **Set a Home Dashboard**. The table lists what's set at the organization and above it.

What a person sees is the first that applies, in this order:

1. The one they chose themselves, if choosing is allowed for them (see below).
2. Their own (**A person**).
3. One of their teams'.
4. One of their roles' (held directly or through a team).
5. Their organization's default.
6. The built-in **Home** dashboard.

Each kind is looked up from the person's organization upward: the deepest organization above every one where they hold a role. For someone in several teams (or with several roles) that each have one, the one set nearest their organization wins; at the same organization, the lowest **Priority** (0 to 1000) wins, then the one set first. Setting another dashboard for the same person, team, role or organization replaces the one there.

Only shared dashboards of the organization or above it can be a Home dashboard (share a personal one first). A built-in dashboard shows each person their organization's version of it, if it has one. To change the built-in Home dashboard itself, open it (**Reports & Dashboards → Home**) and edit it at the top organization, or click **Customize for an Organization**. Deleting a dashboard removes it as anyone's Home dashboard.

**Letting people choose their own.** In **Settings → Home Dashboards**, under **Choosing Their Own**, set **People May Choose Their Own** to **Allow** for the organization (it applies below it too, unless an organization nearer the person says otherwise; **As above** uses the setting above, and with none set, people can't choose). People it applies to get **Choose My Home Dashboard** on their Home page: they pick any dashboard they can see, including their own personal ones, or **The one assigned to me** to go back. If choosing is turned off later, their choice is kept but not used.

**Who sees what.** Under **Who Sees What** in **Settings → Home Dashboards**, search for a person by name or email. It shows the dashboard their Home page shows and why: their own choice, the assignment that won (for whom, and where it's set), or the built-in. The table lists every assignment that applies to them, marked **Shown**, **Passed Over** (one before it won) or **Unavailable** (its dashboard's module is off). You need to manage dashboards at the person's organization. It names the dashboard; it doesn't show their numbers.

In the **Set a Home Dashboard** dialog, **A person** is also found by typing their name or email.

Home dashboards are this installation's settings: packs and Git sync don't carry them (the dashboards themselves travel as usual).

When the Home page became a dashboard, each organization's old Home page widgets were moved into a shared dashboard there called **Home Page**: the built-in panels with the widgets in between, set as that organization's default.

<Screenshot alt="The Home page: the greeting, then a Home dashboard with the Work Summary counters, Needs You Now, Runs You Started and two widgets" />

### Widgets on other pages

You can also place widgets on client pages and on the client portal's home page. Each layout is set at an organization by people who manage dashboards there, and applies to it and the organizations below it that haven't set their own. Saving makes it live at once; **Use the One Above** goes back to the layout of the organization above.

- **Client pages:** a **Widgets** section on each client's page, each widget limited to that client and to what the viewer may see.
- **The client portal:** a layout for the portal's home page, shown to client admins with their own company's numbers. Only library widgets marked **May show in the client portal** can be placed, plus text. Open it from **Engine → Widgets → Portal Home Widgets**, or for one organization from **Settings → Organizations**, opening the organization and clicking **Edit Portal Home Widgets** in the **Portal Home Page** card. See [Client portal](portal.md#reports).

**Engine → Widgets** also has **Home Dashboards**, which opens **Settings → Home Dashboards**.

## For administrators

### Shared and built-in dashboards

- **Shared** dashboards belong to an organization. People with `dashboard:read` there see them, or only the teams and roles a dashboard is published to. People with `dashboard:manage` change them.
- **Personal** dashboards belong to one person; `dashboard:read` is enough to keep them. They stay out of folders and projects and take no tags until shared.
- **Built-in** dashboards sit at the root organization and everyone who can see dashboards sees them. People with `dashboard:manage` at the root can **Edit** them like any shared dashboard; a changed one is marked **Changed From Built-In**, and **Reset to Built-In…** in the designer's ⋮ menu puts back what Huxley ships. They can't be deleted. When Huxley ships a new version of one, it's updated only if nobody has changed it.

On **Engine → Dashboards**, filter by **Kind** (**Built-In**, **Shared**, **Personal**) or **Project**. A shared dashboard's ⋮ menu has **Move To…**, **Tags…** and **Add to Project…** (see [Folders and tags](folders.md#tags) and [Engine projects](engine-projects.md)); the designer has a **Tags** button too. Built-in dashboards and widgets are in the **System → Dashboards** folder.

A shared dashboard can be shown in the client portal: in the designer, under **Where It Shows**, click **Show in the Client Portal** (or **Take It Out of the Portal**). Only widgets that may show in the portal can be on it. See [Client portal: Reports](portal.md#reports).

### Notifications about sharing

Submissions raise the events `dashboard.submitted`, `dashboard.published` and `dashboard.rejected` (with `name`, `submitted_by`, `comment`, `number`). `dashboard.submitted` also has `approvers`: the people who may decide it (`dashboard:manage` there, not its author), as `user:<id>` approval targets. The built-in **Dashboard publishing** pack uses them to tell administrators about submissions and authors about decisions.

To decide submissions in a workflow instead, turn on the trigger of the pack's **Approve dashboards in a workflow** workflow, which is off until you do, and turn off **Ask administrators to review a dashboard**. It asks the approvers in an approval step and applies the decision with `core.dashboard.decide`. You can add steps before it, such as a second approval for dashboards shown in the portal. While it waits, **Approve and Publish** and **Send Back** on the review page decide its approval. Whoever approves must still manage dashboards there and can't be the author.

### Limits

- A question has at most 3 groupings, 6 measures, 20 conditions and 1,000 rows (default 100).
- A question gets 5 seconds. A slower one fails with **That took too long**: narrow the range, group by less, or add a condition.
- Answers are reused for a minute, per access level and question.
- To send these queries to a read replica, set `HUXLEY_DATABASE__READ_URL` on the server.

## Technical details

Huxley's reporting data layer (ADR-041) answers questions like "open tickets by client" or "billable hours by technician this month" without SQL. Dashboards, widgets and [reports](reports.md) are built on it, and so is the API below.

### Sources

Each source is a curated view of one kind of record. You can query a source where you hold its permission and its module is on, and the numbers cover only those organizations.

| Source | What it is | Module | Permission | Fields |
|---|---|---|---|---|
| `tickets` | Service desk tickets, with their status, queue, assignee and SLA outcome. | servicedesk | `ticket:read` | `client` (text), `status` (text), `status_category` (text), `open` (bool), `priority` (text), `type` (text), `queue` (text), `assignee` (text), `team` (text), `source` (text), `project` (text, needs `project:read`), `created_at` (time), `first_response_at` (time), `resolved_at` (time), `closed_at` (time), `response_minutes` (number), `resolution_hours` (number), `response_met` (bool), `resolution_met` (bool) |
| `time_entries` | Time logged on tickets: who, for which client, what kind of work, and whether it's billable. | servicedesk | `ticket:read` | `client` (text), `technician` (text), `work_type` (text), `worked_on` (date), `hours` (number), `minutes` (number), `billable` (bool), `billed` (bool), `ticket` (text) |
| `assets` | Configuration items: devices and other assets, with their type, status and warranty. | cmdb | `asset:read` | `client` (text), `type` (text), `status` (text), `manufacturer` (text), `model` (text), `site` (text), `purchased_on` (date), `warranty_ends_on` (date), `in_warranty` (bool), `created_at` (time) |
| `runs` | Workflow runs: which workflow, how it was triggered, how it ended and how long it took. | (none) | `workflow:read` | `organization` (text), `workflow` (text), `status` (text), `trigger` (text), `created_at` (time), `finished_at` (time), `duration_seconds` (number) |
| `csat` | Surveys sent when tickets were resolved, and their answers: ratings, comments, who handled the ticket. | cx | `ticket:read` | `client` (text), `technician` (text), `queue` (text), `answered` (bool), `rating` (number), `satisfaction` (number), `channel` (text), `sent_at` (time), `responded_at` (time) |
| `nps` | Net promoter questions sent to contacts, and their answers (0 to 10). | cx | `crm:read` | `client` (text), `contact` (text), `campaign` (text), `answered` (bool), `score` (number), `category` (text), `nps` (number), `sent_at` (time), `responded_at` (time) |
| `health` | Each client's daily health score, 0 to 100. | cx | `crm:read` | `client` (text), `score` (number), `computed_on` (date) |
| `sentiment` | The tone of each judged client message, -2 (very negative) to 2 (very positive). | cx | `ticket:read` | `client` (text), `score` (number), `at` (time) |
| `opportunities` | Deals in the pipeline: stage, owner, value, forecast category, and whether they were won or lost. Its range applies to when deals closed. | sales | `sales:read` | `client` (text), `name` (text), `owner` (text), `stage` (text), `status` (text), `forecast` (text), `source` (text), `reason` (text), `won` (bool), `open` (bool), `amount` (number), `recurring` (number), `first_year` (number), `weighted` (number), `probability` (number), `close_date` (date), `closed_at` (time), `created_at` (time) |
| `quotes` | Quotes: who they're for, their status and when they were sent and answered. | sales | `sales:read` | `client` (text), `title` (text), `owner` (text), `status` (text), `accepted` (bool), `revision` (number), `sent_at` (time), `decided_at` (time), `days_to_answer` (number), `created_at` (time) |
| `sales_activities` | Tasks, calls, meetings, notes and logged emails on deals and leads. | sales | `sales:read` | `client` (text), `kind` (text), `owner` (text), `done` (bool), `direction` (text), `minutes` (number), `due_at` (time), `created_at` (time) |
| `invoices` | Invoices and credit memos: client, status, totals, what's still owed and how overdue (from the accounting system, once synced). | billing | `billing:read` | `client` (text), `number` (text), `kind` (text), `status` (text), `currency` (text), `sent` (bool), `total` (number), `owed` (number), `overdue` (bool), `paid` (bool), `aging` (text), `synced` (bool), `issued_on` (date), `due_on` (date), `created_at` (time) |
| `invoice_lines` | What was billed, line by line: time, products, recurring charges, project fees and manual lines. | billing | `billing:read` | `client` (text), `kind` (text), `product` (text), `description` (text), `status` (text), `sent` (bool), `edited` (bool), `quantity` (number), `amount` (number), `issued_on` (date) |
| `expenses` | Expenses and mileage: who spent, for which client, project and category, whether billable or paid back, and their status. | expenses | `expense:read` | `client` (text), `person` (text), `category` (text), `project` (text, needs `project:read`), `status` (text), `billable` (bool), `reimbursable` (bool), `mileage` (bool), `currency` (text), `amount` (number), `tax` (number), `billed_amount` (number), `distance` (number), `spent_on` (date) |
| `compliance_controls` | Each control in each compliance program: how far it's implemented, whose responsibility it is, and its owner. | grc | `grc:read` | `client` (text), `program` (text), `control` (text), `control_ref` (text), `status` (text), `implemented` (bool), `responsibility` (text), `owner` (text), `target_date` (date), `updated_at` (time) |
| `evidence` | Evidence kept for controls: files, notes, links and automated test results, with when they expire. | grc | `grc:read` | `client` (text), `program` (text), `control` (text), `kind` (text), `source` (text), `passed` (bool), `current` (bool), `valid_until` (date), `collected_at` (time) |
| `risks` | The risk register: each risk's inherent and residual score, treatment, status and owner. | grc | `grc:read` | `client` (text), `title` (text), `category` (text), `status` (text), `treatment` (text), `owner` (text), `inherent` (number), `current` (number), `annual_loss_high` (number), `next_review_on` (date), `created_at` (time) |
| `alignment` | Each client's advisory alignment score, 0 to 100, on each day it changed. | advisory | `advisory:read` | `client` (text), `score` (number), `day` (date) |
| `recommendations` | Advisory recommendations: priority, cost, target quarter and the client's decision. | advisory | `advisory:read` | `client` (text), `title` (text), `initiative` (text), `category` (text), `source` (text), `priority` (text), `status` (text), `target_quarter` (text), `one_time_cost` (number), `recurring_cost` (number), `currency` (text), `decided_at` (time), `created_at` (time) |

Only `tickets`, `time_entries` and `assets` can be shown in the client portal.

A field marked "needs" a second permission names another module's records: a ticket's or an expense's `project` is the project's name, so it needs `project:read` (with the projects module on). It's filled in only on rows from organizations where you hold that permission, and is empty on the others (they group as "no project"). If you hold it in none of the organizations you read the source in, the field isn't offered when building queries, and saved queries that use it (such as the Expenses dashboard's **By project** widget) show it empty.

#### Datasets

Every [dataset](datasets.md) is a source too: `dataset:<key>`, read with `dataset:read`.

- **Fields:** one per column (JSON columns aside), plus `_organization` (whose row it is) and `_synced_at` (when it was written).
- **Time:** the dataset's first date or timestamp column is its time field, else `_synced_at`.
- **Rows:** only those of the organizations where you can read datasets.
- **Which dataset:** those defined at an organization you can read datasets at, or above it. The same key at several organizations is the one nearest the top.

### Ask a question with the API

`POST /api/v1/analytics/query` with a query spec:

```json
{
  "source": "time_entries",
  "measures": [{ "fn": "sum", "field": "hours" }, { "fn": "count" }],
  "dimensions": [{ "field": "technician" }, { "field": "worked_on", "granularity": "week" }],
  "filters": [
    { "field": "billable", "op": "eq", "value": true },
    { "field": "worked_on", "op": "within", "value": "this_month" }
  ],
  "sort": [{ "by": "sum_hours", "dir": "desc" }],
  "limit": 50,
  "timezone": "Europe/Berlin"
}
```

- **Measures:** `count`; `count_distinct` (any field); `sum` and `avg` (number fields); `min` and `max` (number, date or time fields).
- **Measure keys:** `count`, `count_distinct_<field>`, `sum_<field>`, `avg_<field>`, `min_<field>`, `max_<field>`.
- **Dimensions:** group by fields. Date and time fields can be bucketed by `hour` (times only), `day`, `week`, `month`, `quarter` or `year`, in the spec's `timezone` (default UTC).
- **Filters:**
  - `eq`, `neq`, `in`, `not_in` (a list)
  - `gt`, `gte`, `lt`, `lte`, `between` (`[from, to]`), for numbers, dates and times
  - `contains` (text, any case)
  - `is_null`, `not_null`
  - `within` a named range: `today`, `yesterday`, `last_7_days`, `last_30_days`, `last_90_days`, `this_week`, `last_week`, `this_month`, `last_month`, `this_quarter`, `last_quarter`, `this_year`, `last_year`, `last_12_months`
- **`orgId`** narrows to one organization and those below it, such as one client.
- **Sort** by any column's key. By default, a time series is sorted by time, and anything else biggest first.

The answer has `columns` (key, label, kind) and `rows` (arrays in column order). `truncated` says more rows matched than the limit, and `cached` says the answer came from the last minute's results.

`GET /api/v1/analytics/sources` lists the sources you can query, with their fields and the named ranges.

### Widget API

- `/api/v1/widgets` works like report blocks: list, create (`{ orgId, key, name, description?, spec, publish? }`), get, `PATCH` (name, description), `DELETE`, `PUT …/draft`, `POST …/publish`, `…/versions`, `…/archive`, `…/restore`.
- `POST /api/v1/widgets/run` `{ spec, title?, range?, orgId? }`: the widget's `answer`, a code visual's `svg`, or a `problem`, with your own access (a source you can't read is a problem, not an error).
- Widget layouts on pages: `GET`/`PUT`/`DELETE /api/v1/widget-layouts/{company|portal}` (`?orgId=`; `PUT` takes `{ orgId, spec }`), `GET /api/v1/widget-layouts/{place}/view?orgId=…&range=…` (rendered for you), and in the portal `GET /api/portal/v1/widgets`.

### Dashboard API

- `GET`/`POST /api/v1/dashboards` (`{ orgId, shared, projectId?, dashboard: { name, description?, spec? } }`, published as version 1; `projectId` only for a shared one); `GET`/`PATCH`/`DELETE /api/v1/dashboards/{id}` (a uuid, or a built-in dashboard's key such as `service-desk` or `finance`; `PATCH` takes `name`, `description`, `portal` and `shared`).
- `PUT /api/v1/dashboards/{id}/draft` `{ revision, spec }`, `POST …/publish` `{ notes }`, `GET …/versions`, `…/versions/{version}`.
- `GET /api/v1/dashboards/{id}/view?range=…&orgId=…`: the published grid with each widget's result. `POST /api/v1/dashboards/preview` `{ orgId, spec, range?, numbersFor? }` renders a grid that isn't published.
- `GET /api/v1/dashboards/{id}/export?format=pdf|xlsx|csv&range=…&orgId=…&paper=a4|letter`: a download.
- `POST /api/v1/dashboards/{id}/copy` `{ orgId, name? }`.
- A spec is `{ range, cells: [{ id, x, y, w, h, widget | inline | text | panel, title? }] }` (ADR-134). Widgets store query specs, never SQL. A `panel` is one of `work-summary`, `needs-you`, `approvals`, `my-runs`, `get-started`, `links`; it carries no result (the page draws it).
- `GET /api/v1/home?range=…`: your Home dashboard rendered for you, with `from` (`chosen` when it's your own choice; else who it's assigned to: `user`, `team`, `role`, `org`, or none for the built-in), `canEdit`, and `choice` (`allowed`, and the `dashboardId` you chose). `PUT /api/v1/home/choice` `{ dashboardId }` chooses your own (a dashboard you can see; 403 where choosing isn't allowed), `{ dashboardId: null }` goes back to the assigned one.
- `GET /api/v1/home-dashboards/settings?orgId=…` and `PUT` `{ orgId, selfChoice: true|false|null }` (null: use the setting above): whether people there may choose their own. `GET /api/v1/home-dashboards/preview?userId=…`: which Home dashboard that person gets, `from`, and `candidates` (each assignment that applies, with `outcome` `won`, `passed-over` or `unavailable`). Both need `dashboard:manage` at the organization (for the preview, the person's).
- `GET /api/v1/home-dashboards?orgId=…` (what applies there: its own and those above, nearest first) or `?dashboardId=…`; `POST /api/v1/home-dashboards` `{ orgId, target: org|role|team|user, targetId?, dashboardId, priority? }` (replaces the one for the same target there); `DELETE /api/v1/home-dashboards/{id}`. `dashboard:manage` at the organization.
- Workflows send dashboards with the `core.report.send` step (`dashboard_id`, `range`, `format`, `paper`): see [Reports](reports.md#delivery).

Sharing (ADR-045):

- `POST /api/v1/dashboards/{id}/submit` `{ teams, roles, portal, note }`
- `GET /api/v1/dashboards/{id}/submissions` (history)
- `GET /api/v1/dashboard-submissions` (pending, for you to decide)
- `GET /api/v1/dashboard-submissions/{id}`
- `POST /api/v1/dashboard-submissions/{id}/approve|reject` `{ comment }`, and `/withdraw`
- `GET /api/v1/dashboard-audiences`: the teams and roles to pick from

See the [API reference](https://docs.usehuxley.io/api/reference/) for details.
