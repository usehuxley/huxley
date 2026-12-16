# ADR-052: Reports export without new dependencies, and schedule as workflows

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-26

## Context

Phase 8's report builder needs scheduled reports and CSV/XLSX/PDF export. Two questions:

1. **Formats:** spreadsheet and PDF libraries are large, and PDF ones usually need embedded fonts.
2. **Scheduling:** a scheduled report needs a scheduler, retries, history, and a way to pause or change it.

## Decision

**Export is written in `huxley-analytics::export`.** Each widget's answer becomes a titled table, rendered from the same tables in three formats:

- **CSV:** a block per widget. Values are quoted, and text that looks like a formula is defused.
- **XLSX:** a minimal Office Open XML workbook, a sheet per widget, with numbers as numbers. It's built with the `zip` crate the workspace already has.
- **PDF:** a minimal PDF 1.4 writer using the built-in Helvetica fonts, so there are no font files. Tables are laid out on A4 pages, and text outside Latin-1 becomes `?`. (Since sc-150 it embeds a subset of the bundled Noto Sans from `huxley-pdf-fonts`, as reports do (ADR-133), so Polish, Greek and Cyrillic print as written. Since sc-162 it draws the dashboard; see below.)

**Charts export as their tables.** The numbers are the point, and every chart already has a table view. (Superseded for PDFs by sc-162, below; CSV and XLSX still hold the tables.)

**Access:**
- `GET /api/v1/dashboards/{id}/export?format=…&range=…&orgId=…` runs each widget with the viewer's own access, optionally narrowed to one organization. Widgets they can't see say so.
- The web app's **Download** menu streams it.

**Scheduled reports are workflows.**

- `core.report.send` renders a shared or prebuilt dashboard with the numbers of the run's organization and below. It emails the file as an attachment to people only: `user:`, `team:` or `role:`, resolved like `core.notify`. Email gained attachments for this.
- The dashboard's **Email regularly** creates and publishes a workflow: a schedule trigger (daily, Mondays or the 1st, at an hour, in the organization's time zone) and that step.
- Scheduling, retries, run history, pausing and editing are then the workflow engine's.

### Dashboard PDFs draw the dashboard (sc-162)

Once dashboards became a grid of styled widgets with code visuals (ADR-134), a PDF of tables no longer looked like the page people asked to print. The PDF now draws it:

- **Grid:** the published grid's 12 columns and 80px rows (16px gaps), scaled so a 1,200px-wide grid fills a landscape page: A4 by default, Letter with `paper=letter`. The web app's download picks Letter when the browser's first language is from a country that uses it (en-US, fr-CA, …); `core.report.send` takes `paper` too. Pages break after the lowest row no widget crosses that fits; when every row is crossed, the widgets that fit stay and the rest move to the next page, and a widget taller than a page goes alone, cut at its foot. Each page has a footer with the name, range and page number.
- **Visuals,** drawn as the widget components draw them: a number in its format (places, money, percent) and threshold color; a table with its measure cells formatted and tinted by thresholds, as many rows as the cell holds and a note of how many more (the CSV and XLSX have them all); bars horizontal for categories and vertical for dates, stacked by a second grouping, lines and areas (stacked when split) edge to edge with markers, donuts with "Other" past eight slices, in the widget's colors or the web palette. A code visual's SVG, cleaned on the server as for the page, is drawn as vector shapes; text cells are written as they are. Widgets the reader can't see say so, as on the page.
- **Where it lives:** in `huxley-reports` (`dashboard`), not `huxley-analytics::export`. Reports already had the layout pieces: the PDF writer with embedded fonts, the vector `chart` module, and the code visual's SVG allow-list. `huxley-reports` depends on `huxley-analytics`, so the drawing couldn't move down without moving that machinery into analytics or a new crate; drawing in reports keeps one chart renderer and one PDF writer. `huxley_reports::dashboard::export` is the one entry point: it runs the widgets for a PDF, or `huxley_analytics::export::tables` for CSV/XLSX, so the API's download and `core.report.send` share it. Who sees what is unchanged: the download resolves each source with the reader's own access (narrowed to `orgId`), the email with the run's organization and below.
- `chart` gained what the widgets show: areas, stacking, horizontal bars, donuts, value labels and grouped numbers, as markup attributes too (`stacked`, `orientation`, `donut`, `legend`). The PDF writer gained shapes with several subpaths (holes, by nonzero or even-odd fill) and clipping to a box, which the SVG and each card use.

## Consequences

- No new crates, so no licence review and no binary bloat. The PDF is plain but readable, and XLSX opens in Excel, LibreOffice and Google Sheets.
- A scheduled report shows the organization's numbers to its recipients, so whoever schedules it decides who sees them. Only people with accounts can receive it.
- Personal dashboards can't be scheduled, because a workflow runs at an organization, not as a person.
