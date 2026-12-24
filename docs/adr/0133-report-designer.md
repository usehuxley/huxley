# ADR-133: Reports: designed PDFs from datasets and records

- **Status:** Accepted
- **Date:** 2026-12-15

## Context

Huxley makes PDFs in five places: invoices (and credit memos), quotes, purchase orders, business reviews and dashboard exports. Each is hard-coded Rust that lays out a heading and some tables with a small PDF writer in `huxley-analytics::export` (Helvetica, A4, tables only). Nobody can change how an invoice looks, add a logo, or make a monthly service report for a client.

The product owner asked for a PDF report builder with a visual designer (sc-130) and decided:

1. Reports are fed by **datasets and analytics queries** (what dashboards use) and by **record pages**: a ticket, quote, invoice and so on as a PDF.
2. The designer is a **visual canvas like the form designer** with blocks for text, table, chart, image, page break, header and footer, plus a **minijinja code view** of the template.
3. **Reusable blocks** (a cover page, a company header) are their own library items, like snippets, and travel in packs and Git sync.
4. Delivery: **download, scheduled email, and a workflow step** ("render report, attach to email").
5. Reports **replace** today's invoice, quote and purchase order PDFs. There's no compatibility to keep (pre-1.0), but built-in reports reproduce today's PDFs so nothing regresses.

## Options for rendering

| Option | For | Against |
|---|---|---|
| Headless Chrome (HTML → PDF) | Full CSS | A browser in every deployment, its sandbox and patching; nothing like it is in the stack today. |
| Typst | Excellent typesetting, pure Rust, Apache-2.0 | Hundreds of crates; bundled fonts are OFL (not in `deny.toml`); its own language, not minijinja or HTML. |
| `printpdf` / `genpdf` | Small, MIT/Apache | Need TTF fonts embedded; `genpdf` is unmaintained; `printpdf`'s HTML layout is experimental. |
| wkhtmltopdf | HTML | LGPL, abandoned, a separate binary. |
| **Our own layout over a small markup** | No new dependencies (`minijinja`, `quick-xml`, `flate2` are already in the tree); deterministic; we control limits | We write line breaking, tables and charts; the PDF's standard fonts cover Latin-1 only. |

**Decision: our own.** A report renders in three steps, all in the new crate `huxley-reports`:

1. **Template → markup.** The report's template is minijinja (the engine workflows and snippets already use), rendered with HTML auto-escaping, fuel and an output limit. The result is **report markup**, a small XML vocabulary that reads like HTML.
2. **Markup → layout.** `quick-xml` parses it; a box layout engine breaks text into lines (with the embedded fonts' metrics), sizes tables and columns, draws charts as vector paths and flows everything onto pages, repeating the page header and footer and table header rows.
3. **Layout → PDF.** The writer (grown from today's) emits text, lines, rectangles, colors, JPEG images as is and PNG images through `FlateDecode` (with an alpha mask when they have transparency).

The markup:

| Element | What |
|---|---|
| `<header>`, `<footer>` | On every page. `<page-number/>` and `<page-count/>` inside them. |
| `<h1>`…`<h3>`, `<p>` | Headings and paragraphs; inline `<b>`, `<i>`, `<br/>`, `<span>`. |
| `<table widths="3,1,1">`, `<tr header="true">`, `<th>`, `<td colspan>` | Tables; header rows repeat on each page. |
| `<chart type="bar\|line\|area\|pie">` with `<point label value/>` or `<series name>` | Charts (`stacked`, `orientation="horizontal"`, `donut`, `legend`; since sc-162). |
| `<img src="data:image/png;base64,…">` | PNG or JPEG images (`data:` URLs only: no fetching). |
| `<columns>` / `<column width>` | Side by side, e.g. addresses on an invoice. |
| `<div>` | A box: `background`, `border`, `padding`, `keep-together`. |
| `<hr/>`, `<spacer height>`, `<page-break/>` | |

Common attributes: `align`, `size`, `color` (`#rrggbb`), `bold`, `italic`, `font` (`sans`, `mono`). Unknown elements are an error with their line, so mistakes show in the preview.

Text is set in bundled Noto Sans and Noto Sans Mono (see **Fonts** below), so Latin, Greek and Cyrillic print as written.

## Decision

**Two engine item kinds**, built like snippets (ADR-122 drafts and published versions, folders, engine projects, tags, archive, delete with usage checks from #460):

- **Report** (`reports`, `report_versions`): a document to render.
- **Report block** (`report_blocks`, `report_block_versions`): a reusable piece (a company header, a cover page) that reports include by key. A library at an organization is shared with the organizations below it, like snippets.

**The document** is the item's spec, YAML in files (ADR-130: `kind: Report` / `kind: ReportBlock`) and JSON in the database and API:

```yaml
apiVersion: usehuxley.io/v1
kind: Report
metadata:
  key: monthly-service
  name: Monthly service report
spec:
  record: null            # or invoice, quote, purchase_order, business_review, ticket
  page: { size: a4, orientation: portrait, margin: 40 }
  parameters:
    - { key: range, label: Period, type: range, default: last_month }
  data:
    tickets:              # an analytics query (ADR-041), like a dashboard widget's
      source: tickets
      measures: [{ fn: count }]
      dimensions: [{ field: queue }]
      filters: [{ field: created_at, op: within, value: "{{ params.range }}" }]
  blocks:                 # the designer's tree…
    - { type: header, blocks: [{ type: block, key: company-header }] }
    - { type: heading, text: "Service report: {{ org.name }}" }
    - { type: chart, chart: bar, source: data.tickets, label: "{{ row.queue }}", value: "{{ row.count }}" }
  # template: "…"         # …or a hand-written template (code mode)
```

A report has either `blocks` (the designer) or `template` (code mode). Blocks compile to a template, and the designer's **code view shows that template**; "Edit as code" switches the report to code mode for good (a template can't always be turned back into blocks). Block types: `heading`, `text`, `table`, `chart`, `image`, `columns`, `section` (a box with optional `if` and `repeat`), `spacer`, `divider`, `page_break`, `header`, `footer`, `block` (include a report block) and `markup` (raw markup, the escape hatch). Text is minijinja: `{{ … }}` for values, with filters `money`, `number`, `date` and `percent`.

**What a template sees:**

- `params`: the report's parameters, given when it's rendered (defaults otherwise), checked against their types.
- `data.<name>`: each query's rows, each a map by column key (`columns.<name>` has the columns). Queries run **as the person rendering**, through the same source and scope checks as dashboards: a source they can't read is an error, not an empty table. A record's PDF runs its report's queries over **what the downloader can see within the record's organization and those below it** (sc-148): for staff, each source at the organizations where they hold its permission (and its module is on), as on a dashboard; for a portal account, its own company only. A record's PDF always downloads for whoever may see the record, so there a source the downloader can't read anywhere gives no rows rather than an error. Reports, report blocks, branding and a dataset's definition are found from the organization up (system scope); only the rows are limited.
- `record`: for a record report, the record as the API returns it (camelCase), plus what it needs (an invoice's lines, a quote's options and Scope of Work, a review's snapshot and action items).
- `org` (the organization it's for), `brand` (name, accent color and logo from the branding settings) and `now`.

Report blocks are included with `{% include "block:<key>" %}` (the `block` block type writes this), resolved from the report's organization upwards, published versions only, at most 8 deep.

**Records.** A record kind's PDF (`GET /api/v1/invoices/{id}/pdf` and friends, the portal's, and a new `GET /api/v1/tickets/{id}/pdf`) renders **the report chosen for that kind at the record's organization**, looking up the organization tree (`report_defaults`), else the **built-in report** for the kind. Built-in reports live in `huxley-reports` (`builtin/*.yaml`) and reproduce today's invoice, credit memo, quote, purchase order and business review PDFs. They can be opened read-only and duplicated to start a custom one. Record kinds: `invoice`, `quote`, `purchase_order`, `business_review` and `ticket`. The record's own read permission still decides who may download it (`billing:read`, `sales:read`, …); the chosen report only decides how it looks.

**Permissions:** `report:read` (see reports and render them) and `report:manage` (add, change, publish, delete reports and report blocks, choose the defaults), at an organization like snippets. Technicians and Read-only get `report:read`. Rendering a data report also needs each source's own permission, as on a dashboard.

**The API:** `/api/v1/reports` and `/api/v1/report-blocks` like snippets (list, create, get, details, draft, publish, versions, archive, restore, delete), plus:

- `POST /api/v1/reports/{id}/render` renders the published version (or `"draft": true`) with parameters, or a record (`recordId`), as a PDF;
- `POST /api/v1/reports/preview` renders a spec that isn't saved (the designer's preview) and returns problems with their place;
- `GET /api/v1/reports/builtins` (each with its document, to duplicate); `GET`/`PUT`/`DELETE /api/v1/reports/defaults/{kind}` at an organization.

**Limits:** templates 256 KB; rendered markup 4 MB; images 2 MB each (in a `data:` URL); 500 pages; minijinja fuel; a query's rows as dashboards (1,000).

**Delivery** (the third pull request):

- **Workflow step:** `core.report.send`, which emails a dashboard today, also takes a `report` (by key, found from the run's organization up) with `params` or a `record_id`, and renders it as the PDF attachment. In a workflow there's no downloader: the render has the run's scope, as every workflow step does (the run's organization and those below it). The record is read in that scope (one elsewhere, including above the run's organization, isn't found), and the queries cover the record's organization and those below it within it; a report without a record, the run's organization and below. A workflow's run-as service account decides whether its triggers start runs; it doesn't narrow what steps read.
- **Schedules** work like a dashboard's **Email this regularly**: the report page makes a workflow with a schedule trigger and that step, so schedules show in runs, can be changed like any workflow, and need nothing new in the scheduler. A scheduled send renders with its workflow's run scope, as above.
- **Packs and Git sync:** `reports/<key>.yaml` and `report-blocks/<key>.yaml`, like snippets; a report's included blocks are its dependencies.

**Fonts** (sc-147). The first version used the PDF's standard 14 fonts (Helvetica and Courier in `WinAnsiEncoding`), so anything outside Latin-1 (Polish, Greek, Cyrillic names on invoices) printed as `?`. Reports now embed fonts:

- **Which:** Noto Sans Regular and Bold, and Noto Sans Mono Regular and Bold (for `font="mono"`, which was Courier), from [notofonts/latin-greek-cyrillic](https://github.com/notofonts/latin-greek-cyrillic) (Noto Sans v2.015, Noto Sans Mono v2.014, unhinted). They're SIL Open Font License 1.1: free to bundle and embed, and the licence ships next to them in `crates/huxley-pdf-fonts/fonts/OFL.txt`. Fonts aren't crates, so `deny.toml` doesn't change.
- **Coverage:** the bundled files are cut down (with `pyftsubset`, command in `fonts/README.md`) to Basic Latin, Latin-1, Latin Extended A/B/Additional/C/D, IPA, combining marks, Greek and Greek Extended, Cyrillic and its supplements and extensions, general punctuation, super/subscripts, currency signs, letterlike symbols, number forms, arrows, math operators, enclosed alphanumerics, geometric shapes, miscellaneous symbols and the Latin ligatures, about 200 KB each. OpenType layout tables are dropped because the layout doesn't shape text.
- **Italic** is the upright face slanted 12° with the text matrix, as Helvetica-Oblique was; it saves two more files.
- **Missing glyphs** (CJK, Arabic, Hebrew, Indic, emoji, ✓ and so on) print as the font's `.notdef` box, so it's visible that something is missing, and copy out as U+FFFD. Bundling another script's font (e.g. Noto Sans CJK, ~16 MB) or a per-character fallback chain can come later in `huxley-pdf-fonts` without changing reports.
- **Embedding:** each face a document uses is embedded as a `Type0` font with `Identity-H` encoding over a `CIDFontType2` descendant whose `FontFile2` is a subset of only the glyphs that document uses (the `subsetter` crate, MIT/Apache-2.0, from typst; `huxley-pdf-fonts` reads the cmap and metrics itself, as `ttf-parser` is unmaintained (RUSTSEC-2026-0192) and `skrifa` is far more than it needs). A `ToUnicode` CMap maps each CID back to its character, so text copies and searches. A one-page invoice is about 10 KB.
- **Measuring:** line breaking and charts measure with the faces' own advance widths.
- The document title is written as UTF-16, so it's not limited to Latin-1 either.
- **Shared** (sc-150): the font files, their metrics and the embedding (subsetting, widths, `ToUnicode`, text to CIDs) live in their own small crate, `huxley-pdf-fonts`, because the other two PDF writers use them too: dashboard exports (`huxley-analytics::export`, which `huxley-reports` depends on, so it couldn't depend on reports) and asset tag labels (`huxley-cmdb::labels`). Both had used Helvetica in `WinAnsiEncoding` and printed `?` for anything outside Latin-1; they now print in Noto Sans and Noto Sans Bold and cut text to fit by the real advance widths. The fonts are in the binary once. The crate's `testing` feature reads a written PDF back (its objects, and each page's text through the `ToUnicode` maps) for the three writers' tests.

**Delete and usage:** a report block can't be deleted while a published report or block includes it; a report can't be deleted while it's an organization's default or an active workflow sends it.

## Consequences

- Invoices, quotes, purchase orders and business reviews look the same as before until someone picks another report; then every download, the portal and email attachments use it.
- No browser and few dependencies (`subsetter` for fonts, small and pure Rust): rendering is fast and runs in the API process, bounded by the limits above.
- Typography is simpler than a browser's: two bundled families, no shaping (so no Arabic, Indic or other complex scripts), no kerning, no hyphenation.
- The API binary carries about 830 KB of fonts.
- Dashboards' "Export as PDF" kept its own small writer at first; since sc-162 it's drawn by this crate's layout pieces (`huxley_reports::dashboard`, ADR-052).
- `huxley-analytics::export::pdf` is no longer used for records.

## Update: invoice and quote templates (sc-253, sc-254)

Changing how invoices and quotes look meant knowing that the built-in report had to be duplicated in Engine → Reports, published and then chosen. Now:

- **Settings → Billing → Invoice PDF** and **Settings → Sales Pipeline → Quote PDF** show, for each provider, the template in use (built in, customized there, or inherited from above), with **Customize**, **Edit Template**, **Use Another Template** and **Reset to Default**. Changing them needs `report:manage` at the provider, as choosing a default always did.
- **Customize** is `POST /api/v1/reports/defaults/{record}/customize` (`{ orgId }`): it copies the report the kind uses there now (the built-in one, or the one chosen here or above) as a new report at the organization (its key, or `<key>-2` and so on if taken), publishes it and chooses it there, in one transaction. PDFs look the same until the copy is edited and published, so there's no half-finished state to manage.
- **Previews** of an invoice or quote report (every kind since sc-285) without a record use a made-up one (`huxley_reports::records::sample`), built from the real types so it has every field a real one has (a test checks it against real records), for a made-up client as `org`. `GET /api/v1/reports/builtins` returns it as `sample`; the designer lists its fields (and `org`, `provider`, `brand`), and previews it or one of the latest 25 records of the kind.
- **Context:** `org` gains `address` (its primary site's, a line each), `addressLines`, `phone` and `website` from its company details, and a new `provider` is the nearest provider organization at or above it with the same fields: who an invoice or quote is from. A `lines` filter shows a multi-line text with line breaks. The built-in invoice and quote show **From** and **Bill to** / **Prepared for** blocks (only when there's an address or, for a quote, a contact) and the invoice's issue and due dates.
- Tax isn't calculated in Huxley (accounting sync does it), so templates have each line's `taxCode` but no tax amounts.

### Follow-ups (sc-285)

- **Per-client cards:** a client's page has a **PDF Templates** tab with the same Invoice PDF and Quote PDF cards for that client alone (Customize makes the copy at the client). It shows only to people who hold `report:manage` at that client: `GET /reports/defaults` now returns `canManage` per organization, and the cards (in Settings too) show their actions from it rather than from the person's permissions anywhere.
- **More per-client cards (sc-302):** the tab has a card for every record kind whose module is on (purchase orders, tickets, agreements, policies and business reviews too), loaded with one `GET /reports` and one `GET /reports/defaults` for all of them.
- **Samples for every kind:** purchase orders, tickets (with public updates and the resolution as `comments`; internal notes left out), agreements, policies (a published version's text as `paragraphs`) and business reviews (summary, service, health and action item sections) get a made-up record built from the real types, through the same functions as a real record. So the designer previews each without a record, lists its **Fields**, and offers the latest 25 records of the kind under **Preview With**.
- Tax lines are still not added: Huxley doesn't calculate tax.
