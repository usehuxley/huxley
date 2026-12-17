# Reporting data

The semantic data layer (ADR-041) answers questions like "open tickets by client" or "billable hours by technician this month" without SQL. Dashboards and widgets are built on it, and so is the API below.

## Sources

Each source is a curated view of one kind of record. You can query a source if you hold its permission somewhere and its module is on there. The numbers cover only those organizations.

| Source | What it is | Module | Permission | Fields |
|---|---|---|---|---|
| `tickets` | Service desk tickets, with their status, queue, assignee and SLA outcome. | servicedesk | `ticket:read` | `client` (text), `status` (text), `status_category` (text), `open` (bool), `priority` (text), `type` (text), `queue` (text), `assignee` (text), `team` (text), `source` (text), `created_at` (time), `first_response_at` (time), `resolved_at` (time), `closed_at` (time), `response_minutes` (number), `resolution_hours` (number), `response_met` (bool), `resolution_met` (bool) |
| `time_entries` | Time logged on tickets: who, for which client, what kind of work, and whether it's billable. | servicedesk | `ticket:read` | `client` (text), `technician` (text), `work_type` (text), `worked_on` (date), `hours` (number), `minutes` (number), `billable` (bool), `billed` (bool), `ticket` (text) |
| `assets` | Configuration items: devices and other assets, with their type, status and warranty. | cmdb | `asset:read` | `client` (text), `type` (text), `status` (text), `manufacturer` (text), `model` (text), `site` (text), `purchased_on` (date), `warranty_ends_on` (date), `in_warranty` (bool), `created_at` (time) |
| `runs` | Workflow runs: which workflow, how it was triggered, how it ended and how long it took. | (none) | `workflow:read` | `organization` (text), `workflow` (text), `status` (text), `trigger` (text), `created_at` (time), `finished_at` (time), `duration_seconds` (number) |
| `opportunities` | Deals in the pipeline: stage, owner, value, forecast category, and whether they were won or lost. Its range applies to when deals closed. | sales | `sales:read` | `client` (text), `name` (text), `owner` (text), `stage` (text), `status` (text), `forecast` (text), `source` (text), `reason` (text), `won` (bool), `open` (bool), `amount` (number), `recurring` (number), `first_year` (number), `weighted` (number), `probability` (number), `close_date` (date), `closed_at` (time), `created_at` (time) |
| `quotes` | Quotes: who they're for, their status and when they were sent and answered. | sales | `sales:read` | `client` (text), `title` (text), `owner` (text), `status` (text), `accepted` (bool), `revision` (number), `sent_at` (time), `decided_at` (time), `days_to_answer` (number), `created_at` (time) |
| `sales_activities` | Tasks, calls, meetings, notes and logged emails on deals and leads. | sales | `sales:read` | `client` (text), `kind` (text), `owner` (text), `done` (bool), `direction` (text), `minutes` (number), `due_at` (time), `created_at` (time) |
| `invoices` | Invoices and credit memos: client, status, totals, what's still owed and how overdue (from the accounting system, once synced). | billing | `billing:read` | `client` (text), `number` (text), `kind` (text), `status` (text), `currency` (text), `sent` (bool), `total` (number), `owed` (number), `overdue` (bool), `paid` (bool), `aging` (text), `synced` (bool), `issued_on` (date), `due_on` (date), `created_at` (time) |
| `invoice_lines` | What was billed, line by line: time, products, recurring charges, project fees and manual lines. | billing | `billing:read` | `client` (text), `kind` (text), `product` (text), `description` (text), `status` (text), `sent` (bool), `edited` (bool), `quantity` (number), `amount` (number), `issued_on` (date) |
| `expenses` | Expenses and mileage: who spent, for which client, project and category, whether billable or paid back, and their status. | expenses | `expense:read` | `client` (text), `person` (text), `category` (text), `project` (text), `status` (text), `billable` (bool), `reimbursable` (bool), `mileage` (bool), `currency` (text), `amount` (number), `tax` (number), `billed_amount` (number), `distance` (number), `spent_on` (date) |

### Datasets

Every [dataset](datasets.md) is a source too: `dataset:<key>`, read with `dataset:read`.

- **Fields:** one per column (JSON columns aside), plus `_organization` (whose row it is) and `_synced_at` (when it was written).
- **Time:** the dataset's first date or timestamp column is its time field, else `_synced_at`.
- **Rows:** only those of the organizations where you can read datasets.
- **Which dataset:** those defined at an organization you can read datasets at, or above it. The same key at several organizations is the one nearest the top.

## Asking a question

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

- **Measures:**
  - `count`
  - `count_distinct` (any field)
  - `sum` and `avg` (number fields)
  - `min` and `max` (number, date or time fields)
- **Measure keys:** `count`, `count_distinct_<field>`, `sum_<field>`, `avg_<field>`, `min_<field>`, `max_<field>`.
- **Dimensions:** group by fields. Date and time fields can be bucketed by `hour` (times only), `day`, `week`, `month`, `quarter` or `year`, in the spec's `timezone` (default UTC).
- **Filters:**
  - `eq`, `neq`, `in`, `not_in` (a list)
  - `gt`, `gte`, `lt`, `lte`, `between` (`[from, to]`), for numbers, dates and times
  - `contains` (text, any case)
  - `is_null`, `not_null`
  - `within` a named range: `today`, `yesterday`, `last_7_days`, `last_30_days`, `last_90_days`, `this_week`, `last_week`, `this_month`, `last_month`, `this_quarter`, `last_quarter`, `this_year`, `last_year`, `last_12_months`
- **`orgId`** narrows to one organization and those below it, e.g. one client.
- **Sort** by any column's key. By default, a time series is sorted by time, and anything else biggest first.

The answer has `columns` (key, label, kind) and `rows` (arrays in column order). `truncated` says more rows matched than the limit, and `cached` says the answer came from the last minute's results.

`GET /api/v1/analytics/sources` lists the sources you can query, with their fields and the named ranges.

## Limits

- At most 3 dimensions, 6 measures, 20 filters and 1,000 rows (default 100).
- A query gets 5 seconds. A slower one fails with **That took too long**: narrow the time range, group by less, or add a filter.
- Answers are reused for a minute, per access level and spec.
- Set `HUXLEY_DATABASE__READ_URL` to send these queries to a read replica.

## Widgets

A **widget** (ADR-134) is a question over these sources and how to show its answer: a number, a table, bars, a line, an area, a donut, or your own drawing. Widgets are a library (**Engine → Widgets**), like snippets and report blocks: each has a draft and published versions, folders, tags and engine projects, and a widget at an organization can be placed by the organizations below it. People with `dashboard:read` see and run them; `dashboard:manage` makes, changes and publishes them.

The **widget designer** shows the widget at the size it takes when placed, live, over a range and organization you pick, beside two panels:

- **Data:** the source (or a dataset), its measures (how many, how many different, total, average, lowest, highest), up to two groupings (by day, week, month, quarter or year for dates), conditions, the order and how many rows. **Ignore the page's range** keeps it on its own filters (for "open now" numbers).
- **Visual:** the chart (it must suit the data: a number is one measure, not grouped; a donut one measure by one grouping; bars, lines and areas one or two groupings), series colors, how numbers are written (decimal places; money with a currency; percent), **colors by value** (a number, and a table's numbers, take the color of the highest threshold they reach), its size when placed (columns of 12 and rows), and whether it **may show in the client portal** (tickets, time entries and assets only).

**Code** shows the widget as its YAML (`kind: Widget`), as packs and Git sync write it, and changing it there changes the draft.

### Code visuals

For a chart Huxley doesn't have, choose **Code** and write a minijinja template that draws one `<svg>`. It sees the answer as `rows` (each a map by column key, e.g. `r.count`, `r.client`), `columns` (`key`, `label`, `kind`), `maxima` (each numeric column's largest value), `colors`, `title`, `range`, `width` (400) and `height` (240), and the `number`, `money`, `percent` and `date` filters.

```jinja
<svg viewBox="0 0 {{ width }} {{ height }}">
  {% for r in rows %}
    {% set w = r.count / maxima.count * (width - 120) %}
    <text x="110" y="{{ loop.index * 24 }}" font-size="12" text-anchor="end">{{ r.client }}</text>
    <rect x="116" y="{{ loop.index * 24 - 12 }}" width="{{ w }}" height="16" rx="3" fill="{{ colors[0] }}"/>
  {% endfor %}
</svg>
```

It's drawn on the server and cleaned: only shapes, paths, text and groups survive (`svg`, `g`, `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon`, `path`, `text`, `tspan`, `title`), with their geometry, colors, strokes, transforms and text placement. Scripts, links, images, styles, `url(…)` references and event handlers are refused, and the designer says what and where. Pages show the drawing as an image. Its **Table** view, downloads and emails show the query's rows.

### API

- `/api/v1/widgets` like report blocks: list, create (`{ orgId, key, name, description?, spec, publish? }`), get, `PATCH` (name, description), `DELETE`, `PUT …/draft`, `POST …/publish`, `…/versions`, `…/archive`, `…/restore`.
- `POST /api/v1/widgets/run` `{ spec, title?, range?, orgId? }`: the widget's `answer`, a code visual's `svg`, or a `problem`, with your own access (a source you can't read is a problem, not an error).

## Dashboards

**Dashboards** in the staff app lay widgets out on a grid: library widgets, one-off widgets saved with the dashboard, and text. People open them from **Home → Reports & Dashboards**, which lists every dashboard they can see with the published data reports they can download as PDFs, searchable and filtered by kind. They're designed from **Engine → Dashboards**, next to Reports and Widgets. Shared dashboards are filed in folders there, carry [tags](folders.md#tags) and can be added to [engine projects](engine-projects.md) (Move To…, Tags…, Add to Project… in a row's ⋮ menu; filter by **Tags** or **Project**; the designer has a **Tags** button too); personal ones stay out of all three, and the built-in ones are in **System → Dashboards** (they can be tagged).

- **Built in:**
  - **Service desk overview**
  - **SLA performance**
  - **Technician utilization**
  - **Client overview**
  - **Time and utilization**
  - **Sales** (while the sales module is on): the open and weighted pipeline, by stage and expected close, what was won in the range, why deals were lost, and activity.
  - **Expenses** (while expenses are on): spent, to bill and to pay back, by person, category, client and project.
  - **Finance** (while invoicing is on):
    - billed in the range, per month, by kind of line and by client;
    - what's still owed and overdue now, by age;
    - billable hours, billed or not.

  They're designer dashboards at the root organization, made of built-in library widgets (`service-desk-open`, `csat-score`, …, in the widgets' **System → Dashboards** folder). Everyone who can see dashboards sees them. Those with `dashboard:manage` at the root **Edit** them like any shared dashboard (drafts, versions); a changed one is marked **Changed From Built-In**, and **Reset to Built-In** (the designer's ⋮ menu, and a built-in widget's) publishes what Huxley ships as the next version. They can't be deleted. Anyone else uses **Copy to Change It** for a personal copy. When Huxley ships a new version of one, it's updated only if nobody here has changed it.
  Workflows and the API still find them by key (`service-desk`, `finance`, …), as well as by id.
- **Shared** dashboards live at an organization. People with `dashboard:read` there see them (or only the teams and roles it's published to), and `dashboard:manage` changes them. **Personal** dashboards are yours alone; `dashboard:read` is enough to keep them.
- **Range and organization:** pick a range (it's applied to each widget's source time field, unless the widget ignores the dashboard's range) and an organization (that client and those below it). Everyone sees the numbers their own access allows, so the same dashboard can show different numbers to different people.
- **The designer** (**Edit** on a dashboard you may change) shows the draft on a 12-column grid with each widget's numbers:
  - **Add From Library** places a published widget by its key (found from the dashboard's organization up: a widget changed in the library changes here too). **Add a One-Off Widget** makes one just for this dashboard, with the same Data and Visual panels as the widget designer. **Add Text** adds a heading and paragraphs.
  - Drag a cell by its handle to move it, and by its corner to resize it; or focus it and use the arrow keys (Shift to resize). Cells it lands on move down below it. A selected cell's panel also sets its place, title and contents.
  - **Save Draft** keeps your changes; **Publish** makes them what everyone sees (with release notes), as version 2, 3, …. **Versions** shows the earlier ones.
  - On a phone, cells stack in reading order.
- **The client portal:** a shared dashboard can be shown there (**Show in the Client Portal** in the designer), to client admins with their company's numbers. Only widgets the portal may show can be on it: library widgets marked **May show in the client portal**, and one-off widgets over tickets, time entries or assets. See [Client portal: Reports](portal.md#reports).
- **API:**
  - `GET`/`POST /api/v1/dashboards` (`{ orgId, shared, projectId?, dashboard: { name, description?, spec? } }`, published as version 1; `projectId` only for a shared one); `GET`/`PATCH`/`DELETE /api/v1/dashboards/{id}` (a uuid, or a prebuilt dashboard's key such as `service-desk`; `PATCH` takes `name`, `description`, `portal` and `shared`).
  - `PUT /api/v1/dashboards/{id}/draft` `{ revision, spec }`, `POST …/publish` `{ notes }`, `GET …/versions`, `…/versions/{version}`.
  - `GET /api/v1/dashboards/{id}/view?range=…&orgId=…`: the published grid with each widget's result. `POST /api/v1/dashboards/preview` `{ orgId, spec, range?, numbersFor? }` renders a grid that isn't published.
  - `POST /api/v1/dashboards/{id}/copy` `{ orgId, name? }`.
  - A spec is `{ range, cells: [{ id, x, y, w, h, widget | inline | text, title? }] }` (ADR-134). Widgets store query specs, never SQL.

### Widgets on other pages

Widgets also show outside dashboards (ADR-134), laid out on the same grid. Each page's layout is set at an organization, by people with `dashboard:manage` there, and applies to it and the organizations below it that set none (the nearest one set wins). Saving makes it live at once; **Use the One Above** goes back to the layout above.

- **Home page:** **Add Widgets to the Home Page** (or **Edit Home Widgets**) on the home page. Everyone whose top organization is there or below sees them, each widget with their own numbers, as on a dashboard. There's one layout per organization, not one per person.
- **Client pages:** **Add Widgets to Client Pages** on a client's Overview. Each client's page shows the layout, each widget limited to that client (and to what the viewer may see there).
- **The client portal:** a layout for the portal's home page, shown to client admins with their own company's numbers. Only library widgets marked **May show in the client portal** can be placed (over tickets, time entries or assets), and text. A widget that's later taken out of the portal stops showing there.
- **API:** `GET`/`PUT`/`DELETE /api/v1/widget-layouts/{home|company|portal}` (`?orgId=`; `PUT` takes `{ orgId, spec }`), `GET /api/v1/widget-layouts/{place}/view?orgId=…&range=…` (rendered for you), and in the portal `GET /api/portal/v1/widgets`.

### Download and email

- **Download:** on a dashboard, **Download** gives a **PDF**, an **Excel** workbook (a sheet per widget) or a **CSV**, for the range and organization you're looking at, with the numbers you may see. The PDF is the dashboard as it shows: the grid on landscape pages (A4, or Letter where your browser's locale uses it), numbers in their format and threshold colors, bars, lines, areas and donuts drawn as charts, code visuals drawn from their SVG, and text cells as written; pages break between rows. The workbook and CSV hold each widget's numbers as a table. `GET /api/v1/dashboards/{id}/export?format=pdf|xlsx|csv&range=…&orgId=…&paper=a4|letter`.
- **Email Regularly** (with `workflow:write`, shared or prebuilt dashboards): pick how often (every day, every Monday or the 1st of the month), the hour, the format and who gets it (you, administrators, or a team).
  - It's made as a workflow with a schedule trigger and the `core.report.send` step, so you can change, pause or follow it under Workflows.
  - Recipients get the numbers of your current organization and those below (ADR-052).

### Publishing

Anyone with `dashboard:read` can build a personal dashboard and ask for it to be shared (ADR-045):

1. **Submit:** on your dashboard, **Submit for Sharing** asks who should see it: teams, roles (neither: everyone who sees dashboards there), and the client portal (its widgets must use tickets, time or assets). Add a note for the reviewer. What's submitted is the dashboard's draft as it is then; later changes aren't part of it.
2. **Review:** people with `dashboard:manage` there find it under **Waiting for your approval** on Engine → Dashboards. The review page shows it as submitted, with their own numbers. Someone else has to decide your own submission.
3. **Decide:**
   - **Approve and Publish** shares it, as submitted, with that audience (and the portal), as publication 1, 2, ….
   - **Send Back** needs a comment; it stays personal and you see the comment on it. Change it and submit again.

You can withdraw a pending submission. Events: `dashboard.submitted`, `dashboard.published` and `dashboard.rejected` (with `name`, `submitted_by`, `comment`, `number`). The built-in **Dashboard publishing** pack tells administrators about submissions and authors about decisions.

API:
- `POST /api/v1/dashboards/{id}/submit` `{ teams, roles, portal, note }`
- `GET /api/v1/dashboards/{id}/submissions` (history)
- `GET /api/v1/dashboard-submissions` (pending, for you to decide)
- `GET /api/v1/dashboard-submissions/{id}`
- `POST /api/v1/dashboard-submissions/{id}/approve|reject` `{ comment }`, and `/withdraw`
- `GET /api/v1/dashboard-audiences`: the teams and roles to pick from
