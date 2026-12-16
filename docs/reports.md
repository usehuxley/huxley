# Reports

A **report** is a PDF designed in Huxley: a monthly service report for a client, a list of overdue invoices, or how an invoice, quote, purchase order, business review or ticket looks when it's downloaded. Reports are fed by **analytics queries** (the same data dashboards use) and by **records**.

A **report block** is a reusable piece, such as a company header or a cover page, that reports include. Reports and report blocks are engine items like snippets: they have a draft you save at will and published versions, live in folders and engine projects, take tags, and a library at an organization is shared with the organizations below it.

Why reports work the way they do is in [ADR-133](./adr/0133-report-designer.md).

## How a report is built

A report's document has:

- **page**: `size` (`a4`, `letter` or `legal`), `orientation` (`portrait` or `landscape`) and `margin` in points (default 40, about 14 mm);
- **parameters**: values given when it's rendered, such as the period;
- **data**: analytics queries by name;
- **record**: for a record's PDF, the kind of record (`invoice`, `quote`, `purchase_order`, `business_review` or `ticket`);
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

## Blocks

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

## What a template sees

| Name | What |
|---|---|
| `params` | The parameters' values. |
| `data.<name>` | A query's rows, each a map by column key (`row.queue`, `row.count`). `columns.<name>` has its columns. |
| `record` | For a record's PDF: the record as the API returns it (camelCase), plus what the built-in report needs: a quote's `sections` (lines by heading) and `options`, a review's `sections` as tables, a ticket's public `comments`. A quote's costs and margin are left out. |
| `org` | The organization it's for (`id`, `name`). |
| `brand` | Its branding: `name`, `accentColor`, `logo`. |
| `now` | When it's rendered. |

Queries run **as the person rendering**, with their own permission to each source, as on a dashboard: a source they can't see is an error. When a report is rendered for an organization, its queries cover that organization and those below it. A record's PDF runs its report's queries over the record's organization and those below it, so whoever may see the record sees what its report shows about that client.

## Record PDFs

Downloading an invoice, credit memo, quote, purchase order, business review or ticket as a PDF (in the app or the client portal) renders it with the **report chosen for that kind** at the record's organization, looking up the organization tree, else the **built-in report**. The built-in reports reproduce the PDFs Huxley made before reports, with the brand's name and logo at the top and page numbers at the bottom.

To change how invoices look: start a report from the built-in invoice (`GET /api/v1/reports/builtins` has each one's document), change it, publish it, and choose it for invoices: `PUT /api/v1/reports/defaults/invoice` with `{ "orgId": …, "reportId": … }`. `DELETE` the same path (with `?orgId=`) goes back to the one above, or the built-in one. Who may download a record doesn't change: it's still the record's own permission.

## Delivery

- **Download:** a published data report's page has **Download PDF**; `POST /api/v1/reports/{id}/render` returns it with any parameters.
- **Email regularly:** a published data report's page has **Email Regularly**: how often, at what hour and to whom. It's made as a workflow at the report's organization, with a schedule trigger and a `core.report.send` step, so it shows in runs and can be changed or paused like any workflow.
- **In a workflow:** `core.report.send` renders a report and emails it as a PDF attachment:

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

In a workflow, a report's queries cover the run's organization and those below it, and a record must be there too. A record kind's name renders the report chosen for that kind (or the built-in one), unless a report has that key. While an active workflow sends a report, the report can't be deleted.

## Packs and Git sync

Reports and report blocks travel like snippets: a pack carries their published versions as `reports/<key>.yaml` and `report-blocks/<key>.yaml` (`kind: Report` and `kind: ReportBlock` documents), installing publishes them (report blocks first), and Git sync commits each published version under `reports/` and `report-blocks/`; `huxley sync push` publishes changed files. A project's **Pack** tab brings the report blocks its reports include, and the reports its workflows send with `core.report.send`.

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

## Code mode and markup

The designer's code view shows the template the blocks compile to. A report can instead have a hand-written `template`: minijinja that renders **report markup**, a small XML vocabulary like HTML:

| Element | What |
|---|---|
| `<header>`, `<footer>` | On every page, with `<page-number/>` and `<page-count/>`. |
| `<h1>`…`<h3>`, `<p>`, `<b>`, `<i>`, `<span>`, `<br/>` | Text. |
| `<table widths="3,1">`, `<tr header="true">`, `<th>`, `<td colspan="2">` | Tables (`border="rows\|grid\|none"`, `stripe`, `header-background`). |
| `<chart type="bar" title="…" height="180">` with `<point label value/>` or `<series name>` | Charts: `type` is `bar`, `line`, `area` or `pie`; `stacked="true"` adds series up, `orientation="horizontal"` lays bars across, `donut="true"` makes a pie a donut, `legend="top"` or `"false"`. |
| `<img src="data:…" width height optional="true"/>` | Images. |
| `<columns gap>`, `<column width>` | Side by side. |
| `<div background border padding keep-together>` | A box. |
| `<hr/>`, `<spacer height/>`, `<page-break/>` | |

Any element takes `align`, `size`, `color` (`#rrggbb`), `bold`, `italic`, `font` (`sans` or `mono`), `margin-top` and `margin-bottom`. A report block is included with `{% include "block:<key>" %}`. Problems in the template or the markup are reported with their line.

Text is set in Noto Sans (and Noto Sans Mono for `mono`), embedded in the PDF with only the characters it uses, so it stays small and the text can be copied and searched. Italic is the upright face slanted. The fonts cover Latin (including Latin Extended and Vietnamese), Greek and Cyrillic, plus common punctuation, currency signs, arrows and math symbols. Other scripts (Chinese, Japanese, Korean, Arabic, Hebrew, Indic scripts) and emoji aren't covered yet: each such character prints as an empty box.

## Limits

Templates up to 256 KB; rendered markup up to 4 MB; images up to 2 MB each; 500 pages; 50 report blocks per report, nested at most 8 deep; queries return at most 1,000 rows.

## Permissions

- `report:read`: see reports and report blocks, and render reports (with each data source's own permission).
- `report:manage`: add, change, publish and delete reports and report blocks, and choose which report each record kind uses.

Technicians and Read-only users have `report:read`; owners and admins have both.

A report block can't be deleted while a report or block includes it, and a report can't be deleted while an organization's record PDFs use it or an active workflow sends it.

## The API

- `GET`/`POST /api/v1/reports`, `GET`/`PATCH`/`DELETE /api/v1/reports/{id}`, `PUT …/{id}/draft`, `POST …/{id}/publish`, `GET …/{id}/versions[/{version}]`, `POST …/{id}/archive` and `…/restore`: like snippets. The same under `/api/v1/report-blocks`.
- `POST /api/v1/reports/{id}/render`: the PDF, with `params`, `orgId`, `recordId` (for a record report) and `draft`.
- `POST /api/v1/reports/preview`: renders a document that isn't saved, as SVG pages (with the compiled template) or a PDF (`"format": "pdf"`).
- `GET /api/v1/reports/builtins`, `GET /api/v1/reports/defaults?orgId=`, `PUT`/`DELETE /api/v1/reports/defaults/{record}`.
- `GET /api/v1/tickets/{id}/pdf`: a ticket as a PDF.
