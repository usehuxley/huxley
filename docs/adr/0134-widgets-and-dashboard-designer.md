# ADR-134: Widgets as library items, a dashboard designer, and widgets on other pages

- **Status:** Accepted
- **Date:** 2026-12-16

## Context

A dashboard (ADR-041, ADR-045) was a list of widgets in its own JSON, each edited in a small form (source, one measure, group by, chart) and laid out in rows by width. A widget lived only inside its dashboard: the same "Open tickets" number was copied into every dashboard that wanted it, and nothing outside dashboards could show one.

The product owner asked for a widget designer and a dashboard designer like the report designer (sc-151) and decided:

1. **Widgets are reusable library items**, shared across dashboards, with drafts, published versions and tags, shared down the organization tree like report blocks and snippets.
2. **The dashboard layout is a free drag-and-resize grid**, with library widgets, one-off widgets, and text and heading widgets.
3. **Visuals are built-in configurable charts, plus a code escape hatch** for charts Huxley doesn't ship.
4. **No dashboard parameters** beyond today's range and organization, for now.
5. **Widgets can be placed elsewhere:** the home page, client (company) pages and the client portal, not only dashboards.

## Decision

### Widgets

A **widget** is an engine item stored exactly like a report block (ADR-133): `widgets` and `widget_versions`, the same store (`huxley_reports::store::Kind::Widget`), so drafts, published versions, folders, engine projects, tags, archive, delete with usage checks, packs and Git sync all work the same way. Its spec (`huxley_analytics::widgets::WidgetSpec`), as a document (ADR-130):

```yaml
apiVersion: usehuxley.io/v1
kind: Widget
metadata:
  key: open-tickets
  name: Open tickets
spec:
  query:                      # an analytics query (ADR-041): a catalog source or dataset:<key>
    source: tickets
    measures: [{ fn: count }]
    filters: [{ field: open, op: eq, value: true }]
  fixedRange: true            # ignore the page's range ("open now")
  visual:
    type: number              # number, table, bar, line, area, pie or code
    colors: ["#2a78d6"]       # series colors instead of the palette
    format: { style: number, places: 0 }     # number, money (with currency) or percent
    thresholds: [{ from: 10, color: "#e34948" }]   # colors by value
    # template: "<svg>…</svg>"  # a code visual
  size: { w: 3, h: 2 }        # its size when placed (columns of 12, rows)
  portal: true                # may show in the client portal
```

The chart must suit the query's shape (a number is one measure, not grouped; a pie one measure by one grouping; bars, lines and areas one or two groupings), as dashboards checked before.

**Permissions:** widgets use dashboards' permissions: `dashboard:read` to see and run them, `dashboard:manage` to change, publish, archive and delete them. They're part of dashboards, so a separate pair would only be another thing to grant.

**Running a widget** (`POST /api/v1/widgets/run`, `{ spec, title, range, orgId }`) runs its query for the range (on the source's time field unless it's fixed or the query already filters it), with the reader's own access exactly as `/api/v1/analytics/query` does: each source at the organizations where the reader holds its permission (and its module is on), narrowed to `orgId` and below when given. A source the reader can't read comes back as a `problem` ("Not available to you."), not an error, so a page shows the rest. Any staff reader may run any spec: it's no more than they can already ask the analytics API.

### The code escape hatch: an SVG template, drawn on the server

A code visual (`type: code`) has a **minijinja template that writes one `<svg>`**, over the widget's answer: `rows` (maps by column key), `columns`, `maxima` (each numeric column's largest value), `colors` (the widget's or the palette), `title`, `range`, `width` (400) and `height` (240). It renders on the server with reports' template environment (`money`, `number`, `percent` and `date` filters, HTML escaping, fuel and output limits), and then:

- **What it wrote is parsed against an allow-list and written out again from the parsed tree** (`huxley_reports::svgcode`), so only drawing survives. Elements: `svg`, `g`, `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon`, `path`, `text`, `tspan`, `title`. Attributes: geometry, paint (`#hex`, color names, `rgb()`, `none`, `currentColor`), strokes, `opacity`, `transform` (the six functions with numbers), text placement and fonts, `aria-label`, `role`. Each value is checked by its kind. Anything else is an error naming it and its line, shown in the designer: no `<script>`, `<foreignObject>`, `<style>`, `<image>`, `<use>`, `<a>`; no `on…` handlers, `href`, `style` or `url(…)` (so no external or internal references); no DOCTYPE, entities beyond XML's, CDATA or processing instructions. At most 512 KB and 5,000 elements.
- **Pages show it as an image** (`<img src="data:image/svg+xml,…">`), which can't run scripts or fetch anything even if something slipped through.
- Because it's drawn on the server, the same SVG is available wherever a widget goes: the portal (rendered for the portal account, see below), and later exports.

We chose this over a client-side grammar like Vega-Lite: no large library in the web and portal bundles, no sandboxed iframe, and the drawing exists on the server, so it can go into PDFs without a browser. **Dashboard XLSX/CSV exports** write every widget's numbers as a table (a code visual's table is its query's rows). **Dashboard PDFs and scheduled PDF emails** draw it (since sc-162, ADR-052): the SVG subset maps onto the report layout's drawing operations (`huxley_reports::svgdraw`), so the server-cleaned SVG is drawn as vector shapes without changing widgets.

### Dashboards

*(The dashboard designer: the second pull request.)*

A dashboard's spec is a grid layout:

```yaml
spec:
  range: last_30_days
  cells:
    - { id: open, x: 0, y: 0, w: 3, h: 2, widget: open-tickets }                 # a library widget, by key
    - { id: raised, x: 3, y: 0, w: 3, h: 2, title: Raised, inline: { query: …, visual: … } }   # one-off
    - { id: note, x: 0, y: 2, w: 12, h: 1, text: { heading: Queues, body: "Where tickets wait." } }
```

- **The grid** has 12 columns and rows of 80 pixels; a cell is placed at `x`, `y` and spans `w` columns and `h` rows. Cells don't overlap. On a phone the cells stack in reading order.
- **A cell** is a library widget by key (resolved from the dashboard's organization up, its published version, as report blocks are; an optional `title` overrides its name), a one-off widget (a full widget spec, saved with the dashboard), or text (a heading and plain paragraphs).
- **Drafts and versions:** a dashboard has a draft and published versions like other library items. People see the published version; editors save drafts and publish them.
- **Existing dashboards are converted** by the migration (pre-1.0, no compatibility): each widget becomes a one-off cell, laid out in rows by its width (numbers 2 rows high, the rest 4), and the result is version 1. Submissions' snapshots are converted the same way.
- Range and organization selection, publishing to an audience (ADR-045), the portal flag, **Email this regularly**, downloads (PDF, XLSX, CSV) and copies keep working on the published version, with library widgets resolved.
- A widget can't be deleted while a dashboard's draft or published version places it.

### Widgets on other pages

*(The third pull request.)*

A **page layout** is the same grid as a dashboard's, set for a place at an organization (`widget_layouts`: organization, place, cells), and found from an organization up (the nearest one set wins), like report defaults:

- **Home page:** *(replaced by Home dashboards, sc-263, below.)* One layout per organization, shown to everyone whose home organization was there or below.
- **Client pages:** a Widgets section on a company's page shows the company-page layout set at it or above (usually at the provider), with each widget limited to that company and below (`orgId` = the company) and to what the viewer may see there.
- **Client portal:** a portal home layout, set at the company or above. Only **library widgets published with `portal: true`** can be placed there (and only over the portal's sources: tickets, time entries and assets; no datasets), and the layout is checked when it's saved and again when it renders. The portal never sends a spec or a key: it asks for its layout, and the server resolves each cell, checks it's still a portal widget, and runs it **with the portal account's company only** (`PortalAuthed::scope()`), ignoring any organization a query names. Its module must be on there.

### Packs and Git sync

Widgets travel as `widgets/<key>.yaml` (`kind: Widget`) in packs, Git sync and `huxley sync`, like report blocks; a widget names the dataset its query reads as a dependency. Dashboards travel as `dashboards/<key>.yaml` (`kind: Dashboard`), shared ones only and without their audience; a dashboard's library widgets are its dependencies, installed first. *(The last pull request.)*

**Exporting a dashboard brings what it needs (sc-164).** Choosing a dashboard for a pack (Settings → Packs, the API, or a project's Pack tab) adds the library widgets its cells place and the datasets those widgets and its one-off widgets read, when they belong to the exporting organization. Ones found from an organization above stay references, which the installing organization resolves itself, as for any item found from above. Upgrades (a new version of each dashboard), the upgrade review's changes and choices, and rolling back from the pack history work for dashboards as for other versioned items.

### Built-in dashboards (sc-165)

The prebuilt dashboards were defined in code, read-only, and only copied to change them. The product owner asked for them to open in the dashboard designer.

**Decision: they're stored items at the root organization, edited there, with Reset to Built-In** (rather than report built-ins' duplicate-to-customise, ADR-133). A report's built-in is a *template* a default points at, so copying it and choosing the copy is natural. A dashboard is the thing people open, so editing it in place keeps everyone's links, workflows (`dashboard_id: service-desk`) and schedules on the same dashboard.

- **What ships:** each prebuilt dashboard (`huxley_analytics::dashboards::builtin`) becomes a shared dashboard placing **built-in library widgets**, one for each of its widgets, keyed `<dashboard>-<widget>` (e.g. `service-desk-open`) with the widget's size (`huxley_analytics::builtin::catalog`).
- **Installed by Huxley** (`huxley_reports::builtin_dashboards::ensure`) at the root organization: when the API starts, when dashboards are listed or one is asked for by key, and when a workflow sends a built-in one. Widgets go in the widgets' **System → Dashboards** folder (`system`), so Git sync leaves them out unless system items are included, as for built-in packs; built-in dashboards are left out the same way. `dashboards.builtin` / `widgets.builtin` hold the shipped key, `builtin_spec` what Huxley last installed, and a dashboard's `module` hides it while that module is off (Sales, Expenses, Finance), as before. Migration 265 adds the columns; nothing is lost on upgrade: the first start installs them, and keys still find them.
- **Everyone who can see dashboards sees them**, wherever their access is (read across organizations, like library widgets placed from below). Each widget runs with the viewer's own access, as on any dashboard.
- **Editing:** they're shared at the root, so `dashboard:manage` there changes them, for everyone: drafts, versions, the designer. Someone who manages dashboards only below the root gives their organization its own version (sc-170, below) or copies one (**Copy to Change It**).
- **Reset to Built-In** (`POST /api/v1/dashboards/{id}/reset`, `POST /api/v1/widgets/{id}/reset`) publishes what Huxley ships now as the next version (with the shipped name and description); a dashboard's reset leaves its widgets alone. A dashboard is marked `builtinChanged` while its published version differs from what ships. Built-in dashboards can't be deleted (409), and built-in widgets, like built-in pack items, can't be deleted either.
- **New Huxley versions:** when what ships changes, an item nobody has changed since Huxley installed it (its published version and draft equal `builtin_spec`) gets the new version published ("Updated by Huxley"); a changed one keeps its changes, and Reset to Built-In takes the new one.
- The advisor and compliance dashboards (ADR-112) are live lists of work (reviews due, exceptions), not analytics queries, so they stay pages of their own; the Grafana dashboards (ADR-091) are for operators, outside the app.

### Organizations' own versions of built-in dashboards (sc-170)

Editing a built-in at the root changes it for everyone, so a provider (or a client) that wanted its own had to copy it, and a copy has another key: links, workflows (`dashboard_id: service-desk`) and schedules kept showing the built-in. The product owner asked for a provider or client organization to edit a built-in for itself and the organizations below it, with Reset to Built-In per organization.

**Decision: an override is a shared dashboard at that organization marked `override_of: <built-in key>` (migration 322), and the nearest one at or above the viewer wins**, as page layouts are found (the widgets on other pages, above).

- **Making one** (`POST /api/v1/dashboards/{id}/overrides` with `orgId`, **Customize for an Organization** on a built-in dashboard's page): `dashboard:manage` at that organization, which isn't the root (the root edits the built-in itself) and has none yet (409). It copies the version the organization sees now (the nearest above it, else the built-in): name, description, published spec, the portal flag and the built-in's module, published as version 1, and opens in the designer. It's filed in the organization's **System → Dashboards** folder like the built-ins, so it doesn't join engine projects. One per organization and key (a unique index).
- **Changing it:** the designer, drafts, versions and publishing as for any shared dashboard; who may is whoever manages dashboards at its organization.
- **Which version people see:** a built-in dashboard asked for **by its key** (`/dashboards/service-desk`, `GET /api/v1/dashboards/{key}` and its view and export) is the version of the organization being looked at: the one picked in **Show numbers for** (`orgId`) when the viewer can see dashboards there, else the viewer's own (the deepest organization at or above every one where they can see dashboards; the root for those who see them everywhere). The dashboards list shows each built-in once, as that organization sees it; Engine → Dashboards also lists every override the viewer can see (`includeOverrides`), marked **Customized for …**. A dashboard asked for by id is that dashboard, so an override can be opened and edited directly; an override shows to those who see dashboards at or below its organization. Reports & Dashboards opens built-ins by key.
- **Workflows and schedules:** `core.report.send` with a built-in's key, or with the built-in's own id (schedules made before this), sends the version the run's organization sees. **Email Regularly** now writes the key for a built-in.
- **The client portal** lists, of a built-in and its overrides, only the nearest at or above the company: if that one isn't in the portal, none is (an override can take a built-in out of a client's portal).
- **Huxley's updates leave overrides alone**: they only change the root copy when nobody changed it (above). An override keeps what Huxley shipped when it was made (`builtin_spec`); when Huxley ships something else, the override says **A newer built-in version is available** (`builtinUpdate`), and resetting it takes it.
- **Reset to Built-In** on an override (`POST /api/v1/dashboards/{id}/reset`) deletes it, with its versions, and returns the version shown there now (the one above it). Deleting an override is refused (409): reset it. The root copy's reset is unchanged.
- **Audit:** `dashboard.override_created` (with the built-in's key and the dashboard it was copied from) and `dashboard.override_reset`; its drafts and versions are audited like any dashboard's.
- **Packs and Git sync don't carry overrides.** An override is a change to a built-in for one organization, not a dashboard of its own: every installation already has the built-in, and installing one elsewhere as a plain dashboard would give it a second key that nothing links to, while installing it as an override would change what other organizations see without anyone there choosing it. Git sync leaves them out even with system items, a pack export refuses one (Settings → Packs doesn't offer them), and `by_key` (used by pack installs and `huxley sync push`) never finds one, so neither can overwrite it. To share a customized version, copy it (**Copy**) into a dashboard of its own.
- **Widgets aren't overridden:** an override places the same built-in widgets by key, found from its organization up, so a widget made at the organization with the same key already stands in for the built-in one there. Tags are the dashboard's own, so an override starts without the built-in's.

### Dashboards in folders and engine projects (sc-171)

Dashboards had no folder or project, so a Studio project's Pack tab only picked them up as something an item needed. The product owner asked for dashboards to be added to projects like the other library items.

- **Shared dashboards get folders and a project** (`dashboards.folder_id`, `project_id`, migration 273), like widgets and reports: **Engine → Dashboards** is the folder list the other library items use (Move To…, Add to Project…, Remove from Project, a **Project** filter beside **Kind**), and a project's page lists, adds and makes them (**New Dashboard** there makes a shared one in the project). The project's Pack tab exports a dashboard in it directly, with its library widgets and their datasets as dependencies (sc-164).
- **Personal dashboards stay out of both** (`dashboards_personal_unfiled`): they're their owner's alone, and filing one in a shared folder or project would show it to no one else while counting it there. Share one first. They still list at the top, beside the folders.
- **Built-in dashboards are kept in System → Dashboards** (`system`), as the built-in widgets are, and can't join projects, like built-in pack items. They're shared at the root for everyone; putting one in a project of the root would make the project's pack carry what every installation already has. Huxley files those installed before this when it next makes sure they're installed. Dashboards from a built-in pack are filed in its System folder the same way, and others from packs in **Packs → <pack>**.
- Git sync writes a dashboard in its folder (`dashboards/<folder>/<key>.yaml`) with its project, and `huxley sync push` files it and puts it in its project from there.

### Tags on dashboards (sc-172)

The product owner asked for dashboards to take tags, like the other library items.

- **Shared dashboards take the shared engine item tags** (entity type `dashboard` in `huxley_entity::TAG_ONLY`; migration 275 drops them with the dashboard). They're edited as on widgets and reports: **Tags…** in a row's ⋮ menu, **+ Tag** and the bulk **Tags…** on **Engine → Dashboards**, and a **Tags** button in the designer's header. The list has a **Tags** filter, and a Studio project's overview shows its items' tags with a **Tags** filter across every kind.
- **Personal dashboards take none**, consistent with folders and projects: they're their owner's alone, and shared tags are for finding and grouping what a team works on. Tagging one is refused (`409` from `/folders/tags`, and `/entities/dashboard/{id}/tags` doesn't find it); the list hides tagging for them, and tagging several at once tags only the shared ones. Sharing is one-way (a shared dashboard never becomes personal again), so no tags need dropping on the way.
- **Built-in dashboards can be tagged**, as built-in widgets and pack items can: tags aren't part of what Huxley ships, so Reset to Built-In and Huxley's updates leave them alone.
- **Tags travel by name** like the other items: a pack's `dashboards/<key>.yaml` carries `metadata.tags` (installing adds them, an upgrade takes off those the previous version gave), Git sync writes them (and the dashboard's project, which the file was missing) and commits the file again when they change, and `huxley sync push` sets them from the files.

### Home dashboards (sc-263)

The home page's layout was one per organization, and the rest of the home page (what needs you, approvals, runs) was fixed. The product owner asked to keep the greeting and show an **assignable dashboard** beneath it.

**Decision: the home page shows a dashboard, assigned to people, teams, roles or an organization, and the home page layout is gone.**

- **Panels.** A dashboard cell can hold a `panel` (`huxley_analytics::dashboards::Panel`): `work-summary`, `needs-you`, `approvals`, `my-runs`, `get-started` or `links`. They're live parts of the web app drawn with the viewer's own work (the old fixed home page, cut into pieces), not analytics queries, so the API sends them without a result and the page loads what they need. A panel a viewer can't use (no service desk, no workflows, no links; Get Started only *without* the service desk) is left out and the cells below move up (`compact`). Panels are refused in the portal (`check_portal`) and in page layouts, dropped when rendering for the portal, and left out of downloads and emails.
- **The built-in Home dashboard** (`home`, `dashboards::HOME`) is the old home page made of panels. It's a built-in like the others (ADR-134, sc-165), so it opens in the designer, resets, and can be customized per organization (sc-170).
- **Assignments** (`home_dashboards`, migration 370; `huxley_analytics::home`): set at an organization (for it and below) with `dashboard:manage` there, for `org` (the default), a `role`, a `team` or a `user`; one per target and organization (setting again replaces it). They name a shared dashboard of the organization or above; a built-in one, or an organization's version of it, is stored as the built-in, so each person sees their organization's version and resetting a version doesn't remove the assignment.
- **Resolution** (`GET /api/v1/home`): the person's own, then their teams', then their roles' (directly or through a team), then the organization default, each found from the person's organization up, then the built-in. **Tie-break** within a kind: the assignment set nearest the person's organization (an organization's own choice over one above it, as page layouts are found), then the lower `priority` (0–1000, set by the admin), then the older one. The person's organization is the deepest one at or above every organization where they hold a role (the root without one). We chose an explicit priority over "first assigned" alone so an admin can order teams without re-creating assignments.
- **Who sees it:** everyone signed in has a home page, so it doesn't need `dashboard:read` or the dashboard's audience: an admin chose it for them, and its widgets run with their own access (a source they can't read shows "Not available to you"), as on any dashboard.
- **Replacing the home layout:** migration 371 turns each organization's home layout into a shared **Home Page** dashboard there (the built-in panels with the layout's widgets between the summary and the lists) assigned as its default, and removes the `home` place. Page layouts keep client pages and the portal.
- **Packs and Git sync don't carry assignments.** They're this installation's settings, naming its roles, teams and people; dashboards travel as before.
- **Choosing their own (sc-284):** where an admin allows it (`home_dashboard_settings`, migration 386: per organization, the nearest at or above the person's organization wins; none set means no), a person picks any dashboard they can see (`PUT /api/v1/home/choice`, checked with the same visibility as `GET /dashboards/{id}` when chosen), stored per person in `home_dashboard_choices` (a built-in or a version of one stored as the built-in). Their choice comes **before** every assignment: allowing it means trusting people with their own page. When the setting is turned off the choice is kept but not used; clearing it is always allowed. Visibility is checked when choosing, not on every load: the home page doesn't need `dashboard:read` anyway, and widgets run with the viewer's access.
- **Who sees what (sc-284):** `GET /api/v1/home-dashboards/preview?userId=` runs the same resolution for one person and lists each assignment that applies with its outcome (`won`, `passed-over`, `unavailable`). It needs `dashboard:manage` at that person's organization, and it names the dashboard rather than rendering it as them, so it shows no one's numbers to anyone else.
- **Cell limit (sc-284):** panels don't count toward the 40-cell limit; a dashboard may hold up to 12 panels besides (`MAX_PANELS`), so a converted home layout that already had 40 cells can be saved.
- **Auto-height panels (sc-284):** on the home page, a list panel shrinks to what it holds (never past its height, nor under two rows) and the cells below move up. It's done when the page loads its panels, so the stored layout doesn't change.

## Consequences

- One "Open tickets" widget, changed once, changes every dashboard and page that places it. Publishing a widget is the change; the dashboard's approval (ADR-045) covered its layout, not the widgets' later versions.
- Code visuals can draw anything an SVG of shapes and text can, and nothing else; authors see exactly what was refused and where.
- The portal shows only what was explicitly published to it, for the viewer's own company, over the portal's sources.
- Dashboard PDFs draw the grid, charts and code visuals as the page shows them (sc-162). A code visual's opacity is blended with the white page and its text is drawn level (a rotation moves it, it doesn't turn it), as PDF 1.4 without graphics states allows.
