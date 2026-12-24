# Huxley: Implementation Plan

| | |
|---|---|
| **Status** | v0.4: Phases 0–14 built; Phase 15 (the agent) and the held 1.0 items remain (§6) |
| **Date** | 2026-11-21, reviewed 2026-12-05 |
| **Companion** | `DESIGN_DOCUMENT.md` (architecture and design details; section refs like §6.4 point there) |

---

## 1. Strategy

This is a long-term project. The plan follows four rules:

1. **Build the engine first and make it useful on its own.** The automation engine ships as a standalone release (**Huxley Automate**) before any PSA module. That gives early users and feedback, and proves the foundation that every later module stands on.
2. **Each module is built on the engine from day 1.** Mailbox polling, SLA escalation, AI triage, etc. are system workflows (packs), never hidden background code. If a module needs something the engine can't do, extend the engine.
3. **Vertical slices.** Each phase delivers working backend, API, UI, tests, and docs for its scope, plus deployability. A half-built backend with no UI doesn't count as done.
4. **Security and reliability are not a later phase.** Authz, audit, encryption, tests, and observability are part of every phase's definition of done.

### Release milestones

| Milestone | Phases | What users get |
|---|---|---|
| **M1: Foundations** (internal) | 0–1 | Deployable shell: login, orgs, RBAC, audit |
| **M2: Huxley Automate Alpha** | 2–3 | Workflow engine, canvas, integrations via OpenAPI, forms, webhooks |
| **M3: Huxley Automate Beta** | 4 | Datasets, MCP server, AI assistant, workflows-as-code, packs |
| **M4: Service Desk Alpha** | 5–6 | Ticketing, queues, SLA, email ingestion, client 360 + Actions, CMDB, KB, contracts |
| **M5: Service Desk Beta** | 7–8 | Client portal, TypeScript SDK, AI ticket features, CSAT/NPS, client health, reporting |
| **M6: Operations Suite** | 9–10 | Change mgmt, problem mgmt, project mgmt, sales/CPQ with quote approval and presales scoping, inventory, procurement |
| **M7: 1.0** | 11–15 | Invoice generation + accounting sync (QBO/Xero) with internal approval, expenses, scale/HA hardening, vCIO/vCISO advisory with business reviews, GRC, the optional Huxley agent (inventory, passkey-approved signed scripts, updates, own code signing), stable APIs |

---

## 2. Definition of Done (applies to every phase)

- [ ] API endpoints documented in OpenAPI and covered by integration tests (real Postgres via testcontainers)
- [ ] Every endpoint and `core.*` action enforces authorization; list endpoints use authz query filters
- [ ] Config and entity changes write audit events
- [ ] Domain events emitted for all state changes
- [ ] Feature-module code registers through the module registry, and the app still works with that module turned off (from Phase 5)
- [ ] UI built with the shared design system: keyboard accessible, light/dark, responsive
- [ ] Playwright E2E tests for the main user flows
- [ ] Metrics, traces, and structured logs for new background work
- [ ] Migrations follow expand/contract; no breaking change to published API without a version bump
- [ ] User docs plus an ADR for any significant decision
- [ ] `docker compose up` still produces a working install

---

## 3. Phases

### Phase 0: Project foundations

**Goal:** a repo, toolchain, CI, and design system that make the rest fast and consistent.

- Create the monorepo layout (design §15): Rust workspace, pnpm workspace, `apps/web`, `apps/portal` (stub), `packages/ui`.
- Tooling: `rustfmt`, `clippy` (deny warnings), `cargo-deny` (MIT-compatible license allowlist + advisories), `cargo-nextest`, Prettier/ESLint/svelte-check, pre-commit hooks, Renovate.
- CI (GitHub Actions): build, lint, and test for Rust and TS; Playwright smoke; Docker image builds (amd64 first; arm64 once native arm runners are available); Grype vulnerability scan (Anchore), chosen over Trivy after Trivy's 2026 supply-chain compromise; SBOM via Syft; cosign signing on tags. All third-party actions pinned to commit SHAs.
- Dev environment: `docker-compose.dev.yml` (Postgres + Valkey + Mailpit + OTel Collector + Grafana LGTM for local traces, metrics, and logs; object storage joins when attachments arrive in Phase 1, using the local-filesystem backend until then), a `just`/`make` task runner, seed data script.
- `huxley-server` skeleton: config loading (env + `huxley.toml` + `*_FILE`), OpenTelemetry setup (design §13.3: traces, metrics, and logs via OTLP, `tracing` bridge, W3C context propagation, redaction layer for telemetry attributes), health endpoints, graceful shutdown, `serve --roles`, `migrate`.
- `huxley-db`: pool, transaction helpers, migration runner, RLS session context.
- API conventions: error format (RFC 9457 problem+json), pagination (cursor), filtering/sorting grammar, idempotency-key support, `utoipa` OpenAPI, generated `packages/api-client`.
- Design system v0: tokens, theme (light/dark), layout shell (sidebar, top bar, command palette stub), core components (button, input, select, table/data grid, dialog, toast, tabs, form controls).
- Repo docs: `README`, `LICENSE` (MIT), `CONTRIBUTING`, `SECURITY.md`, `CODE_OF_CONDUCT`, ADR template, ADRs 001–016 from the design doc.

**Exit criteria:** CI green on an empty-but-real app; `docker compose up` serves a login page placeholder and a healthy API.

---

### Phase 1: Platform core (identity, orgs, RBAC, security primitives)

**Goal:** the secure multi-org base everything else depends on.

- **Org tree** (design §4.4, §5): organizations with `ltree` paths and `kind` (provider/client), support for an owning company with multiple provider (MSP) orgs, CRUD, move, org switcher UI, org settings with inheritance and lock, per-provider-org branding and numbering prefixes, RLS policies on org scope.
- **Authentication** (§11.2): local users (Argon2id), email verification and reset (via SMTP config), TOTP + WebAuthn MFA, sessions, a device list, OIDC with an Entra preset (claim/group → role mapping, JIT provisioning), PATs and service accounts.
- **Authorization** (§11.3): permission registry (modules declare their permissions), roles (defaults + custom), scoped assignments with inheritance, Cedar policy compilation, `Authorizer` point checks + SQL filter generation, field-level permission stripping, an "effective permissions" explainer UI. (Built: everything but Cedar, conditions and field stripping, which were deferred (ADR-006) and are now scheduled before 1.0: see §6.)
- **Teams** (groups of users) usable in assignments.
- **Crypto** (§12): envelope encryption, KMS providers (env/file + Azure Key Vault), key rotation command.
- **Audit log**: append-only, hash-chained, viewer UI with filters, export.
- **Custom fields, tags, attachments framework** (object storage via `object_store`).
- **Module registry and toggles** (design §8.0): module manifests, enable/disable with dependency checks (instance-wide, optionally per provider org), API gating (`module-disabled`), navigation gating, a modules admin page, and bootstrap presets (*Automation only*, *Service desk*, *Full PSA*). No toggleable modules exist yet; this lays the foundation so every module from Phase 5 on registers behind a toggle from day one.
- **Events outbox** + dispatcher skeleton.
- **Notifications** v0: in-app notifications + email channel, a real-time channel (WS/SSE with Valkey or PG LISTEN fan-out).
- Admin UI: users, teams, roles, org tree, auth providers, system settings.

**Exit criteria:** an admin can set up an MSP root and client orgs, configure Entra SSO, create roles scoped to orgs, and every action shows in the audit log. Security review of the auth flows completed. Authz tests cover inheritance and denial cases.

---

### Phase 2: Automation engine MVP

**Goal:** durable workflows that can be built on a canvas and run reliably.

- **HWF** (§6.2): Rust types, JSON Schema publication, validation (graph checks, reference resolution, type hints).
- **Expressions** (§6.3): minijinja environment, custom filters, typed evaluation, secret taint and redaction, sandbox limits.
- **Engine** (§6.4): runs/step_runs (partitioned), jobs queue with SKIP LOCKED, heartbeats, reaper, retries/backoff, timeouts, cancellation, payload spill to object storage, per-org concurrency limits, resume-from-failed-step.
- **Scheduler role**: leader election, cron/interval triggers, timers for `wait`.
- **Triggers**: manual, schedule, webhook (HMAC/token/basic auth, sync and async response modes), domain event.
- **Steps**: `http.request` (with SSRF egress policy), `transform`, `set_var`, `if`/`switch`, `foreach` (with concurrency), `parallel`/`join`, `try`/`catch`, `wait`, `subworkflow`, `return`/`fail`, `core.notify`.
- **Workflow lifecycle**: draft, publish (immutable versions), archive, version history and diff, run-as identity.
- **Canvas** (`packages/canvas`, SvelteFlow): node palette, connect/branch, auto-layout, node config panels generated from schemas, expression editor with autocomplete and preview, validation overlay, copy/paste, sticky notes.
- **Run experience**: test runs with pinned data, run-from-node, live run view (step status streaming), run history list with filters, step I/O inspector, re-run/resume, dead-letter view.
- **Organization variables** (§6.6) with inheritance and lock, including secret variables.

**Exit criteria:** a user builds a workflow on the canvas that receives a webhook, calls two HTTP APIs with retries, branches, loops, and notifies. Killing workers mid-run results in correct resumption with no lost steps (chaos test in CI). Load test: a sustained target throughput (e.g., 100 steps/sec on a modest single node) documented.

---

### Phase 3: Integrations, scripts, forms (extensibility)

**Goal:** connect to any system and let people (and technicians) trigger automations through forms.

- **OpenAPI import** (§7.1): parse 3.0/3.1 + Swagger 2.0 conversion, generate actions and auth schemes, overlay editor (rename/hide, pagination, rate limits, pollable lists), re-import with diff that keeps overlays.
- **Connections** (§7.2): encrypted credential instances, OAuth2 auth-code (PKCE) + client credentials + API key + basic/bearer, token refresh with distributed lock, health checks, org inheritance/sharing, the partner-credential + child-tenant pattern.
- **`integration.action` step** with schema-driven config UI, pagination helpers, rate limiting, idempotency headers.
- **Integration poll trigger** with cursor/dedupe state.
- **Script library + runners** (§6.9): `huxley-runner` gRPC service, `runner-pwsh` and `runner-python` images, sandbox hardening, credential injection, log streaming, versioned scripts with parameter schemas, the `script` step.
- **Callbacks**: `wait_for_callback` with signed single-use URLs.
- **Forms** (§6.8): form builder (since 2026-12-05 a visual designer laid out like the workflow editor), JSON-Schema renderer (`FormRenderer` in `packages/ui`), dynamic options from actions, conditional fields, validation, internal and public audiences, submissions linked to runs.
- **Approval / human task step** (in-app + email link).
- **Templates**: workflow and form templates, "use template" flow.
- **First integration packs**: Microsoft Graph (M365/Entra), Partner Center/GDAP, generic Webhook/HTTP, SMTP/email, Teams/Slack messaging. (Since ADR-118 these aren't built into the binary: Huxley publishes them in its pack registry from the monorepo's `packs/`.)

**Exit criteria:** import a third-party OpenAPI spec and run its actions within minutes without code. A technician-facing "Create M365 User" form runs end-to-end against a test tenant using a PowerShell or Graph step. Third-party security review of the runner sandbox and SSRF controls.

**→ Release M2: Huxley Automate Alpha**

---

### Phase 4: Datasets, MCP, AI, workflows-as-code, packs

**Goal:** finish the automation platform. Data, AI-assisted building, code-first workflows, shareable packs.

- **Datasets** (§9): definitions, typed managed tables + DDL migrations, sync system workflow (full/incremental/upsert), per-descendant-org syncs, `dataset.query`/`dataset.upsert` steps, `lookup()` in Jinja, dataset browser UI, admin read-only SQL console.
- **AI provider layer** (§10.1): BYOK provider abstraction (Anthropic, OpenAI, Azure OpenAI, OpenAI-compatible), per-org config and inheritance, budgets, call logging, `ai.prompt`/`ai.classify`/`ai.extract` steps. (Embeddings + pgvector moved to Phase 5, where their first consumer is.)
- **MCP server** (§10.2): Streamable HTTP + stdio, OAuth 2.1 + PAT auth, automation tool group, workflows exposed as `mcp_tool`, drafts-only + human publish.
- **AI assistant** (§10.3) v1 in the web app: workflow building, debugging failed runs, and Q&A over platform data within the user's permissions.
- **Workflows-as-code** (§6.7): `huxley workflows` (validate/test/push/pull/diff/run), fixtures-based tests, YAML code view in-app with canvas round-trip. Git sync was finished later (ADR-116, 2026-12-02): what's published, of every kind, is committed to the organization's repository on GitHub, GitLab, Gitea, Forgejo, Bitbucket Cloud or Azure DevOps, directly or through a pull request; changes come back through CI and `huxley sync`.
- **Packs** (§6.6): `.hxpack` format, signing, import/export/upgrade, install review UI (shows egress domains, scripts, permissions), and moving built-in integrations into packs. Added 2026-12-05:
  - each item's contents can be read in the review before installing (a workflow on the canvas, a form as it'll look, every file)
  - pack workflows arrive published, with every trigger but `manual` switched off, filed under `Packs/<pack name>`
  - upgrades keep the installer's overlay, unpublished drafts and form/snippet settings unless they choose the pack's; show each item's changes as a diff and whom they break; warn about downgrades and signer changes; list removed items to archive; and drop tags the new version no longer gives
  - an installed pack says when a newer version is offered, and the last five versions are kept to roll back to
- **Runner `js`** (Node.js; Deno was the first choice, but its team announced the end of its development in October 2026).
- **Docs site** v1 at docs.usehuxley.io: concepts, tutorials, integration and pack authoring guide, HWF reference. HWF JSON Schema published at `usehuxley.io/schemas/hwf/v1.json`.

**Exit criteria:** an external MCP client (e.g., Claude Code with the user's own key) can build, test, and submit a working workflow draft. A Git-synced repo can publish workflows through CI. A dataset of M365 users for every client org syncs on schedule and appears in a form dropdown.

**→ Release M3: Huxley Automate Beta**

---

### Phase 5: Service desk core

**Goal:** a usable ITIL-aligned service desk built on the engine.

- Every module in this phase (`crm`, `servicedesk`, `workforce`) registers through the module registry and ships with a CI job that runs the suite with the module off, so *Automation only* installs stay healthy.
- **CRM base** (§8.1): companies (client orgs), sites, contacts, contact ↔ company links, client 360 view shell.
- **Ticketing** (§8.2): ticket types (Incident, Service Request; Problem/Change stubbed), configurable status workflows, service queues + membership, priority matrix, notes (public/internal), time entries, attachments, parent/child/related, merge, templates, canned responses, bulk edit, saved queue views, My Work, collision/presence indicators.
- **SLA engine**: policies, business-hours calendars and holidays, pause statuses, clocks driven by the scheduler, warning and breach events, SLA display everywhere.
- **Mailbox ingestion** (§8.4): M365 (Graph delta + subscriptions) and IMAP (IDLE/poll) mailboxes, "Poll mailbox" + "Email to ticket" system workflows, threading, contact matching, loop/auto-reply protection, outbound replies via Graph/SMTP.
- **Workforce base** (§8.15, `workforce` module):
  - The skills catalog (levels) and people's skills (self-assessed or verified).
  - The certification catalog and people's certifications (expiry, credential, evidence). `certification.expiring` and `certification.expired` events, with a reminder workflow.
  - Skill and certification requirements on queues and ticket types, and a skills matrix view.
  - Working schedules and time off (approved through the approval step).
  - Work types for non-ticket time entries.
- **Assignment/dispatch** system workflows: round-robin, load-balanced, skill-based (skill requirements weighed, required certifications as hard constraints, people away or off-hours skipped). Dispatch calendar v1.
- **Client 360 Actions panel**: forms flagged `action` with automatic context injection (org/contact/asset/ticket). Ticket macros run workflows.
- **`core.*` actions** for tickets, contacts, companies. Domain events for all of them.
- **Command palette + global search** (Postgres FTS + trigram).
- **Embeddings + pgvector** (moved from Phase 4, decided 2026-11-25): pgvector stays optional (semantic features switch off without it); an embeddings call in `huxley-ai` (OpenAI, Azure OpenAI, OpenAI-compatible, Voyage) with its own provider setting, since Anthropic has no embeddings API; semantic ticket search alongside FTS as the first consumer. Knowledge-base search (Phase 6) and similar tickets (Phase 8) build on it.
- **Notifications** expanded: ticket assignment/update rules as system workflows, Teams/Slack channels.

**Exit criteria:** a small MSP can run day-to-day support in Huxley. Email in → ticket → triage to queue → SLA tracked → technician works it from My Work, runs a "Reset MFA" Action from the client view, replies by email → resolves. All automation is visible as system workflows.

---

### Phase 6: CMDB, knowledge, contracts, warranties

- **Assets/CIs** (§8.5): CI types with custom schemas, lifecycle, relationships, **dependency map** (SvelteFlow) with impact analysis, asset tab in client 360, link assets to tickets.
- **Dataset → asset mapping rules** (match keys, merge policy, field provenance).
- **First RMM integration pack(s)** (design §6.9, §7.3): device discovery, plus script and job execution actions so workflows can run scripts on customer networks through the RMM. Example system workflow: "Run script on device and attach output to ticket".
- **Knowledge base**: articles, versions, review/approval workflow, visibility levels, ticket linking, FTS + semantic search.
- **Client documentation** area + optional credential vault (audited reveals).
- **Agreements/contracts** (§8.7): types, coverage rules, rate cards, SLA binding, time-entry coverage evaluation, renewal events.
- **Timesheets** (§8.15):
  - Periods, weekly by default.
  - Submit → review by lead or approver (the approval step) → approve or reject with comments. Approved timesheets lock their entries; reopening is audited.
  - Reminder workflows for missing or late timesheets and under-logged days.
  - An option to bill only approved time, and a payroll export.
- **Warranties**: per asset, vendor lookup workflow (Dell/Lenovo/HP packs), expiry events.
- **Product catalog** (basic; needed by agreements and later by inventory/CPQ).
- **Workflow folders** (added 2026-11-25, at the user's request):
  - **Folders:** per organization, nestable, to organize the Workflows list. A workflow is in one folder, or none (unfiled, at the top level). Keeping folders (create, rename, move, delete) needs `workflow:write` there (there's no `workflow:manage`). Deleting a folder moves its contents to its parent; it never deletes workflows.
  - **The System folder:** made by Huxley in an organization when a built-in pack first installs workflows there (so clients without any don't get an empty one). It can't be deleted, renamed or moved.
    - It holds the workflows installed from Huxley's built-in packs (their installs are recorded in `pack_installs`): new installs go there automatically, and existing ones are moved there by a migration.
    - It holds only those: your own workflows can't be moved into it, and system workflows stay in it. System workflows can still be published, paused and edited as today.
  - **Other packs:** a third-party pack's items go into `Packs/<pack name>` (since 2026-12-05; before, a top-level folder named after the pack), created if needed, which can then be renamed, moved or deleted like any folder.
  - **Every kind** (2026-11-28): forms, scripts, snippets and datasets have folders too (`/api/v1/folders?kind=`, which replaced `/workflow-folders`), and built-in packs file into `System/<pack name>`. Counts include subfolders.
  - **Tags** (2026-12-03): workflows, forms, scripts, snippets and datasets carry shared tags, edited on each item's page and travelling by name through packs and Git sync.
  - **The Workflows list** shows the folder tree beside the list, with counts. Search and status filters cover every folder. Moving workflows works one at a time or in bulk.
  - **API:** `/api/v1/folders?kind=workflow`, a workflow's `folderId`, and a `folderId` filter on the workflow list. (Done.)
  - **Workflows as code** keep the folder path: `pull` writes into folders, `push` files workflows by their folder. (Done.)

**Exit criteria:** assets sync from an RMM, map into CIs with relationships, and render in the dependency map. Time entries on tickets correctly evaluate as covered or billable under an agreement. A technician's weekly timesheet is submitted, rejected with a comment, corrected, approved and locked, and only its approved time reaches a billing preview.

**→ Release M4: Service Desk Alpha**

---

### Phase 7: Client portal, reporting foundation, TypeScript SDK

- **Portal app** (§8.13): white-labeling (logo, colors, custom domain), portal auth realm (magic link/password + MFA, client OIDC by domain), portal RBAC roles, company-admin contact management.
- Portal features: tickets (view/create/comment), service catalog (portal-audience forms), KB, assets, approvals.
- **Semantic data layer** (§8.12): data source catalog for core entities + datasets, structured query spec → SQL compiler with authz filters, cost limits, caching, read-replica routing.
- **Widget renderer** (`packages/widgets`) shared by web and portal. Prebuilt dashboards (service desk overview, SLA performance, technician utilization, client overview, and **time and utilization**: billable %, hours by client/agreement/work type, overtime and under-logging, estimate vs actual).
- **HWF v1 stabilization + TypeScript SDK** (design §6.7, ADR-016):
  - **Why here:** by this point the engine has been used for real by the system packs behind service desk, email, SLA, CMDB, and contracts (Phases 5–6), so HWF has settled. Building the SDK earlier would mean chasing format changes. Building it later would delay the code-first audience and community pack authors.
  - Freeze HWF `usehuxley.io/v1`, with a compatibility policy for later additions.
  - `@usehuxley/sdk` (`packages/sdk`): typed builders for steps, control flow, triggers, inputs, and forms. Typed Jinja reference helpers.
  - `huxley workflows codegen`: generates TS types for an instance's installed integrations and actions.
  - `huxley workflows build`: deterministic TS → HWF compilation, integrated with `test`, `push`, and Git sync.
  - Rewrite a few built-in packs in TS as reference examples. SDK docs and a starter template repo.

**Exit criteria:** a client contact logs in via their own Entra tenant, sees only their company's permitted tickets and assets, submits a service-catalog form that runs a workflow, and views a published dashboard. A workflow written with `@usehuxley/sdk` against generated integration types compiles to HWF, passes `huxley workflows test`, publishes via Git sync, and opens correctly on the canvas.

---

### Phase 8: AI ticket intelligence, customer experience, report builder

- **AI features as system workflows** (§8.8): sentiment analysis, triage (suggest/auto modes, including the skills a ticket needs), dispatch recommendations (skills, certifications, availability, load, history and client familiarity, with reasons), skill-gap insights (unqualified work, expiring certifications), ticket insights (summary, entities, similar tickets, KB and Action suggestions), auto-documentation (resolution notes, KB drafts into review, draft time entries for timesheets).
- Assistant v2: context-aware on tickets and client views, service desk + clients/assets MCP tool groups.
- **CSAT** (§8.9): surveys on resolve, email one-click + portal, sampling rules.
- **NPS** campaigns.
- **Client health score**: configurable model, score + trend + reasons, `client.health_declining` event + default account-manager workflow.
- **Widget/dashboard/report builder** UI, scheduled reports, CSV/XLSX/PDF export, **publishing workflow** (submit → approve → publish to roles/orgs/portal).

**Exit criteria:** AI triage accuracy measured on a labeled sample set (target set during the phase). A declining-sentiment client is flagged with explanations. A user builds a dashboard, submits it, and after approval it appears for a team and in the client portal.

**→ Release M5: Service Desk Beta**

---

### Phase 9: Change, problem and project management

- **Change management** (§8.6): change types (standard/normal/emergency), risk questionnaire, affected CIs from the dependency map, approval policies/CAB using approval steps (including client approvers via portal/email), change calendar, freeze windows, conflict detection, PIR.
- **Problem management**: problem records, linking incidents, known errors, root cause, workaround → KB.
- **Project management** (§8.14):
  - Projects linked to company/agreement/opportunity.
  - Phases, tasks, milestones, and dependencies. Project tasks are tickets (*Project Task* type) that appear in My Work.
  - Project templates with attached workflows.
  - List, board, timeline/Gantt, and calendar views.
  - Resource capacity planning shared with the dispatch calendar, matching task skill requirements to people (§8.15).
- **Code editor** (§6.7): one shared CodeMirror 6 component in `@usehuxley/ui` replaces the plain text boxes wherever code is edited:
  - **Where:** script source and parameters, step expression fields, the workflow YAML view, templates and canned responses, JSON Schemas (forms, datasets), integration overlays.
  - **Languages:** PowerShell, Python, JavaScript/TypeScript, YAML, JSON, Markdown and Jinja, each loaded on first use.
  - **Completion:** expression completion from the workflow's context (`inputs`, earlier steps' outputs, `vars`, `trigger`, organization variables, filters and functions), script parameters, and HWF step types and fields from the JSON Schema.
  - **Diagnostics:** inline, from the server's own validators (HWF, expressions, JSON Schema), with hover docs and an expression preview against the last test run.
  - **Fits the app:** themed from the design tokens (light and dark), read-only and diff modes for version history and pack upgrades, and keyboard-escapable.
- **Calendar sync** (§8.15), so dispatch, scheduling and capacity planning use when people are actually free:
  - Microsoft 365 and Google Workspace connections (tenant-wide consent or per person), plus read-only ICS feeds.
  - Free/busy blocks per person, kept current by push notifications with delta sync as the fallback. Private events are stored as *Busy*.
  - Dispatched appointments and scheduled project work written back to the person's calendar (opt-in), and kept in step when work moves or is cancelled.
  - Dispatch, the dispatch calendar and capacity planning treat busy and out-of-office time as unavailable. Booking over a busy block is flagged, and later calendar changes that conflict with booked work raise `calendar.conflict`.
  - Hour/cost budgets vs actuals from time entries, plus budget threshold events.
  - Billing method settings (fixed fee, milestone, T&M, not-to-exceed) for use in Phase 11.
  - Scope change requests with client approval.
  - Portal project view.
  - Scheduled, AI-drafted status reports.

**Exit criteria:**
- A high-risk normal change routes to CAB, shows impacted CIs, respects a freeze window, and is approved by a client approver in the portal.
- A client onboarding project created from a template:
  - assigns tasks across technicians, who see them in My Work
  - shows budget burn from time entries
  - fires a budget threshold event
  - displays milestone status in the client portal
- Editing a script or an expression uses the code editor:
  - PowerShell highlighting and parameter completion in a script
  - completion of an earlier step's output fields in a step's expression
  - an invalid expression flagged inline, with the same message the API gives
- A technician's Microsoft 365 meeting:
  - blocks that time in the dispatch calendar, and dispatch won't book over it
  - an appointment booked for them appears in their Outlook calendar, and moves when it's rescheduled in Huxley

---

### Phase 10: Sales, CPQ, inventory and procurement

- **Leads → opportunities** (§8.10), pipeline stages, kanban + list, win/loss.
- **Activities & communications**: tasks, calls, meetings, email logging (mailbox sync + BCC address).
- **Forecasting**: weighted pipeline, categories, quotas.
- **CPQ**: quote builder, bundles, distributor pricing via integration packs (Pax8/Ingram/TD SYNNEX), margin rules, recurring vs one-time, options, branded PDF templates, versioning, client acceptance page with e-signature + audit trail.
- **Inventory** (§8.7): warehouses/locations, stock levels, serial/lot tracking, movements, allocation to tickets/projects, reorder alerts.
- **Purchase orders**: vendors, POs (consolidated by vendor from sales orders, or manual), approval, receiving into inventory, partial receipts.
- **Sales orders**: from accepted quotes → generate POs → receive → allocate/fulfill → hand-off to agreements (recurring lines), projects (create from template), and invoice generation.
- **Internal quote review and approval** before a quote is sent to the client (§8.10):
  - customizable rules for when review is needed and who reviews (total, margin, discount, categories, new clients, any field)
  - the approval as a built-in pack workflow on the approval step, so chains, levels and escalations are editable
  - a review thread with whole-quote and line comments, `@mentions` that notify, and resolvable threads
  - approve, request changes or reject, with a diff on resubmission
  - sending blocked until approved, unless overridden with permission (audited); events at each step
- **Presales scoping for projects** (§8.10), a workspace on the opportunity that assists the final quote:
  - **Discovery:** notes, transcripts, uploaded documents, the client's CMDB environment, and similar past opportunities and projects (by meaning).
  - **Scope of Work builder:** sections from templates, with AI drafts that cite their sources and turn gaps into open questions. Versioned, and attached to and signed with the quote.
  - **Work Breakdown Structure generator:** phases, tasks and milestones with hours by role and low/likely/high estimates, grounded in project templates and past projects' logged hours. Contingency by risk, and every deliverable mapped to tasks.
  - **Bill of Materials generator:** lines driven by quantities from the client's environment (users, sites, devices), matched to the catalog with distributor pricing, alternates and end-of-life warnings.
  - **Quote assembly:**
    - WBS hours × rate card become labour lines, per billing method; the BOM becomes product lines under the margin rules
    - consistency checks before sending
    - on a win, the WBS becomes the project and the BOM feeds the sales order and POs
  - Estimates are compared with actuals when the project closes, to improve the next WBS.
- Sales dashboards and reports.

**Exit criteria:**
- Opportunity → quote → client e-accepts in the portal → sales order → POs to vendors → receive into stock → allocate and fulfill. Recurring lines create or update an agreement, and an onboarding project is created from a template.
- A quote under its margin floor needs review:
  - it can't be sent
  - a reviewer, @mentioned in a line comment, requests changes
  - the resubmission shows what changed
  - once approved, it goes to the client
- A firewall replacement opportunity is scoped:
  - AI drafts the SOW from discovery notes and the client's CMDB, citing its sources
  - the WBS is drafted from it with estimates grounded in past projects
  - the BOM is drafted with quantities from the client's sites and devices
  - the sales engineer edits all three and assembles one quote (labour from WBS hours × rates, products from the BOM)
  - on acceptance, the project is created from the WBS and the BOM lines feed the sales order

**→ Release M6: Operations Suite**

---

### Phase 11: Invoice generation and accounting sync

- **Invoice generation** (§8.11). Sources:
  - Time entries, evaluated for agreement coverage.
  - Expenses.
  - Project billing: fixed fee, milestone, T&M, not-to-exceed.
  - Sales order lines.
  - Agreement recurring charges, with proration and dataset-driven usage quantities.
- **Billing runs**: generate drafts → review (edit lines, hold, PDF preview) → approve → sync. Billed sources are marked to prevent double billing. Unbilled work-in-progress view.
- **Internal invoice approval** (§8.11): no invoice goes to a client, the accounting system or any other integration until approved. It uses the same review model as quotes: customizable rules, the approval as an editable workflow, review threads with line comments and `@mentions`, approve, request changes or reject with a diff, and an audited override. Billing runs can be approved in one pass, with exceptions flagged.
- **Accounting sync packs**: QuickBooks Online and Xero first, built as integrations, with the sync as a system workflow so other platforms can be added. Includes:
  - A mapping UI (companies ↔ customers, products/work types ↔ items, tax codes, classes/tracking categories).
  - Per-invoice sync status, an error queue, and retry.
  - Credit memos for corrections.
- **Status back-sync**: paid, balance, and overdue status pulled from the accounting system onto companies. Feeds the client portal, client health, and optional credit-hold events.
- Portal: invoice list with synced status and links to the accounting system's view/pay page.
- Finance dashboards: billed vs unbilled, agreement and project profitability, technician utilization vs billable.

**Exit criteria:**
- A monthly billing run for a set of clients produces correct invoice drafts, verified against fixture scenarios covering agreements, overages, project milestones, and product sales. The invoices sync to QuickBooks Online and Xero sandboxes with correct customer, item, and tax mappings, and payment status flows back into Huxley.
- An invoice changed by hand needs approval: it isn't sent or synced until a reviewer approves it, and comments and @mentions on its lines reach the people named.

---

### Phase 12: Expenses

- **The `expenses` module** (§8.16):
  - expense entries with categories, receipts (AI reads the amount, date and vendor for the person to confirm), tax, billable and reimbursable flags
  - mileage at configurable rates
- **On tickets and projects:**
  - expenses logged against an in-progress ticket, a project (a phase or task), a client, or internally, shown beside time
  - billable expenses have markups and are evaluated against agreement coverage
  - project cost budgets and burn include expenses
- **Reports and approval:** expense reports to the person's lead or approver through an approval workflow, with comments, change requests, policy flags (over limit, no receipt), and locking once approved.
- **Reimbursement:** marked paid, exported, or synced to the accounting system as bills or expense claims through the accounting packs.
- **Billing:** approved billable expenses become invoice sources in billing runs, marked billed once invoiced.
- **Card transactions:** imported (CSV or integrations) and matched to entries.
- Events for automation; expense dashboards (by person, client, project, category).

**Exit criteria:**
- A technician logs mileage and a parts receipt (read by AI, confirmed) against an in-progress ticket, and a hotel against a project.
- Their lead approves the report.
- The reimbursable items are synced to the accounting sandbox as an expense claim.
- The billable ones, marked up, appear on the client's next invoice draft, and the project's cost burn includes them.

---

### Phase 13: Scale, hardening, migration, 1.0

- **Scale/HA**: Helm chart with KEDA autoscaling, worker pools by job class, PgBouncer, read replicas, partition maintenance automation, retention jobs, published performance benchmarks for small/medium/large reference sizes.
- **Deployment templates**: DigitalOcean (App Platform/DOKS + managed services, Marketplace image), Azure (Container Apps + Flexible Server + Key Vault, Bicep/Terraform).
- **Security**: external penetration test, ASVS L2 gap review, threat model refresh, SIEM audit streaming, SCIM provisioning.
- **Post-quantum cryptography (ADR-120)**, before the API freeze:
  - PQ1: TLS on aws-lc-rs with X25519MLKEM768 for every connection, the ALB's post-quantum policy, and a deployment checklist. Done.
  - PQ2: hybrid Ed25519 + ML-DSA-65 pack and registry signatures, trusted by fingerprint, with the published registry re-signed. Done.
  - PQ3: rotation for the runner CA, and a CA lifetime cut from ten years to two. Done: the CA rotates yearly by itself (or `huxley admin rotate-runner-ca`), runners get the CA bundle when they renew, and the gateway refreshes its certificate and trust without a restart. Post-quantum runner certificates follow once rustls and webpki can verify them.
- **Huxley agent**: moved to its own Phase 15 (ADR-123).
- **Observability**: production Grafana dashboards and alert rules in `deploy/observability/`, tail-sampling collector config, Azure Monitor wiring in Azure templates.
- **Community**: public pack registry, pack authoring docs, contribution guidelines for integrations.
- **API stability**: freeze `/api/v1`, deprecation policy, semantic versioning, upgrade guides.
- Accessibility audit (WCAG 2.2 AA), i18n framework with first community translations.

The API freeze, the accessibility audit and the i18n framework run last, after Phases 14 and 15, since they cover every screen and API.

**Status (2026-12-05).** Done: Helm with KEDA, worker pools by kind and PgBouncer; retention; benchmarks (`docs/performance.md`); Terraform for AWS, Azure and DigitalOcean, and Packer marketplace recipes (not published); threat model and ASVS L2 review, SIEM audit streaming, SCIM; webhook replay protection, breached-password checks, attachment malware scanning, prompt-injection guards; backup and restore drills in CI; dashboards and alert rules; the pack registry (live at packs.usehuxley.io, opt-in) with authoring docs and contribution guidelines; PQ1–PQ3. Valkey left the stacks (ADR-090). Left: the external penetration test (the kit is in `security/pentest`; it now covers the agent too) and the held items above.

---

### Phase 14: Advisory (vCIO/vCISO) and GRC

Two modules, `grc` (§8.18) and `advisory` (§8.17). GRC comes first, because advisory reviews draw on its controls, risks and posture.

- **Frameworks and controls:**
  - framework import from OSCAL and CSV/JSON, distributed as packs
  - built-in NIST CSF 2.0, SP 800-53 (with its baselines), SP 800-171 Rev. 3, and the HIPAA Security Rule (CMMC 2.0, which uses SP 800-171 Rev. 2, once a machine-readable source exists)
  - the MSP's control set, mapped across frameworks
- **Compliance programs:** frameworks in scope per org, applicability and the Statement of Applicability, control status, and the shared responsibility matrix signed off in the portal.
- **Evidence:**
  - manual evidence with validity periods
  - automated control tests as scheduled workflows or dataset queries, with built-in tests for M365, Entra ID and Intune
  - evidence requests to clients through the portal
- **Assessments:** self-assessments and audits with findings tracked as POA&M items; questionnaires (cyber insurance, security reviews) pre-filled from controls with cited AI suggestions; time-limited auditor access; posture scores and snapshots.
- **Risk:** the register, configurable matrices, inherent and residual scores, treatments, client risk acceptance through an approval with expiry, review intervals, heat map.
- **Policies and vendors:** the policy library, versions with approval, portal publishing and attestations; vendor assessments and documents with expiry.
- **Advisory foundations:** client profiles, stakeholders and service tiers; the standards library pack; alignment reviews with automatic checks; the alignment score feeding client health.
- **Planning:**
  - recommendations and initiatives, with client decisions in the portal
  - the roadmap, technology budget with scenarios and actuals, and asset lifecycle forecast
  - approved initiatives become an opportunity and quote, a project, or tickets
- **Business reviews (QBR/EBR):**
  - cadence by tier, templates per audience (QBR, EBR, security review)
  - assembled from live data and frozen at delivery
  - AI executive summary with citations
  - scheduling against calendars
  - presentation mode, PDF and portal page
  - decisions, action items and follow-up
- Advisor and compliance dashboards, and report builder data sources for both modules.

**Exit criteria:**
- A healthcare client gets a HIPAA Security Rule program:
  - applicability is set, and the shared responsibility matrix is signed off by the client in the portal
  - its MFA control also counts for the client's NIST CSF 2.0 profile
  - a nightly M365 MFA test records evidence, and a failure opens a ticket
  - a self-assessment produces findings that are tracked as POA&M items
- A risk the client won't fund is accepted by their named contact in the portal. The acceptance is recorded, and the risk comes back for review when it expires.
- A quarterly review is created on the client's cadence, with prep tasks:
  - it assembles the quarter's service, health, alignment, compliance, risk, roadmap and budget data
  - AI drafts the executive summary, citing that data, and the vCIO edits it
  - the vCIO presents it, and the client approves a recommendation, which becomes an opportunity and quote
  - the action items carry into the next quarter's review
- The MSP runs its own compliance program on the same module, for its own audit.

Then Phase 15.

---

### Phase 15: Huxley agent

An optional first-party endpoint agent (design §6.10, ADR-117, ADR-123) for Windows, macOS and Linux. Integrations stay the default way to work inside customer networks. Moved before 1.0 on 2026-12-06 so the one external pen test covers it. The rule for every slice: compromising the Huxley server alone must not be enough to run code on an endpoint. Everything ships behind a feature flag, off by default. Cryptography follows §6.10.3.8: hybrid always, CNSA 2.0 parameter sets where both ends are Huxley's.

- **A0: threat model and specs.**
  - STRIDE threat model per component (agent, gateway, signing flows, update channel) in `docs/agent-threat-model.md`.
  - Key hierarchy and wire formats (policy, approval statements, task envelopes, sealed secrets), with test vectors.
  - `huxley-agent-crypto`: the suites (`ed25519+slh-dsa-sha2-256s`, `p384+slh-dsa-sha2-256s`, `ed25519+ml-dsa-87`, `webauthn+ml-dsa-87`, `x25519+ml-kem-1024`), signed objects with domain labels, fingerprints, and an offline WebAuthn assertion verifier that doesn't link OpenSSL. Shared by the agent, the gateway, the worker and the CLI.
  - Check that the RMM packs' script and job actions (run script, get job, get output) have exactly the shape the Huxley Agent integration uses.
- **A1: inventory, no code execution.**
  - `huxley-agent-gateway` as its own service, DB role and CA (P-384, separate from the runner CA). Enrolment tokens, pending approval and auto-approval rules, 7-day certs, revocation, clone detection. TLS with X25519MLKEM768 only.
  - `huxley-agent` for all three OSes: unprivileged network process, privileged core with no network (Landlock + seccomp on Linux, service-SID firewall rule on Windows), hardware-backed identity keys where available, a sealed hybrid KEM key.
  - Packages: MSI, `.pkg`, `.deb`/`.rpm`/tarball, built and tested in CI with test keys. Per-org config passed next to the binary (MSI properties, MDM profile, config file), never built into it. Settings → Agents with install commands.
  - Inventory to the CMDB as another source. Local hash-chained audit log (SHA-384). Portal visibility for clients.
- **A2: signed script execution.**
  - Org root key setup in both custody modes (offline hardware with at least two keys and an optional Shamir backup; or KMS), with ceremonies in the `huxley` CLI only. Signed policy, rotation.
  - Hybrid approvals: passkey assertion + ML-DSA-87 unlocked by the passkey's PRF; optional quorum. Dispatch key and task envelopes. Typed parameters passed as data; secrets sealed to the device.
  - Capability ceilings (inventory by default when unset), lowered remotely, raised only locally or by root-signed policy.
  - Huxley Agent integration: `run_script`, `get_job`, `get_job_output`, `wait_for_job`, `get_inventory`, `list_devices`, and the agent triggers.
  - Blast-radius guard (25 devices or more than one client), sliding-window counts, standing approvals for scheduled workflows.
  - Client controls in the portal: run history, lower ceilings, turn off ad-hoc, co-approval rules.
- **A3: updates and own signing.** TUF with hybrid keys (extend `tough` or implement the client side of the spec), rollout rings, version pinning, detached release signatures, `huxley agent verify` and `huxley agent sign` for implementors' own code-signing certs.
- **A4: ad-hoc scripts, CLI approvals and GRC.** Ad-hoc scripts with a passkey per run, client co-approval, `huxley agent approve` and policies that require it, GRC evidence hooks.

Needs from the project owner, before release rather than before building: a Windows code-signing cert (e.g. Azure Trusted Signing), an Apple Developer ID, the offline TUF root ceremony for Huxley's release root, and the external pen test.

**Exit criteria:**
- A Windows, a macOS and a Linux device are enrolled with a token, approved, and show up in the CMDB with their inventory.
- A script approved by one technician's passkey runs on a device from a workflow, and its output comes back as step output.
- With the database and dispatch key in an attacker's hands (simulated), an unapproved script, an approved script outside its scope, an approval with only one valid half, and a replayed envelope are all refused by the agent and show up as `agent.task_rejected`.
- A device installed with the `inventory` ceiling refuses every script, whatever the server sends.
- A client lowers the ceiling of its devices in the portal, and the next run is refused.
- An agent refuses a gateway that offers only classical key exchange, and an update whose TUF metadata is missing either half of a signature.

Then the held Phase 13 items: the `/api/v1` freeze and deprecation policy, the accessibility audit, and the i18n framework.

**→ Release M7: Huxley 1.0**

---

### Beyond 1.0 (candidates, not scheduled)

| Candidate | Notes |
|---|---|
| **PSA/documentation importers** | ConnectWise PSA, HaloPSA, Autotask, IT Glue/Hudu, delivered as packs. |
| **Chat and phone intake** | Teams chat, live chat widget, telephony (3CX, RingCentral, etc.) as ticket intake channels. Workflows and webhooks can bridge these before then. |
| **Agent OpenRC** | Alpine/OpenRC support, if asked for (design §6.10.11). Relays were built on 2026-12-23 (ADR-138). |

## 4. Cross-cutting tracks (run continuously)

| Track | Ongoing work |
|---|---|
| **Security** | Threat model updates per phase, dependency audits, secret-handling reviews, fuzzing of parsers (OpenAPI, email, HWF, Jinja). |
| **Reliability** | Chaos tests for the engine (worker kill, DB failover, Valkey loss), soak tests, backup/restore drills. |
| **Observability** | Every new component and background job ships with OpenTelemetry spans, metrics, and log correlation. Dashboards and alerts are updated alongside features. |
| **Performance** | Benchmarks in CI for the engine and key queries; regression alerts. |
| **UX/design** | Design system growth, usability reviews per module, keyboard-first parity. |
| **Docs** | User docs, admin/deployment docs, API reference, ADRs, examples. |
| **Packs** | Grow the built-in integration and workflow library alongside each module. |

---

## 5. Testing Strategy

| Level | Approach |
|---|---|
| Unit | Rust `#[test]` + `nextest`; Vitest for TS/Svelte components |
| Integration | Real PostgreSQL and Valkey via testcontainers; API tests against the running router |
| Authz | Table-driven permission tests per endpoint (allowed/denied/filtered), plus property tests on inheritance |
| Engine | Deterministic tests with fake clock + fault injection (kill/restart mid-step), idempotency checks |
| Contract | Generated API client compile checks; OpenAPI diff in CI to catch breaking changes |
| E2E | Playwright across web + portal for the main flows of each phase |
| Integrations | Recorded HTTP fixtures (VCR-style) + optional live sandbox tests (M365 dev tenant) on a schedule |
| Security | `cargo-audit`, `cargo-deny`, ZAP baseline scan on the compose stack, fuzzing (`cargo-fuzz`) |
| Performance | k6/Goose load tests for API and engine throughput |

---

## 6. Where things stand (2026-12-07)

Phases 0–14 are built and merged: the automation platform and every module through advisory and GRC. Phase 15, the Huxley agent, is built through A4 (below). Nothing is released yet; there are no tags, published images or listings until the project owner decides.

**Added along the way**, beyond the phases above:
- Snippets (ADR-113), interface changes and pack origins (ADR-114), knowledge templates (ADR-115).
- Git sync for every kind on six Git hosts, and `huxley sync` (ADR-116).
- Integrations as registry packs (ADR-118), the first-run setup wizard (ADR-119), post-quantum cryptography (ADR-120), system email set up in the database (ADR-121).
- Drafts and published versions for forms, scripts and snippets (ADR-122).
- The Workbench redesign: lists, the workflow editor, then the same editor layout for forms (with a visual form designer), scripts and snippets.
- Pack review and upgrade safety (Phase 4 above).
- Workflows calling tools on external MCP servers, added as integrations (`mcp.call`, ADR-137).
- Storage buckets and blobs: S3, S3-compatible and Azure Blob storage as integrations, with `storage.*` steps (ADR-142).

**Before 1.0:**
1. **Authorization fixes** from the 2026-12-05 audit (one-off checks that are missing or too loose). Do these first; they don't wait for 1.0 (done: #346):
   - **Dispatch board** (`GET /dispatch/board`): any signed-in staff user gets every queue member's schedule, time-off kind and calendar blocks (with titles where an organization keeps them), read in system scope. Reject callers without `ticket:read`, limit people to queues in scope, and show event titles only to the person and dispatchers (as §8.15 says).
   - **Privilege escalation through custom roles:** granting a role checks only `role_assignment:manage`, so a custom role holding it can grant Admin (even to its holder). Allow granting only roles whose permissions the granter holds there (owners excepted). The same rule for `service_account:manage`: a token for a service account can't carry more than its creator holds.
   - **Advisory reads past module permissions:** the client budget returns invoiced totals, agreement amounts and assets, and business-review metrics read tickets, under `advisory:read` alone. Leave out each part the caller can't read (`billing:read`, `agreement:read`, `asset:read`, `ticket:read`).
   - **Smaller ones:** ticket types, the priority matrix and SLA policies need any signed-in user only (require `ticket:read`); editing or deleting your own time entry skips `ticket:write`; dataset rows are read and deleted in the caller's general scope, not where they hold `dataset:read`/`dataset:manage`; workforce reads accept `workforce:read` granted at any organization although it's an instance permission; quote and invoice comments need only read; your own expenses and reports drop out of lists in organizations where you also hold `expense:read`/`expense:approve`; webhook runs keep custom secret headers and `?token=` query values in clear in `trigger.headers`/`trigger.query` (redact the trigger's configured auth header and parameter).
   - **Decided (2026-12-05):** whether a purchase order's submitter may approve it becomes a setting; saved assistant conversations don't stay readable once the permissions behind their tool results are gone; `audit:read` becomes grantable per organization (each sees its own organizations' events).
2. **Conditions and field-level permissions**, decided and built before the API freeze, since stripping fields changes response shapes. The audit found nothing general: no conditions, no field stripping (one-off "your own" rules exist for expenses, time entries, timesheets, portal tickets and devices, change approvals and risk acceptances). Candidates, each to confirm with the project owner:
   - **Decided (2026-12-05):** costs and margins get their own permission, and so do time-off reasons (kind and notes). No conditions for now. The rest of the candidates stay open.
   - **Sensitive fields** behind their own permissions, stripped from API responses, exports, analytics sources and MCP/assistant results alike: costs and margins (product `cost`, quote line `unitCost` and totals' cost and margin, sales and purchase order and stock movement `unitCost`), project budgets (`feeAmount`, `costBudget`, `expenseCost`), internal ticket notes (today every `ticket:read` holder, including Read-only, sees them), time-off kind and notes, and vault items' username, URL and notes (the secret already needs `vault:reveal`). Optionally a "sensitive" flag on custom fields.
   - **Conditions:** tickets only in queues the user belongs to; opportunities the user owns; runs of workflows the user can edit; assets with a tag. None wanted for now (2026-12-05).
   - **The engine:** core actions in workflows checked against the run's identity (§11.1; today the engine records the actor but doesn't authorize), and the explainer extended to say why for a specific record, a module turned off, or a token's scopes.
   - **Cedar or not:** if conditions stay few and simple, record in ADR-006 that plain matching plus a condition table is enough; otherwise Cedar takes over behind `Principal::can_at_path` as planned.
3. The `/api/v1` freeze, deprecation policy and upgrade guides, with a breaking-change check in CI (held until just before 1.0, so pre-1.0 changes stay cheap).
4. The accessibility audit (WCAG 2.2 AA) and the i18n framework, now that the UI redesign has landed.
5. The Huxley agent (Phase 15, moved before 1.0 on 2026-12-06 by ADR-123), reviewed in the same external penetration test. **Built (#364–#391):**
   - **A0–A1:** the gateway, enrolment and inventory on Windows, macOS and Linux.
   - **A2:** the org root and its signed policy (`huxley-root`), hybrid approvals, tasks, the exec process, workflow steps, the blast-radius guard, standing approvals, client controls and co-approval.
   - **A3:** TUF updates with rollout rings and pins, agents applying their own updates, release signatures, and `huxley agent sign`.
   - **A4:** ad-hoc scripts with a passkey per run (with portal co-approval), `huxley agent approve` with a security key and policies that require it, and GRC evidence (`/agents/evidence`, `core.agent.get_evidence`, a control-test template).

   **Still open:**
   - **Hardware-backed identity keys** (TPM, Secure Enclave). Keys are files today, DPAPI-encrypted on Windows. Waiting on a decision: the identity key is P-384, but the Secure Enclave and many TPMs offer only P-256.
   - The optional Shamir backup of the root.
   - The exit criteria below, checked on real Windows, macOS and Linux devices.

**Needs the project owner:** the external penetration test, QuickBooks Online and Xero sandbox checks, marketplace listings, and the 1.0 release itself.
