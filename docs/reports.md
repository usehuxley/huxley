# Reports

A **report** is a PDF that Huxley makes from your data: a monthly service report for a client, a list of overdue invoices, or the way an invoice, quote, purchase order, business review or ticket looks when someone downloads it. This page shows you how to download and email reports, and how to design your own.

**Who this is for:** anyone who downloads or receives reports, and the people who design them (often an administrator or an operations lead). Dashboards, the on-screen side of reporting, are in [Dashboards and reporting data](analytics.md).

**Before you start:**

- To see and download reports you need permission to view reports (`report:read`). Technicians and read-only users have it.
- To create, change and publish reports, and to choose which report a kind of record uses, you need permission to manage reports (`report:manage`). Owners and administrators have it.
- A report only shows data you're allowed to see. For example, a report about invoices needs permission to view billing (`billing:read`) as well.

## Download a report

1. Go to **Home → Reports & Dashboards**. It lists every dashboard and published report you can open.
2. To narrow the list, type in the search box, or use the **Kind** filter and pick **Report**.
3. Click the report's name, or the download button at the end of its row. Huxley makes the PDF with the report's usual settings (for example, last month) and downloads it.

<Screenshot alt="Home → Reports & Dashboards: the list with the Kind filter open, Report ticked, and two reports listed, each with its Kind chip, description and a download button at the end of the row" />

If you can see the Engine, you can also open the report in **Engine → Reports** and click **Download PDF**. Both downloads use the report's default settings. To get a report for other settings, such as a different period, preview it in the designer (see **Preview With** below), or have it sent by a workflow with the parameters you want.

## Email a report regularly

You can have a report emailed as a PDF every day, week or month. You need permission to create workflows (`workflow:write`), because the schedule is saved as a workflow.

1. Go to **Engine → Reports** and open the report. It must be a published data report (not a record PDF, such as the invoice layout).
2. Click **Email Regularly**.
3. Choose **How often** (**Every day**, **Every Monday** or **On the 1st of the month**), the hour **At**, and who it goes **To**: **Me**, **Administrators** or a team.
4. Click **Schedule**.

Huxley creates a workflow that sends the report. Follow the **see or change it** link to change the schedule, add recipients or pause it. The recipients get the numbers for your current organization and those below it.

## Download a record as a PDF

Invoices, credit memos, quotes, purchase orders, business reviews, tickets and policies each have a download or PDF button on their page, and clients can download theirs in the [client portal](portal.md). Huxley makes these PDFs with a report too: either one your organization has designed, or Huxley's built-in one. The built-in reports show your brand's name and logo at the top and page numbers at the bottom.

Who may download a record doesn't depend on reports: it's the record's own permission, such as viewing billing for an invoice.

## Create a report

1. Go to **Engine → Reports** and click **New Report**.
2. Give it a **Name** and a **Key** (a short identifier used by workflows, such as `monthly-service`).
3. Under **Start From**, pick **A blank report** for a data report, or **The built-in …** to start from one of the built-in record PDFs, such as the invoice.
4. Choose the organization it belongs to, and optionally an engine project, then click **Create**.

The report opens in the **report designer**. It has three views at the top:

- **Design**: the report as a list of blocks. Click **+** (**Add a block here**) to add a block, such as a **Heading**, **Text**, **Table**, **Chart**, **Image**, **Columns**, **Section**, **Report Block**, **Page Number**, **Divider**, **Space**, **Page Break**, **Page Header** or **Page Footer**. Click a block to change it in the side panel; drag it, or use **Move Up** and **Move Down**, to reorder.
- **Code**: the template the blocks make, for people who prefer to write it by hand (see [Code mode and markup](#code-mode-and-markup)).
- **Preview**: the PDF as it will look.

With no block selected, the side panel shows the report's settings:

- **Page**: **Size** (**A4**, **Letter** or **Legal**), **Orientation**, and the **Record**: the kind of record it's a PDF of, or **None: a data report**.
- **Data**: the **Parameters** people can set when it runs (such as the period) and the **Queries** it reads, both written in YAML. Queries use the same data as [dashboards](analytics.md#sources).
- **Preview With**: values for the parameters, or the record to preview a record's PDF with: a sample, or one of the latest 25 of its kind.
- **Fields** (record reports): what the template can use, with sample values. Click one to copy it.

When it looks right, click **Save Draft**, then **Publish v1** (the button shows the next version number) and **Publish Version 1** to confirm, with optional **Release notes**. Until you publish again, people keep getting the previous version. **Versions** shows earlier versions.

<Screenshot alt="The report designer in Design view: a list of blocks (Page Header, Heading, Chart, Table, Page Footer) in the middle, and the side panel showing the selected Table block's columns" />

<Video title="Building a monthly service report" summary="60–90s: Engine → Reports → New Report from a blank report, add a query for tickets by queue, add a heading, a bar chart and a table, preview it for last month, save, publish, then Email Regularly every 1st of the month" />

## Change how invoices, quotes or other records look

For invoices and quotes, the quickest way is **Settings → Billing → Invoice PDF** or **Settings → Sales Pipeline → Quote PDF**: **Customize** copies the template in use, uses the copy for that provider and opens it here (see [Change how invoices look](billing.md#invoice-pdf)). For one client's own templates, open the client and go to its **PDF Templates** tab: it has the same card for each kind of record whose module is on (invoices, quotes, purchase orders, tickets, agreements, policies and business reviews), and shows to people who can manage reports at that client. For a provider's own template for any other kind of record:

1. Go to **Engine → Reports**, click **New Report**, and under **Start From** pick the built-in report you want to change, for example **The built-in Invoice**. Pick the organization it's for (a client, for a client's own invoices). Create it.
2. Change it in the designer: add your letterhead, move the totals, change the wording. Every kind of record previews with a sample (a made-up invoice, quote, purchase order, ticket, agreement, policy or business review); pick one of the latest 25 under **Preview With** to see a real one. The side panel's **Fields** list shows what the record's template can use, with sample values; click one to copy it.
3. Click **Save Draft**, then publish it.
4. With no block selected, find **Invoice PDFs** in the side panel and click **Use for Invoice PDFs**.

From then on, invoice PDFs at that organization and the organizations below it use your report, in the app and in the client portal. To go back, open the report and click **Use the Built-in One**. A client organization can have its own report, which takes precedence over the one above it.

## Reuse parts with report blocks

A **report block** is a reusable piece, such as a letterhead or a cover page, that many reports include. Change it once and every report that includes it changes.

1. Go to **Engine → Report Blocks** and click **New Report Block**.
2. Design it like a report, then save and publish it.
3. In a report, add a **Report Block** block and pick it.

## For administrators

### How reports are organized

Reports and report blocks are engine items, like snippets and widgets:

- Each has a draft you can save at any time and numbered published versions.
- They live in folders and [engine projects](engine-projects.md), and take [tags](folders.md#tags).
- A report at an organization can be used by the organizations below it.
- They travel in [packs](packs.md) and with [Git sync](git-sync.md) (see [Packs and Git sync](#packs-and-git-sync)).

On **Engine → Reports**, filter by **For** (the kind of record, or data reports) and **Status**. Archive a report you no longer use from its ⋮ menu.

### Whose data a report shows

Reports run their queries **as the person rendering them**, with their own permission to each data source, as a dashboard does. A source they can't see is an error rather than an empty table.

- Rendered for an organization, the queries cover that organization and those below it.
- A record's PDF covers the record's organization and those below it, so anyone who may see the record sees what its report shows about that client.
- In a workflow, the queries cover the run's organization and those below it.

### What can't be deleted

- A report block can't be deleted while a report or another block includes it.
- A report can't be deleted while an organization's record PDFs use it, or while an active workflow sends it.

### Limits

Templates up to 256 KB; rendered markup up to 4 MB; images up to 2 MB each; 500 pages; 50 report blocks per report, nested at most 8 deep. Queries return at most 1,000 rows.

Text is set in Noto Sans (and Noto Sans Mono), embedded in the PDF with only the characters it uses, so the PDF stays small and its text can be searched and copied. Italic is the upright face slanted. The fonts cover Latin (including Latin Extended and Vietnamese), Greek and Cyrillic, plus common punctuation, currency signs, arrows and math symbols. Chinese, Japanese, Korean, Arabic, Hebrew, Indic scripts and emoji aren't covered yet: each such character prints as an empty box.

## Technical details

### The report document

A report is a YAML (or JSON) document. Its spec has:

- **page**: `size` (`a4`, `letter` or `legal`), `orientation` (`portrait` or `landscape`) and `margin` in points (default 40, about 14 mm).
- **parameters**: values given when it's rendered, such as the period.
- **data**: analytics queries by name (see [query specs](analytics.md#ask-a-question-with-the-api)).
- **record**: for a record's PDF, the kind of record (`invoice`, `quote`, `purchase_order`, `business_review`, `ticket`, `agreement` or `policy`).
- **blocks** (what the designer edits), or a hand-written **template** (code mode).

```yaml
apiVersion: usehuxley.io/v1
kind: Report
metadata:
  key: monthly-service
  name: Monthly service report
spec:
  page: { size: a4 }
  parameters:
    - { key: range, label: Period, type: range, default: last_month }
  data:
    tickets:
      source: tickets
      measures: [{ fn: count }]
      dimensions: [{ field: queue }]
      filters: [{ field: created_at, op: within, value: "{{ params.range }}" }]
  blocks:
    - type: header
      blocks: [{ type: block, key: company-header }]
    - { type: heading, text: "Service report: {{ org.name }}" }
    - { type: chart, chart: bar, source: data.tickets, label: "{{ row.queue }}", value: "{{ row.count }}" }
    - type: table
      source: data.tickets
      columns:
        - { label: Queue, value: "{{ row.queue }}", width: 3 }
        - { label: Tickets, value: "{{ row.count }}", align: right }
    - type: footer
      blocks: [{ type: page_number, style: { align: right, size: 8 } }]
```

### Blocks

| Block | What it shows |
|---|---|
| `heading` | A heading (`level` 1 to 3). |
| `text` | A paragraph. `**bold**` works, and new lines are kept. |
| `table` | A row for each item of `source` (each item is `row`), with `columns` of `label`, `value`, `width` and `align`. `empty` is shown when there are no rows. Header rows repeat on each page. |
| `chart` | A `bar`, `line` or `pie` chart with a point for each item of `source`: its `label` and `value`. |
| `image` | A PNG or JPEG from a `data:` URL, or `{{ brand.logo }}`. `optional: true` leaves it out when there's no usable image. |
| `columns` | Blocks side by side, each column with a relative `width`. |
| `section` | A group of blocks, shown only `if` an expression holds, repeated for each item of `repeat` (as `as`, default `item`), in an optional box (`background`, `border`, `padding`, `keep_together`). |
| `spacer`, `divider`, `page_break` | Space, a line, a new page. |
| `page_number` | "Page 2 of 5" (`format` with `{page}` and `{pages}`). |
| `header`, `footer` | Blocks on every page (top level only). |
| `block` | A report block, by `key`. |
| `markup` | Report markup, as is (see below). |

Text is **minijinja**: `{{ … }}` for values and `{% … %}` for logic, with these filters besides the usual ones:

| Filter | Example | Gives |
|---|---|---|
| `money(currency)` | `{{ row.amount \| money(record.currency) }}` | `USD 1,250.00` |
| `number(places)` | `{{ 1234.5 \| number }}` | `1,234.5` |
| `percent(places)` | `{{ 45.2 \| percent }}` | `45%` |
| `date(format=…)` | `{{ record.createdAt \| date(format='long') }}` | `December 1 2026` |
| `lines` | `{{ org.address \| lines }}` | Each line of a text (or item of a list) with a line break between |

### What a template sees

| Name | What |
|---|---|
| `params` | The parameters' values. |
| `data.<name>` | A query's rows, each a map by column key (`row.queue`, `row.count`). `columns.<name>` has its columns. |
| `record` | For a record's PDF: the record as the API returns it (camelCase), plus what the built-in report needs: a quote's `sections` (lines by heading) and `options`, a review's `sections` as tables, a ticket's public `comments`, a policy's `facts`, `version` and `paragraphs` (its text as `heading`, `subheading`, `text`, `item`, `code` and `rule` blocks). A quote's costs and margin are left out. |
| `org` | The organization it's for: `id`, `name`, and from its company details `phone`, `website` and its primary site's `address` (one text, a line each: show it with `{{ org.address \| lines }}`) and `addressLines`. |
| `provider` | The nearest provider organization at or above it (the one sending an invoice or quote), with the same fields as `org`. |
| `brand` | Its branding: `name`, `accentColor`, `logo`. |
| `now` | When it's rendered. |

### Record PDFs

A record's PDF is rendered with the report chosen for that kind at the record's organization, looking up the organization tree, or else the built-in report. `GET /api/v1/reports/builtins` returns each built-in report's document. `PUT /api/v1/reports/defaults/invoice` with `{ "orgId": …, "reportId": … }` chooses a report for invoices; `DELETE` on the same path (with `?orgId=`) goes back to the one above, or the built-in one. `POST /api/v1/reports/defaults/invoice/customize` with `{ "orgId": … }` copies the report invoices use there now (the built-in one at first) as a new report, publishes it and chooses it there; it returns the report. Each built-in record report comes with a `sample` record, which previews use when no `recordId` is given (with a made-up client as `org`). `GET /api/v1/reports/defaults?orgId=…` says for each kind whether you may change it there (`canManage`).

### Delivery

- **Download:** `POST /api/v1/reports/{id}/render` returns the PDF, with any parameters.
- **Email Regularly** creates a workflow at the report's organization with a schedule trigger and a `core.report.send` step, so it shows in runs and can be changed or paused like any workflow.
- **In a workflow:** the `core.report.send` step renders a report and emails it as a PDF attachment:

```yaml
- id: send
  type: core.report.send
  with:
    report: monthly-service        # a report's key, found from the run's organization up
    params: { range: last_month }
    to: [role:admin, accounts@example.com]
    subject: "Service report for {{ trigger.org.name }}"
- id: invoice
  type: core.report.send
  with:
    report: invoice                # a record kind: its PDF, as downloads render it
    record_id: "{{ trigger.subject_id }}"
    to: "{{ steps.contact.output.email }}"
```

A record must be in the run's organization or below it. A record kind's name renders the report chosen for that kind (or the built-in one), unless a report has that key. The same step can also send a dashboard: see [Download and email](analytics.md#download-and-email).

### Packs and Git sync

A pack carries reports' and report blocks' published versions as `reports/<key>.yaml` and `report-blocks/<key>.yaml` (`kind: Report` and `kind: ReportBlock` documents). Installing publishes them, report blocks first. Git sync commits each published version under `reports/` and `report-blocks/`; `huxley sync push` publishes changed files. A project's **Pack** tab brings along the report blocks its reports include, and the reports its workflows send with `core.report.send`.

```yaml
apiVersion: usehuxley.io/v1
kind: ReportBlock
metadata:
  key: letterhead
  name: Letterhead
spec:
  blocks:
    - { type: image, src: "{{ brand.logo }}", height: 28, optional: true }
    - { type: text, text: "**{{ brand.name }}**", style: { align: right } }
```

### Code mode and markup

The designer's **Code** view shows the template the blocks compile to. A report can instead have a hand-written `template`: minijinja that renders **report markup**, a small XML vocabulary similar to HTML:

| Element | What |
|---|---|
| `<header>`, `<footer>` | On every page, with `<page-number/>` and `<page-count/>`. |
| `<h1>`…`<h3>`, `<p>`, `<b>`, `<i>`, `<span>`, `<br/>` | Text. |
| `<table widths="3,1">`, `<tr header="true">`, `<th>`, `<td colspan="2">` | Tables (`border="rows\|grid\|none"`, `stripe`, `header-background`). |
| `<chart type="bar" title="…" height="180">` with `<point label value/>` or `<series name>` | Charts: `type` is `bar`, `line`, `area` or `pie`; `stacked="true"` adds series up, `orientation="horizontal"` lays bars across, `donut="true"` makes a pie a donut, `legend="top"` or `"false"`. |
| `<img src="data:…" width height optional="true"/>` | Images. |
| `<columns gap>`, `<column width>` | Side by side. |
| `<div background border padding keep-together>` | A box. |
| `<hr/>`, `<spacer height/>`, `<page-break/>` | A line, space, a new page. |

Any element takes `align`, `size`, `color` (`#rrggbb`), `bold`, `italic`, `font` (`sans` or `mono`), `margin-top` and `margin-bottom`. A report block is included with `{% include "block:<key>" %}`. Problems in the template or the markup are reported with their line.

Why reports work this way is in [ADR-133](./adr/0133-report-designer.md).

### Permissions

- `report:read`: see reports and report blocks, and render reports (with each data source's own permission).
- `report:manage`: add, change, publish and delete reports and report blocks, and choose the report each record kind uses.

### API

See the [API reference](https://docs.usehuxley.io/api/reference/) for request and response details.

- `GET`/`POST /api/v1/reports`, `GET`/`PATCH`/`DELETE /api/v1/reports/{id}`, `PUT …/{id}/draft`, `POST …/{id}/publish`, `GET …/{id}/versions[/{version}]`, `POST …/{id}/archive` and `…/restore`: like snippets. The same under `/api/v1/report-blocks`.
- `POST /api/v1/reports/{id}/render`: the PDF, with `params`, `orgId`, `recordId` (for a record report) and `draft`.
- `POST /api/v1/reports/preview`: renders a document that isn't saved, as SVG pages (with the compiled template) or a PDF (`"format": "pdf"`).
- `GET /api/v1/reports/builtins`, `GET /api/v1/reports/defaults?orgId=`, `PUT`/`DELETE /api/v1/reports/defaults/{record}`.
- `GET /api/v1/tickets/{id}/pdf`: a ticket as a PDF.
