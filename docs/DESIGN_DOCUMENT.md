# Huxley: Design Document

| | |
|---|---|
| **Status** | v0.4: kept in step with what's built (open questions in §18.2) |
| **Website** | usehuxley.io |
| **Date** | 2026-11-21, reviewed 2026-12-05 |
| **License** | MIT |
| **Companion** | `IMPLEMENTATION_PLAN.md` (phased roadmap) |

---

## 1. Summary

Huxley is a free, open-source, self-hostable platform for MSPs, MSSPs, and service desks. At its core it is an **automation and workflow engine**, similar in scope to n8n or Rewst. On top of that engine it adds the operational modules these businesses run on:

- **PSA**: ticketing, assets/CMDB, knowledge, contracts, change management, project management, inventory
- **Sales and procurement**: pipeline, CPQ, purchase and sales orders
- **Customer experience**: CSAT, NPS, client health
- **Advisory and GRC**: vCIO/vCISO standards, roadmaps, budgets and business reviews (QBR/EBR); compliance frameworks, controls, evidence, risk and policies
- **Analytics**: custom widgets, reports, dashboards
- **Billing**: invoice generation, synced to accounting systems (QuickBooks Online, Xero, etc.) through integrations
- **Client portal**
- **AI assistant and MCP server**

The core idea: **every module is built on the engine.** Mailbox polling, SLA escalation, AI triage, and technician "actions" such as *Create M365 User* are all system-provided workflows, forms, and integrations. Users can inspect, copy, and extend them. Because the platform runs its own processes through the same engine, any MSP can change how Huxley behaves without forking it.

### 1.1 Goals

1. **No lock-in.** Free (MIT), easy to deploy (Docker), runs on commodity infrastructure (DigitalOcean, Azure, bare metal).
2. **Automation first.** Workflows can be built three ways: on the visual canvas, as code, and through MCP/AI. All three edit the same underlying definition.
3. **Extensible through integrations.** Import an OpenAPI spec and get actions, auth, and data sync with no custom code.
4. **Multi-organization.** An org hierarchy (MSP → client → sub-org) where integrations, variables, and workflows are inherited.
5. **Secure and reliable by default.** Granular RBAC, encrypted secrets, durable execution, a full audit trail.
6. **Scales from 1 technician to large MSPs.** A single container works for small installs. Horizontally scaled services work for large ones.
7. **Modern, intuitive UX.** The fastest route to "the information I need" or "the action I need to take."

### 1.2 Non-goals (for now)

- An RMM or remote control. Huxley integrates with RMMs; it does not replace them. Scripts on customer networks run **through integrations** (RMM script execution, Intune, Azure Arc). An optional first-party **Huxley agent**, part of 1.0, adds inventory and signed script execution for MSPs without an RMM, or where an RMM's integration is too limited. It has no remote control, shell, patching or AV. (See §6.9, §6.10.)
- An accounting system. Huxley generates invoices and syncs them to the accounting platform (QuickBooks Online, Xero, etc.), which remains the system of record for payments, AR, and tax. (See §8.11.)
- Multi-tenant SaaS for unrelated MSPs. One instance serves one owning company, which may own several MSPs. (See §4.4.)
- Bundled hosted AI models. AI is bring-your-own-key (BYOK) or a self-hosted model endpoint.
- Native mobile apps in early phases. The web apps are responsive and installable as PWAs.

---

## 2. Guiding Principles

| Principle | What it means in practice |
|---|---|
| **Engine as the platform** | Modules emit domain events and expose core actions. Their automated behavior lives in system workflows, not in hidden code paths. |
| **One canonical definition** | Workflows, forms, integrations, and dashboards each have one versioned, serializable definition (JSON/YAML). The UI, code, and MCP all produce and consume it. |
| **Secure by default** | Deny-by-default authorization, encrypted secrets, SSRF protection, sandboxed scripts, audited changes. Insecure options are explicit opt-ins. |
| **Durable over fast** | A crash, deploy, or restart never loses or duplicates a workflow step's side effects without the user knowing. |
| **Minimal required infrastructure** | PostgreSQL is the only required service: the queue, worker wakeups, live updates and shared rate limits all run on it (ADR-090). Object storage can be the local filesystem. Valkey stays out until large deployments show PostgreSQL is the bottleneck (ADR-002 still allows it). |
| **Boring, proven tech** | Mature crates and libraries. All dependencies must be MIT-compatible (no AGPL or source-available code). |
| **API first** | Everything the UI does goes through the public, versioned, OpenAPI-documented API. |

---

## 3. Technology Stack

| Layer | Choice | Notes |
|---|---|---|
| Backend language | **Rust** (stable, 2024 edition) | |
| Async runtime / HTTP | `tokio`, `axum`, `tower`, `tower-http` | |
| Database | **PostgreSQL 16+** | Extensions: `pgcrypto`, `ltree`, `pg_trgm`, `pgvector` (optional, for AI features) |
| DB access | `sqlx` (compile-time checked queries), `sqlx migrate` | Repository layer per module. No heavy ORM. |
| Pub-sub / rate limits / caches | **PostgreSQL** `LISTEN/NOTIFY` and a rate-limit counters table; in-process caches | No Valkey: nothing needed it (ADR-090) |
| Job queue | Postgres-backed queue (`SELECT … FOR UPDATE SKIP LOCKED`) | Transactional enqueue with domain writes. `LISTEN/NOTIFY` wakes idle workers. |
| Templating / expressions | **`minijinja`** | Jinja2-compatible, sandboxed, written in Rust |
| OpenAPI parsing | `oas3` / `openapiv3` | Supports OpenAPI 3.0 and 3.1, plus a Swagger 2.0 converter |
| API docs / client gen | `utoipa` → OpenAPI → generated TS client | |
| AuthN | `argon2` (passwords), `openidconnect`, `webauthn-rs`, `totp-rs` | |
| AuthZ | Role × org-scope grants with inheritance, behind `Principal::can_at_path`; **Cedar** (`cedar-policy`) takes over there when conditions and field-level rules arrive | ADR-006 and its update; §11.3 |
| Crypto | `aws-lc-rs` (TLS, post-quantum), `ring` (primitives), `rustls` | AES-256-GCM envelope encryption; hybrid post-quantum TLS and signatures (ADR-120) |
| Object storage | `object_store` crate | S3, DO Spaces, Azure Blob, MinIO, local FS |
| Email | Microsoft Graph (REST), `async-imap`, `lettre` (SMTP), `mail-parser` | |
| Observability | **OpenTelemetry** (traces, metrics, logs via OTLP): `opentelemetry`, `opentelemetry-otlp`, `tracing-opentelemetry` | The single instrumentation standard. Optional Prometheus scrape endpoint. See §13.3. |
| Frontend | **SvelteKit** (Svelte 5 runes), TypeScript | |
| Canvas | **SvelteFlow** (`@xyflow/svelte`) | Workflow canvas (edges derived from the document, ADR-034) and CMDB dependency maps |
| UI kit | Tailwind CSS 4, `bits-ui`, Lucide icons; Huxley's own components in `packages/ui` | The Workbench design (design tokens, light and dark) |
| Data fetching | SvelteKit server `load` functions and form actions, through the generated typed API client (`openapi-fetch`) | The browser never holds an API token |
| Code editing | CodeMirror 6 (Jinja, YAML, PowerShell, Python, JS/TS, JSON, Markdown) | One shared editor component everywhere code is edited; Monaco ruled out as too heavy (§6.7) |
| Charts | Huxley's own SVG charts in `packages/widgets` (bar, line, pie, number, table) | For dashboards, shared by web and portal |
| Script runners | Container images with PowerShell 7, Python 3, Node.js | Isolated from the core (§6.9) |
| Packaging | Docker (multi-arch), Docker Compose, Helm chart | |
| CI | GitHub Actions: `cargo clippy/test/deny/audit`, `pnpm lint/test`, Playwright, Grype container scan, Syft SBOM, cosign signing | Actions pinned to commit SHAs. Grype is used instead of Trivy, whose distribution was compromised in 2026. |

---

## 4. System Architecture

### 4.1 High-level components

```
                     ┌─────────────────────────────────────────────────────────┐
  Technicians ──────▶│  web (SvelteKit)        portal (SvelteKit)              │◀── Client contacts
  Admins             │  - app UI, canvas       - client portal                 │
                     └──────────────┬──────────────────────┬───────────────────┘
                                    │  HTTPS (REST + WS/SSE)│
  AI clients (MCP) ──▶ ┌────────────▼──────────────────────▼───────────────────┐
  External systems ──▶ │  huxley api  (Rust / axum, stateless, N replicas)      │
  (webhooks/callbacks) │  REST API · MCP server · webhook ingress · OIDC · WS    │
                       └───────┬────────────────────────┬───────────────────────┘
                               │                        │
                 ┌─────────────▼──────────┐   ┌─────────▼─────────┐
                 │ PostgreSQL (primary +  │   │ Object storage    │
                 │ optional read replicas)│   │ attachments, large│
                 │ data, queue, run state,│   │ payloads, exports │
                 │ LISTEN/NOTIFY, limits  │   │                   │
                 └─────────────▲──────────┘   └─────────▲─────────┘
                               │                        │
          ┌────────────────────┴───────┬────────────────┴─────────┐
 ┌────────┴────────┐  ┌────────────────┴──┐  ┌────────────────────┴─┐
 │ huxley worker   │  │ huxley scheduler  │  │ huxley runner(s)     │
 │ executes steps, │  │ cron, timers, SLA │  │ sandboxed scripts:   │
 │ N replicas      │  │ clocks, leader-   │  │ pwsh / python / js   │
 │                 │  │ elected           │  │ (no DB access)       │
 └─────────────────┘  └───────────────────┘  └──────────────────────┘
                                                        │
                                             ┌──────────▼───────────┐
                                             │ External systems     │
                                             │ (RMMs, cloud APIs):  │
                                             │ on-prem exec via RMM │
                                             └──────────────────────┘
```

### 4.2 Process model

The backend is **one Rust binary (`huxley`) with role subcommands**, so small installs can run everything in one process and large installs can split roles:

```
huxley serve --roles all                # single-node / dev
huxley serve --roles api                # stateless HTTP tier
huxley serve --roles worker             # workflow step execution
huxley serve --roles scheduler          # timers/cron (leader-elected via PG advisory lock)
huxley runner                           # separate image, script sandbox host
huxley migrate | huxley admin …         # ops tooling
```

Developer and operator commands are subcommands of the same binary, talking to the API: `huxley workflows` (validate, test, diff, run, push, pull, codegen, build), `huxley sync` (every kind in Git sync's layout), `huxley pack` and `huxley mcp` (stdio). `huxley-pack` is a small standalone build of the pack commands for pack authors.

### 4.3 Communication

- **Browser ↔ API**: REST (JSON) under `/api/v1`. WebSocket or SSE carries live updates (run progress, ticket changes, presence). Live events fan out across API replicas through Postgres `LISTEN/NOTIFY` to each process's broadcaster.
- **API ↔ workers**: through the database. The API writes a run and enqueues jobs *in the same transaction* as the triggering change (transactional outbox). Workers claim jobs with `SKIP LOCKED`. A `NOTIFY` wakes idle workers, so latency stays low without busy polling.
- **Worker ↔ runner**: gRPC (tonic) over mTLS. Runners never get database credentials. They receive a script, its inputs, and short-lived scoped credentials, then stream back logs and results.
- **Domain events**: modules publish events such as `ticket.created` and `asset.updated` to an `events` outbox table. A dispatcher matches them against event triggers and starts workflows.

### 4.4 Tenancy model

- **One instance = one owning company.** Huxley is not built as multi-tenant SaaS for unrelated MSPs, so there is no tenant layer above the org tree.
- **Multiple MSPs under one owner.** When a parent company owns several MSPs, each MSP is a `provider` org under the owning company's root org (§5.1). Through inherited settings and RBAC scoped to its subtree, each MSP can have its own:
  - branding and portal domain
  - mailboxes, queues, and SLA policies
  - numbering prefixes
  - staff

  Resources meant to be shared (integrations, workflows, scripts, product catalog) are defined at the root and inherited by every MSP.
- **Single-MSP installs** simply make the MSP the root org.
- **Isolation**: org scoping is enforced in three places: the repository layer, the authorization layer, and **PostgreSQL Row-Level Security** (RLS) as defense in depth. The app sets the caller's permitted org scope in a GUC per transaction. Staff of one MSP see another MSP's data only if they hold a role at a shared ancestor, such as the owning company.

---

## 5. Organization Hierarchy and Inheritance

### 5.1 Model

```
Instance (one owning company)
└── Organization: "Northwind Holdings"   (kind = provider, root; optional holding layer)
    ├── Organization: "Acme MSP"         (kind = provider, MSP brand)
    │   ├── Organization: "Contoso Ltd"  (kind = client)
    │   │   ├── "Contoso – EU"           (kind = client, sub-org/site)
    │   │   └── "Contoso – US"
    │   └── Organization: "Fabrikam"     (kind = client)
    └── Organization: "Blue Yonder IT"   (kind = provider, second MSP brand)
        └── …
```

A single-MSP install has no holding layer: the MSP itself is the root.

- Stored as an adjacency list (`parent_id`) plus a materialized `ltree` path for fast ancestor and descendant queries.
- `kind`: `provider` (the owning company, an MSP brand, or a division) or `client`. Clients map to "companies" in PSA terms. A client org is the customer record: contacts, sites, agreements, and assets attach to it.
- Moving an org re-parents its subtree, recomputes paths, and re-evaluates inherited resolutions. Moves are audited.

### 5.2 Inheritable resources

| Resource | Inheritance behavior |
|---|---|
| **Organization variables** | Resolved from the nearest ancestor that defines the key. A parent can mark a variable **locked**, which stops descendants from overriding it. |
| **Integration connections** | A connection (e.g., an "Acme Partner Center" credential) defined at a parent can be **shared down** to all or selected descendants. A child can override it with its own connection, such as the client's own M365 tenant. |
| **Workflows** | Workflows can be **published down**. Descendants may run them, and if allowed, *fork* them locally. Bindings (which connection or variable to use) resolve in the context of the org that runs the workflow. |
| **Forms / Actions** | Same as workflows. Visibility can be limited to particular descendants or org tags. |
| **Scripts and templates** | Shared libraries inherit down. Read-only unless forked. |
| **Settings** (SLA calendars, business hours, ticket defaults, branding) | Nearest-ancestor wins, with optional lock. |
| **RBAC role assignments** | An assignment made at an org applies to that org and its descendants unless it is marked `this_org_only`. |

### 5.3 Resolution algorithm

To resolve `X` at org `O`, look up the candidate definitions at `O.path` and every ancestor (one indexed query on `ltree @>`), sort by depth descending, and choose the nearest unless a shallower one is `locked`. Results are cached per `(org, resource-kind)` in-process. The cache is invalidated by version bumps.

---

## 6. Automation Engine (Core)

### 6.1 Concepts

| Concept | Description |
|---|---|
| **Workflow** | A named, versioned, directed graph of **steps** with one or more **triggers**. Lifecycle: `draft` → `published` (immutable version) → `archived`. Runs always pin to a published version (or the draft, when testing). Forms, scripts and snippets have the same draft and published versions (ADR-122). |
| **Trigger** | What starts a run: manual, form submission, schedule (cron/interval), webhook, domain event, integration poll, email received, sub-workflow call, MCP/AI tool call. |
| **Step (node)** | One unit of work: an integration action, HTTP request, script, transform, control flow, human task, AI call, core platform action, and so on. |
| **Run** | One execution of a workflow version: its trigger payload, context, step records, status, and timing. |
| **Step run** | One attempt of one step: rendered inputs (secrets redacted), output, logs, error, duration, attempt number. |
| **Context** | The data available to Jinja expressions: `trigger`, `steps.<id>.output`, `vars` (org variables), `org`, `actor`, `run`, `env`, `loop`. |
| **Connection** | A stored, encrypted credential instance for an integration, scoped to an org. |
| **System workflow** | A workflow shipped by Huxley or a module (e.g., *Poll M365 mailbox*). Marked `system`. It can be viewed, copied, and overridden per org, but not edited in place. Upgrades ship new versions. |

### 6.2 Canonical workflow definition (HWF)

Every workflow serializes to a **Huxley Workflow Format (HWF)** document, stored as JSON and authored as YAML. The canvas, the code/CLI path, and MCP all produce and consume HWF. Canvas layout lives in a separate `ui` block, so code edits don't fight with node positions.

```yaml
apiVersion: usehuxley.io/v1
kind: Workflow
metadata:
  key: m365-create-user            # stable identifier, unique per owning org
  name: Create M365 User
  description: Creates a user in the client's M365 tenant and assigns a license.
  tags: [m365, onboarding]
spec:
  inputs:                           # JSON Schema; also drives the form generator
    type: object
    required: [firstName, lastName, licenseSku]
    properties:
      firstName: { type: string }
      lastName:  { type: string }
      licenseSku: { type: string, x-huxley-options: { dataset: m365_licenses, value: skuId, label: name } }
  triggers:
    - type: form
      form: m365-create-user-form
    - type: mcp_tool
  steps:
    - id: build_upn
      type: transform
      output: "{{ (inputs.firstName ~ '.' ~ inputs.lastName) | lower }}@{{ vars.m365_primary_domain }}"
    - id: create_user
      type: integration.action
      connection: "{{ connections.microsoft_graph }}"   # resolved in the running org's context
      action: microsoft-graph/users.create
      with:
        displayName: "{{ inputs.firstName }} {{ inputs.lastName }}"
        userPrincipalName: "{{ steps.build_upn.output }}"
        passwordProfile: { password: "{{ secrets.generate(24) }}", forceChangePasswordNextSignIn: true }
      retry: { max_attempts: 3, backoff: exponential, on: [429, 5xx] }
    - id: assign_license
      type: integration.action
      action: microsoft-graph/users.assignLicense
      with: { id: "{{ steps.create_user.output.id }}", addLicenses: [{ skuId: "{{ inputs.licenseSku }}" }] }
    - id: note_ticket
      type: core.ticket.add_note
      if: "{{ trigger.ticket_id is defined }}"
      with: { ticket_id: "{{ trigger.ticket_id }}", body: "Created {{ steps.build_upn.output }}", internal: true }
  outputs:
    upn: "{{ steps.build_upn.output }}"
  on_error:
    - id: notify
      type: core.notify
      with: { to: "role:service-desk-leads", message: "User creation failed: {{ error.message }}" }
ui:
  nodes: { build_upn: { x: 120, y: 80 }, create_user: { x: 120, y: 200 } }
```

**Flow semantics.** Steps run in order. Control-flow nodes own nested blocks of steps; there are no free-form edges (ADR-020):

| Node | Purpose |
|---|---|
| `if` / `switch` | Conditional branching on Jinja expressions |
| `foreach` | Iterate a list with `concurrency: N`, collecting results |
| `parallel` / `join` | Fan-out and fan-in, with `all`/`any`/`n-of` join policies |
| `try` / `catch` / `finally` | Scoped error handling |
| `subworkflow` | Call another workflow (sync or async) with typed inputs and outputs |
| `wait` | Delay for a duration or until a timestamp |
| `wait_for_callback` | Park until an external system calls a signed URL |
| `approval` / `human_task` | Park until a user acts, via a form, the ticket UI, email link, or Teams/Slack |
| `return` / `fail` | End the run with outputs or an error |

**Step types**: `integration.action`, `http.request`, `script` (library or inline), `transform` (Jinja → value), `set_var` (run-scoped), `dataset.query` / `dataset.upsert`, `ai.prompt` / `ai.classify` / `ai.extract`, `core.*` (platform actions such as create ticket, update asset, send email, notify), `mcp.call` (call a tool on an external MCP server, registered as an integration with a connection; ADR-137), `storage.*` (objects in S3, S3-compatible and Azure Blob storage, registered as integrations; ADR-142).

### 6.3 Expressions: Jinja via minijinja

- Any string field may contain Jinja. Fields with the shape `"{{ expr }}"` evaluate to **typed values** (objects, lists, numbers), not just strings.
- Custom filters and functions: `to_json`, `from_json`, `jmespath`, `date`/`dateadd`/`tz`, `regex_*`, `b64*`, `hash`, `uuid`, `slugify`, `secrets.generate`, `default_if_none`, plus a `lookup(dataset, …)` helper.
- **Sandboxed**: no filesystem, no network, bounded by fuel/step limits and output size limits.
- `secrets.*` values are **taint-tracked**. They can be passed to steps but are redacted from logs, run history, and AI context. Rendering a secret into a log-bound field is replaced with `«redacted»`.
- The canvas has a live **expression editor**: autocomplete over the context schema (built from upstream step output schemas), inline preview against the last test run's data, and type hints.

### 6.4 Execution model and durability

- **Journal-based durable execution.** Each step's completion (output or error) is committed to `step_runs` before the next step is scheduled. Resuming after a crash replays the graph walk, skips completed steps, and re-executes only in-flight steps.
- **At-least-once step execution with idempotency support.** Each step attempt gets a deterministic `idempotency_key = hash(run_id, step_path, attempt_group)`. It is exposed to integrations (sent as an `Idempotency-Key` header when the API supports it) and to scripts.
- **Job queue** (`jobs` table): `id, kind, run_id, step_path, run_at, priority, attempts, locked_by, locked_until, org_id, concurrency_key`. Workers claim with `SKIP LOCKED`, heartbeat by extending `locked_until`, and the reaper reclaims expired locks.
- **Retries**: per-step policy (`max_attempts`, backoff `fixed|exponential|jitter`, `retry_on` status or error classes, `timeout`). Exhausted retries route to `catch`/`on_error` or fail the run. Failed runs can be **resumed from the failed step** after a fix.
- **Fairness and limits**: per-org and per-workflow concurrency limits, per-connection rate limits (in Postgres, shared by every process). Weighted fair scheduling stops one noisy client org from starving others.
- **Payload handling**: step inputs and outputs above a threshold (default 256 KB) spill to object storage, leaving a reference in Postgres. A hard cap per step output is configurable.
- **Timers**: `wait` and scheduled triggers are rows with `run_at`. The leader-elected scheduler enqueues due work, so there is no in-memory timer state.
- **Cancellation**: cooperative. Runners receive a cancel signal and in-flight HTTP calls are aborted.
- **Versioning**: runs pin to a version. Publishing a new version never alters in-flight runs.
- **Retention**: run history is partitioned by month (declarative partitioning). Retention is configurable per org and per workflow, with defaults like 30 days of full payloads and 1 year of run metadata.

### 6.5 Triggers in detail

| Trigger | Details |
|---|---|
| **Manual** | From the UI, the API, the client 360 "Actions" panel, or the CLI. |
| **Form** | A form submission. Fields map to workflow `inputs` (§6.8). |
| **Schedule** | Cron (with timezone) or interval. Can be evaluated per org: "run for each client org that has variable X set". |
| **Webhook** | `POST /hooks/{public_id}`. Auth options: HMAC signature (configurable header and algorithm), bearer token, basic auth, mTLS, IP allowlist. Response mode is `async` (202 + run id) or `sync` (wait up to N seconds and return the workflow's `outputs` as the HTTP response). Replay protection uses timestamp plus nonce for HMAC. |
| **Callback** | `wait_for_callback` creates a single-use, signed, expiring URL (`/callbacks/{token}`). A request to it resumes the step with the request body as output. |
| **Domain event** | `ticket.created`, `ticket.status_changed`, `asset.warranty_expiring`, `contract.renewal_due`, `csat.received`, etc. Supports filter expressions. |
| **Integration poll** | Periodically calls a list action and starts runs for new or changed items. Cursor, watermark, and dedupe state is kept per connection. |
| **Email** | Mail ingestion (§8.4) emits `email.received`, which system workflows consume. |
| **MCP / AI** | Workflows marked `mcp_tool` are exposed as tools to MCP clients and the assistant, subject to RBAC. |

### 6.6 Reusable building blocks

- **Script library**: scripts in PowerShell 7, Python 3 and JavaScript (Node.js), each with a typed parameter schema, a draft and published versions (ADR-122), tags and a folder. Scripts are shared down the org tree. A declared output schema and runner requirements (e.g., `pwsh` + module `ExchangeOnlineManagement`) are later additions.
- **Snippets**: reusable, versioned text (plain text, Markdown, HTML, JSON, YAML, XML, AI prompts) that workflows read with `snippet('<key>')`, shared down the org tree (ADR-113).
- **Folders and tags**: workflows, forms, scripts, snippets and datasets are filed in nestable folders per organization, and carry shared tags, which travel by name through packs and Git sync.
- **Templates**: workflow, form, and dashboard templates. One-click "use template" clones into a draft with bindings to resolve.
- **Huxley Packs**: a signed, versioned bundle (`.hxpack`, a zip with a manifest) of integrations (spec plus a default overlay), workflows, scripts, forms, snippets, datasets, knowledge templates and compliance frameworks. Import, export, and upgrade via the UI or CLI. System modules ship their automations as built-in packs, filed in System folders; other packs' items go into `Packs/<pack name>` folders.
  - **Signatures:** hybrid Ed25519 + ML-DSA-65, trusted by fingerprint (ADR-120).
  - **Registries:** static indexes any web server can host (`huxley pack index`). Huxley publishes its own at packs.usehuxley.io; instances use registries only when configured (ADR-093, ADR-118).
  - **Review before installing:** what a pack adds or changes, the hosts it reaches, scripts, permissions, and each item's contents (a workflow on the canvas, a form as it'll look).
  - **Upgrades keep the installer's changes:** unpublished drafts, a form's or snippet's settings, and an integration's overlay stay unless the installer chooses the pack's. The review shows what each item would change (a line diff) and whom it breaks (workflow callers, integration actions in use), warns about downgrades and signer changes, lists items the new version dropped (to archive, never deleted), and offers a newer version when a registry has one. The last five installed versions are kept, so an upgrade can be rolled back.
- **Organization variables**: typed (`string`, `number`, `bool`, `json`, `secret`, `connection-ref`), with description, validation schema, inheritance, and lock (§5). Secret-typed variables are encrypted like connections.

### 6.7 Three ways to build

1. **Canvas (SvelteFlow)**
   - Node palette with search, grouped by integration, core, and control flow. Integration actions come with icons from imported specs.
   - The layout comes from the document: steps follow each other and control-flow nodes fan out into labelled lanes (ADR-020, ADR-034), so there's nothing to arrange by hand. A minimap, top-to-bottom or left-to-right, and a `+` on every edge to insert a step. Groups/frames, sticky notes and copy/paste between workflows are later additions.
   - The editor's layout (the Workbench design): a top bar (name, version, tags, Visual/YAML, runs, versions, save and publish), the canvas, and a side panel for what's selected: a step's settings, the step picker after a `+`, the triggers (on Start) or the outputs (on Finish).
   - A **schema-aware input panel** for each node. Forms are generated from the action's JSON Schema, and every field has a "switch to expression" toggle.
   - **Test runs** use the saved draft. Each run's steps show their I/O on the run page, and a failed run can be resumed from the failed step. Running *from this node* with pinned sample data is a later addition.
   - Validation runs as you type: unresolved references, type mismatches, missing connections.
   - **Compare versions**: a line diff of any two versions' YAML. Publishing shows what the new version changes in the workflow's inputs and outputs and which callers that would break (ADR-114).
2. **Code**
   - HWF YAML in a repository. `huxley workflows` provides `validate`, `test` (with fixtures), `push`, `pull`, `diff`, and `run`.
   - **Git sync** (per org, ADR-116): what's published (workflows, forms, scripts, snippets, integrations, knowledge templates) is committed to a repository on GitHub, GitLab, Gitea, Forgejo, Bitbucket Cloud or Azure DevOps, directly or through a pull request kept up to date. Changes come back in through CI (`huxley workflows push --publish`, `huxley sync push`). The JSON Schema for HWF is published so editors get autocomplete.
   - An in-app code view (CodeMirror YAML) that round-trips with the canvas.
   - **TypeScript SDK** (`@usehuxley/sdk`, plan Phase 7) for teams who prefer real code to YAML:
     - Typed builders for steps, control flow, triggers, forms, and inputs.
     - `huxley workflows codegen` pulls the integrations installed on an instance and generates TypeScript types for their actions. Action inputs and outputs are type-checked, with editor autocomplete.
     - Jinja stays the expression language at runtime. The SDK provides typed helpers that emit Jinja (e.g., `ref(steps.createUser).output.id`), and raw template strings remain available.
     - **Compile-time only**: `huxley workflows build` compiles TS to HWF with deterministic output, so Git diffs stay clean. The engine only ever executes HWF. The SDK adds no runtime, no new sandbox, and no second execution path.
     - Works with `huxley workflows test`, push, and Git sync exactly like YAML. Pack authors can write packs in TS.
3. **MCP / AI (BYOK)**
   - Huxley exposes an **MCP server** (§10.2) with tools like `list_integrations`, `describe_action`, `create_workflow_draft`, `update_workflow_draft`, `validate_workflow`, `test_run`, and `get_run`. Any MCP client (Claude Desktop, Claude Code, IDEs) using the user's own AI key can build and debug workflows.
   - The built-in **AI assistant** uses the same tools, with the provider key configured by the org.
   - AI-created changes always land as **drafts**. Publishing requires a human with permission, and every change is attributed in the audit log as `actor=user, via=mcp`.


**The in-app code editor.** Everywhere Huxley takes code, it uses one shared editor component built on **CodeMirror 6**, never a plain text box. Monaco was ruled out as too heavy. CodeMirror is modular (only the languages in use are loaded, on demand), MIT-licensed, works with screen readers and on phones, and supports completion, linting and themes through extensions.
- **Where:**
  - script source and parameters
  - expression fields in the step panel and the workflow's YAML code view
  - ticket and email templates, canned responses
  - form and dataset JSON Schemas, integration overlays
  - pack manifests
- **Languages:** PowerShell, Python, JavaScript/TypeScript, YAML, JSON, Markdown, and Jinja (HWF expressions, including Jinja inside YAML strings).
- **Smarter than a text box:**
  - Syntax highlighting, bracket matching, auto-indent, search and replace, multiple cursors, code folding.
  - **Context-aware completion:**
    - in expressions: `inputs.*`, `steps.<id>.output.*` (from the steps before this one and their output schemas), `vars.*`, `trigger.*`, organization variables, and the expression filters and functions
    - in scripts: the declared parameters, plus each language's keywords
    - in workflow YAML: step types and fields from the published HWF JSON Schema
  - **Inline diagnostics** from the same server-side validators the API uses (HWF validation, expression parsing, JSON Schema), debounced as you type. The editor and the API never disagree.
  - Hover documentation for steps, filters and functions. An expression preview evaluates against the last test run's data.
- **Fits the app:** colours come from the design tokens (light and dark). Read-only and diff modes are used for version history and pack upgrade previews. Escape then Tab leaves the editor, so the keyboard isn't trapped.
- **Size:** the editor loads only on pages that need it, and each language loads when first used. Pages without code don't pay for it.

### 6.8 Forms

- A **visual form designer**, laid out like the workflow editor: the form drawn on a canvas as people will see it, a `+` between fields and a field-type picker, drag to reorder, the selected field's settings in the side panel, and a Preview that fills it in for real. The definition underneath is JSON Schema plus UI hints, editable as JSON too. Forms have drafts and published versions (ADR-122); a submission records the version it answered.
- Field types today: text, long text, email, secret (password), number, whole number, date, date and time, checkbox, choice and multiple choice. Rich text, user/contact/org/asset pickers, file upload, tables/repeaters and sections are later additions.
- **Dynamic options** from a read-only integration action or a dataset, evaluated in the submitter's org context. A field can be shown only for certain answers to another (`show_if`); cascading selects are a later addition.
- Validation: JSON Schema rules (`minimum`, `pattern`, …), checked again on the server. Cross-field Jinja rules and server-side "validate" workflows are later additions.
- **Audiences**: internal (technicians, filtered by RBAC), client portal (contacts, filtered by portal RBAC), or public link (rate limited, optional expiry; a captcha is a later addition). Forms that look choices up through an integration can't have public links.
- Submissions are stored (secret answers redacted) and linked to their runs.
- **Actions** (client 360): a form flagged as an Action for clients, contacts or tickets appears on that record's page, and the record is passed to the workflow as `trigger.context`, so the technician fills in only what's needed.

### 6.9 Script execution and sandboxing

- Scripts **never run inside the API or worker process**. Workers dispatch to a pool of **runners**:
  - `runner-pwsh`: PowerShell 7 with a curated module set (Microsoft.Graph, ExchangeOnlineManagement, PnP) plus per-org extra modules allowed by an admin.
  - `runner-python`: CPython with a curated base, plus an admin-approved requirements lock per script.
  - `runner-js`: Node.js LTS, whose permission model restricts the filesystem, subprocesses and the network. (Deno was the first choice. Its team announced the end of its development in October 2026.)
- Each execution runs in an **ephemeral, non-root, read-only-rootfs container or microVM sandbox** (gVisor/Firecracker when available, plain hardened container otherwise). By default the runner starts it with **rootless Podman** inside its own container; installs on Kubernetes can have runners start **Jobs** instead (with a gVisor runtime class where available). Runners never get the Docker socket. It has CPU, memory, and time limits, a network egress policy (inherits the SSRF policy, §12.6), and no access to Huxley's database or secrets other than what's injected for that step. **Egress is enforced, not advisory:** the sandbox has no network of its own, and its only way out is the runner's HTTP(S) egress proxy, which applies the policy. HTTP(S) is the only protocol that gets out; on-prem protocols go through integrations (below).
- Credentials are injected as short-lived environment variables or files. They are scrubbed from output streams.
- **On-prem execution goes through integrations.** Runners execute scripts that act on cloud APIs. Work *inside* a customer network (AD, on-prem Exchange, file servers, endpoints) is done by calling an integration that already has a presence there. Examples:
  - An RMM's "run script on device" action (NinjaOne, Datto RMM, ConnectWise Automate, N-able), with the result collected by polling or `wait_for_callback`.
  - Intune remediations.
  - Azure Arc Run Command.

  Workflows stay agent-free, and MSPs use the tooling they've already deployed (§7.3).
- **The Huxley agent (§6.10)** is an optional first-party endpoint agent. It connects outbound to its own gateway and runs only scripts approved with passkeys, and it appears to workflows as an integration with the same actions as RMM packs, so HWF and the engine don't change.

### 6.10 Huxley agent

#### 6.10.1 Why, and what it is

On-prem execution goes through integrations by default: RMM script execution, Intune and Azure Arc (§6.9). The Huxley agent is an optional addition (ADR-117, built before 1.0 per ADR-123), not a replacement. It serves two cases:

- **No RMM or endpoint agent.** Smaller MSPs, or clients whose devices aren't managed, get inventory and script execution without buying an RMM.
- **Alongside an RMM.** Some RMM integrations are too limited (no script output, no parameters, slow polling, poor scoping). There, the agent is a hardened execution path that Huxley controls end to end.

The agent appears to workflows as a built-in integration, **Huxley Agent**, with the same actions RMM packs have. HWF and the engine don't change, and a workflow doesn't care whether NinjaOne or the Huxley agent runs its script.

##### Scope

| In scope | Out of scope |
|---|---|
| Device inventory and health facts, fed to the CMDB | Remote desktop or remote control |
| Running approved, signed scripts | Interactive shell |
| Self-update | Patch management engine |
| Local audit log | Antivirus, EDR |

Huxley is still not an RMM. The items on the right are what RMMs compete on, and they're also the largest attack surface.

#### 6.10.2 The threat that drives the design

The single endpoint is not the main risk. The main risk is that **Huxley becomes a way to control every endpoint of every client at once.** Kaseya VSA (2021) is the case to design against. Today, compromising a Huxley instance gets an attacker credentials and RMM API access. With an agent, it could get them code execution on every enrolled machine.

The design rule:

> **Compromising the Huxley server (API, database, worker or agent gateway) is not enough on its own to run arbitrary code on an endpoint.**

Endpoints decide what to run from trust roots they pinned at install. They never take the server's word for it.

Other threats, in brief:

| Threat | Main control |
|---|---|
| Stolen or leaked agent cert used against Huxley | Separate agent CA and gateway; cert bound to one device and org; short-lived certs; revocation checked on every call |
| A compromised endpoint attacks Huxley through its reports | Everything from agents is hostile input (§6.10.5.3) |
| A compromised endpoint reports as another device or org | Identity comes from the client cert, never from the payload |
| Leaked installer or enrolment token | New devices wait in **pending**; tokens expire, have use limits and are revocable |
| Malicious update pushed to every agent | TUF with offline root; OS code signing; rollback protection |
| Replay of an old task | Nonce + expiry in every task envelope; agents keep used nonces until expiry |
| Approved script abused with malicious parameters | Parameters are typed data checked against a signed schema, never spliced into code |
| Network attacker | TLS with pinned gateway CA; no listening ports on the endpoint |

A STRIDE threat model per component (agent, gateway, signing flows, update channel) is the first deliverable (A0, §6.10.9). The design should be reviewed externally before execution ships.

#### 6.10.3 Trust model

##### 6.10.3.1 Keys

| Key | Held by | Signs | If stolen |
|---|---|---|---|
| **Org root key** (one per provider org) | See §6.10.3.2 for the two custody modes | Approver list, capability policies, its own rotation | Full compromise of that provider org's agents. Used rarely |
| **Approver keys** (passkeys, WebAuthn) | Individual technicians and admins | Approval of one script version; ad-hoc runs | The attacker can approve scripts. Every approval is visible, audited and attributable |
| **Dispatch key** | Huxley worker, sealed with the KEK | One task envelope per run | Only already-approved scripts can be run, with typed parameters, within policy |
| **Agent CA** | Huxley, sealed like the runner CA (ADR-025) but a separate CA | Agent client certs, gateway server cert | Impersonating the gateway to agents still can't produce valid task envelopes |
| **Release keys** (TUF root/targets, OS code signing) | Huxley project, or the implementor (§6.10.7) | Agent binaries and update metadata | See §6.10.6 |

**Algorithms (ADR-120, ADR-123).** Every key Huxley defines is hybrid, and a signature is valid only if both halves verify. The org root key and the TUF root are hybrid with **SLH-DSA**, which is hash-based, so it doesn't depend on the lattice problems recent research weakened. The dispatch key and TUF online roles are hybrid with **ML-DSA-87**. Approver keys are hybrid too: a passkey assertion plus an ML-DSA-87 signature. The exact suites, and where they follow or depart from CNSA 2.0, are in §6.10.3.8.

##### 6.10.3.2 Root key custody: implementor's choice

As with malware scanning, the implementor picks a mode at setup. The setting and its trade-off are shown in **Settings → Agents** and in the client portal (§6.10.8).

- **Offline / hardware (recommended).** The root key is never on the server. Hardware security keys can't hold Ed25519 + SLH-DSA, so the root's private seeds (both halves) are stored encrypted, once per enrolled hardware key (FIDO2, e.g. a YubiKey), under a key that only that hardware key can release (the CTAP2 `hmac-secret` extension, through HKDF-SHA-384 to AES-256-GCM). Signing happens in a guided ceremony in the **`huxley` CLI only**, ideally on an offline machine: the CLI shows the policy it is about to sign (a diff against the current one), unlocks the seeds with a touch of the hardware key, signs, and wipes them. There is no browser ceremony: a compromised server controls the JavaScript it serves, and could show one policy while signing another (§6.10.3.9). A server compromise can never forge a root signature. The cost is friction when approvers or policies change. Recovery from a lost root key is covered in §6.10.3.7.
- **KMS-held.** The root key is held in an external KMS (AWS KMS, Azure Key Vault, HashiCorp Vault, the same providers as the KEK), under a separate identity from the one Huxley's server uses for the KEK. The classical half is Ed25519 where the KMS signs with it (Vault) and ECDSA P-384 where it doesn't (AWS KMS, Azure Key Vault); §6.10.3.8 lists both suites. No KMS signs with SLH-DSA yet, so that half is stored wrapped by a KMS key under the same separate identity, and unwrapped in memory only for the signature. Huxley asks the KMS to sign, and the KMS policy should require a separate approval or role. It's easier to run. It's weaker: someone who controls both the server and its KMS access can sign policies. Env/file KMS is **not** allowed for the root key in this mode.

Both modes produce the same signatures, so agents don't care which one is used. Switching modes is a root rotation (§6.10.3.5).

##### 6.10.3.3 Script approval

1. A script version (content + parameter schema + allowed scopes: orgs, device groups, OS) is proposed in the script library.
2. An approver approves it with a **passkey tap**. The WebAuthn challenge is the SHA-384 digest of the approval statement {script content hash, parameter schema, scopes, `run_as`, version}. The same tap returns the passkey's PRF output, which unlocks the approver's ML-DSA-87 key, and that signs the same digest. An approval is the pair: assertion + ML-DSA-87 signature, stored with the script version.
3. Optional quorum per org or per script: e.g. two approvers, the author can't approve their own script.
4. Agents verify both halves offline against the approver list signed by the root key. The server verifies with webauthn-rs; the agent has its own small assertion verifier (P-256/Ed25519 over `authenticatorData ‖ SHA-256(clientDataJSON)`, on aws-lc-rs), so it doesn't link OpenSSL.

**Approver keys.** When an approver enrols a passkey for agent approvals, the browser (or the CLI) generates an ML-DSA-87 key, encrypts its seed under a key derived from the passkey's PRF output, and stores only the encrypted seed and the public key on the server. Both public keys go into the next root-signed policy. A passkey without PRF support (the WebAuthn `prf` extension, or `hmac-secret` on a security key) can't be used for agent approvals while the policy requires hybrid approvals, which is the default; an org can relax it to classical-only approvals only through a root-signed policy, and the portal shows that it did.

A new version of a script needs a new approval. Approvals can be revoked. The revocation is part of the next signed policy, and the gateway also refuses to dispatch revoked versions.

##### 6.10.3.4 Task envelopes

Each run gets an envelope signed by the dispatch key:

```
{ envelope_version, task_id, nonce, org_id, device_id,
  script_hash, approval_ref, parameters (JSON),
  not_before, expires_at, run_as, limits { timeout, output_bytes } }
```

The agent runs it only if all of these hold:

- the dispatch signature is valid, and the dispatch key is listed in the current root-signed policy;
- `device_id` and `org_id` are this device's;
- now is between `not_before` and `expires_at`, and the nonce hasn't been used;
- `script_hash` has a valid approval whose scopes include this device;
- `parameters` validate against the approved schema;
- any secrets match the envelope's digest, and their names are slots the approved statement declares;
- the script is allowed under the device's **capability ceiling** (§6.10.3.6).

**Parameters are data.** They go to the script as a JSON file (or stdin) and a generated typed binding, never by string substitution into the script. Built-in helpers for PowerShell, Python, bash and zsh read them.

**Secrets** for the run (§6.10.4.5) are a separate field, encrypted to the device's hybrid KEM key (§6.10.3.8), so neither the queue nor the gateway sees them in clear. Decided 2026-12-21 (ADR-123 amendment):

- A script version declares **named secret slots**. Their names are part of the approved statement (`secrets`, left out when there are none so older approvals keep verifying), so approvers sign which secrets a script may receive.
- Each slot is filled at run time from a **vault item** (§8.5). Whoever fills it (the person running it, or the identity a workflow run acts as) needs `vault:reveal` at the item's organization, and the item must belong to each target device's own client or its provider, checked per device. Workflows pass only item IDs (`core.agent.run_script` `secrets: { slot: item id }`); values never enter the workflow's context.
- The server reveals each item once per run (a recorded vault reveal) and seals `{ slot: value }` to each device's key, bound to the task ID. The envelope carries the sealed JSON's SHA-384. Values are never stored unsealed or logged; the run's audit record names the vault items.
- The device accepts secrets only when they match the envelope's digest and the statement declares slots; once opened, every name must be a declared slot, or the task is rejected before anything runs.
- A version may **limit a slot to some vault items** (sc-227, up to 20 IDs; the statement's `secretItems`, left out when nothing is limited). The server refuses other items, and the envelope names the item behind each limited slot so the device checks it against the approved list. Packs and Git sync leave the IDs out. A version may also mark a slot **bound** (sc-229, `boundSecrets`): each client's item then comes from a separately signed binding `{script, slot, client, item}`, approved by the provider's approvers or that client's own and kept apart from versions. The task carries the device's client's binding, and the device checks its approvals against the policy (ADR-123, third amendment). A slot both listed and bound takes either.
- Ad-hoc runs never carry secrets.

**Ad-hoc scripts** are allowed with a **passkey tap per run**. The approver's hybrid approval covers the envelope itself (script content + parameters + target devices), so it works for that run only. They're off by default per org, and they can be turned off per client (§6.10.8).

##### 6.10.3.5 Policy and rotation

The agent holds a **policy document** signed by the org root key:

- approver public keys and quorum rules;
- current dispatch public key(s), so the dispatch key can be rotated without a root ceremony each time (overlapping validity);
- revoked approvals;
- default and per-client capability limits (§6.10.3.6);
- the accepted cryptographic suites per key role, and the minimum (§6.10.3.8);
- whether approvals must be hybrid, and which origins approvals may come from (§6.10.3.9);
- policy version (monotonic; agents refuse older versions).

To rotate the root, a policy is signed by both the old and the new root. For a lost root, see §6.10.10.

##### 6.10.3.6 Capability ceiling

Each device has a ceiling, set at install and stored in agent config the server can't change. The install command generator in the UI makes the MSP choose one explicitly. If a config doesn't set it (hand-written, typo), the agent falls back to `inventory` (decided 2026-12-02):

| Ceiling | Allows |
|---|---|
| `inventory` | Inventory and health only. No code execution of any kind |
| `scripts` | + approved scripts |
| `scripts+adhoc` | + passkey-approved ad-hoc scripts |

Updates are allowed at every level (§6.10.6). The ceiling can be **lowered** remotely: by policy, by the client in the portal, or by the MSP. It can only be **raised** locally (by an administrator on the device, which includes deployment tooling like Intune/GPO/MDM) or by a policy signed with the org root key. A client that wants inventory only can therefore rely on Huxley being unable to run code on its devices, even if Huxley itself is compromised.

##### 6.10.3.7 Root key recovery (offline mode)

Decided 2026-12-02. Three layers, none of which involve the Huxley server holding key material:

1. **At least two hardware keys are required.** The root ceremony can't finish until a backup key is enrolled. This covers the common case of a lost or broken key.
2. **Optional Shamir paper backup, prompted at setup.** The root is split into shares (default 2-of-3) for different people or a safe. Huxley never holds a share. Optional, because not every MSP has somewhere sensible to keep them, but the setup strongly suggests it.
3. **Last resort: redeploy the config.** Raising trust locally is already allowed (§6.10.3.6), so pushing a new root fingerprint through Intune, GPO, MDM or the RMM re-pins devices without touching each one by hand.

KMS mode relies on the KMS's own backup instead.

##### 6.10.3.8 Cryptographic suites

Decided 2026-12-06 (ADR-123), after the NSA's December 2026 guidance. ADR-120's rule stands: hybrid only, both halves must verify. Where Huxley controls both ends, as it does between the agent, the gateway, the worker and the CLI, the agent uses the **CNSA 2.0** parameter sets: they cost little here, and the lattice research is a reason to take the larger margin.

| Use | Classical half | Post-quantum half | Suite ID |
|---|---|---|---|
| Org root key (offline mode), Huxley's TUF root | Ed25519 | SLH-DSA-SHA2-256s | `ed25519+slh-dsa-sha2-256s` |
| Org root key (KMS without Ed25519) | ECDSA P-384 | SLH-DSA-SHA2-256s | `p384+slh-dsa-sha2-256s` |
| Dispatch key, TUF targets/snapshot/timestamp, release signatures | Ed25519 | ML-DSA-87 | `ed25519+ml-dsa-87` |
| Approvals | WebAuthn assertion (ES256, ES384, RS256 or EdDSA) | ML-DSA-87, seed unlocked by the passkey PRF | `webauthn+ml-dsa-87` |
| Secrets encrypted to a device | X25519 | ML-KEM-1024 | `x25519+ml-kem-1024` (combiner below), AES-256-GCM |
| Agent ↔ gateway TLS 1.3 | X25519MLKEM768, **required** | | classical-only key exchange is refused |
| Agent CA, gateway and device certificates | ECDSA P-384 (CA, gateway); P-256 for hardware-backed device keys | none yet | |
| Digests: script hash, approval statement, policy, fingerprints, local audit chain | SHA-384 | | |

Notes:

- **Hybrid KEM.** The shared secret is HKDF-SHA-384 over both secrets and the X25519 ciphertext and public key, with a label: `ss = HKDF(salt = label, ikm = ss_mlkem ‖ ss_x25519 ‖ ct_x25519 ‖ pk_x25519)`, following X-Wing's construction with ML-KEM-1024 in place of ML-KEM-768. Either half alone being broken leaves the other protecting the secret.
- **TLS.** rustls offers X25519MLKEM768, not yet a hybrid with ML-KEM-1024. Recorded traffic is the urgent threat, so the agent and gateway allow only X25519MLKEM768: both ends are Huxley's, and HTTPS proxies tunnel TLS without touching it (a TLS-inspecting proxy breaks the pinned mTLS anyway). They move to SecP384r1MLKEM1024 when rustls ships it. Secrets inside envelopes are encrypted again with ML-KEM-1024, so they don't depend on TLS.
- **Certificates stay classical** until rustls and webpki verify ML-DSA certificates, as for runners (ADR-120). A certificate only decides who may talk to the gateway; envelopes and policy decide what runs. Secure Enclave and many TPMs only do P-256, so hardware-backed device keys use it.
- **SLH-DSA rather than LMS/XMSS.** CNSA 2.0 names the stateful hash-based schemes LMS and XMSS for software and firmware signing. The root here is deliberately copied: wrapped once per hardware key (at least two), optionally split into Shamir shares, and in KMS mode wrapped by the KMS. A stateful key that is copied and used from two copies reuses state, which breaks it. SLH-DSA (FIPS 205) is stateless and rests on the same hash assumptions, so it's used instead. This is the one deliberate departure from CNSA 2.0.
- **Packs stay on `ed25519+ml-dsa-65`** (ADR-120). They are a separate trust domain, and moving them is an ordinary key change if wanted later.
- **Agility.** Every signature, ciphertext and fingerprint carries its suite ID. The root-signed policy lists the suites accepted for each role and a minimum; agents refuse anything else, and record each one in the local audit log. Replacing a post-quantum half (for example ML-DSA by SLH-DSA for dispatch, or adding HQC once NIST finalises it) is a policy change plus an agent update, never a reinstall. Agents advertise the suites they support when they connect, so a policy that would strand devices is refused before it's signed.
- **Signed bytes, not canonical JSON.** Every signed object is `{suite, payload, signatures}`, where `payload` is the exact bytes that were signed, with a domain label per object type (`huxley-agent policy v1`, `… envelope v1`, `… approval v1`). Verifiers check the signatures over those bytes first and only then parse them, so no canonicalisation is needed and nothing is parsed before it's authenticated.

##### 6.10.3.9 What an approver sees

A passkey signs a digest; the person tapping it can't see what the digest covers. The web UI is served by the Huxley server, so a compromised server could show one script and ask the passkey to approve another. Approvals still need a person, so a server compromise alone still can't run code, but an attacker holding the server could wait for an ordinary approval and swap what it covers. Mitigations:

- **Root ceremonies run only in the `huxley` CLI** (§6.10.3.2), which computes and shows what it signs itself.
- **`huxley agent approve`** in the CLI fetches the script version, shows it, computes the digest itself and talks to a security key over CTAP2. Its assertions carry a `huxley-cli:` origin in `clientDataJSON`, which a browser can't produce. A root-signed policy can require CLI approvals for some or all scripts, and agents enforce it from the origin.
- **Quorum and client co-approval** (§6.10.8) mean an attacker has to fool several people, possibly from two companies.
- **Every approval is visible after the fact** in each agent's local audit log and the client portal, and the local log can be compared with Huxley's.

The browser can also see an approver's decrypted ML-DSA-87 seed while signing. That seed is useless without a fresh classical assertion, which needs a tap, and approvers who need more can use the CLI path only.

#### 6.10.4 Endpoint agent

##### 6.10.4.1 Platforms

Windows, macOS and Linux are all in the plan.

| | Windows | macOS | Linux |
|---|---|---|---|
| Versions (first target) | Windows 10 22H2+, 11, Server 2016+ | 13+ (Intel and Apple silicon) | systemd distros: RHEL/Alma/Rocky 8+, Debian 11+, Ubuntu 20.04+ (static musl build); OpenRC/Alpine in a 1.x follow-up if asked for |
| Packaging | MSI (signed) | `.pkg` (signed, notarized) | `.deb`, `.rpm`, tarball (signed) |
| Service | Windows service (SYSTEM) | launchd daemon | systemd unit |
| Identity key (TLS) | TPM 2.0 via CNG (Platform Crypto Provider), else DPAPI-protected | Secure Enclave via Keychain, else Keychain | TPM2 if present, else a root-only file |
| KEM key (`x25519+ml-kem-1024`) | TPM-sealed blob, else DPAPI (machine) | Keychain, encrypted by a Secure Enclave key | TPM2-sealed blob if present, else a root-only file |
| Script runtimes | PowerShell 5.1 / 7, cmd | zsh, bash, Python (if present) | bash, sh, Python (if present) |
| Deployment | Intune, GPO, RMM, manual | MDM (Jamf, Kandji, Intune) + config profile for the needed privacy permissions (PPPC), manual | Ansible, cloud-init, RMM, manual |

macOS needs an MDM profile to pre-grant some permissions (e.g. Full Disk Access for some inventory facts), otherwise the user must approve them. The agent works without them, with less inventory.

##### 6.10.4.2 Structure

Written in Rust, in this repo (`crates/huxley-agent*`), cross-compiled from CI. The dependency tree is kept small and goes through the same `cargo-deny`/`cargo-audit` policy.

Three processes:

- **`huxley-agent-net`** runs unprivileged (a dedicated service account / `_huxleyagent` / `huxley-agent` user). It only does network I/O with the gateway. This is the code that parses untrusted network data, so it isn't root.
- **`huxley-agent-core`** runs as SYSTEM/root, with no network access of its own (Windows: firewall rule for the service SID; Linux: enforced inside the agent with Landlock network rules (kernel 6.7+) and seccomp, so it holds on any init system, with systemd `IPAddressDeny=any` as an extra layer where available; macOS: no network code compiled in). It verifies envelopes and policy, and collects inventory. It doesn't run scripts itself: a child would inherit its network sandbox.
- **`huxley-agent-exec`** runs as SYSTEM/root with the device's normal network, and holds **no keys**. It runs the scripts the core has verified, taking each run (source, parameters, opened secrets) from the core over a **root-only** local channel that the network process can't open. Decided 2026-12-07: scripts need the network (downloads, installs, reaching servers), and the core must stay without it.

They talk over a local channel with ACLs (named pipe / Unix socket, peer credentials checked). Core accepts only envelopes and policy from net. It verifies everything itself and trusts nothing net says.

##### 6.10.4.3 Connection

- **Outbound only.** The endpoint has no listening ports.
- A gRPC stream (HTTP/2 over TLS 1.3) to the agent gateway, with mTLS. The gateway CA is pinned at install. Key exchange is X25519MLKEM768 only (§6.10.3.8). Long-poll fallback for proxies that break HTTP/2.
- System and authenticated proxies (WinHTTP/PAC, macOS system proxy, `HTTPS_PROXY`). Built 2026-12-23 (sc-248): after the relays, the configured `proxy` (optionally with HTTP Basic credentials, sent only to it), then `HTTPS_PROXY`/`NO_PROXY`, then the OS settings: WinHTTP and Internet Settings on Windows, including PAC and opt-in WPAD evaluated by WinHTTP; the HTTPS proxy and exceptions on macOS. Not yet: PAC on macOS and Linux, Negotiate/NTLM proxy authentication.
- **Relays** (ADR-138, 2026-12-23) for devices that can't reach the internet: an enrolled agent with `[relay]` in its local config also accepts `CONNECT` tunnels on the LAN, only to its own configured gateway, and forwards them without terminating TLS. Agents list relays in their config (`relays`), tried in order before the proxy and a direct connection, and report the relay they came through in heartbeats. Huxley shows relays under Settings → Huxley Agent and can switch one off, never on.
- Jittered reconnect with backoff, so a gateway restart doesn't cause a thundering herd.

##### 6.10.4.4 Identity and enrolment

1. The device generates its key pairs locally: the identity key (non-exportable, hardware-backed where possible) and the hybrid KEM key (§6.10.4.1).
2. It sends a CSR with its enrolment token, its KEM public key, the suites it supports, and some device facts (hardware serial, OS, hostname, TPM endorsement key if available).
3. The gateway checks the token: it isn't expired, its use count isn't exhausted, and it belongs to an org.
4. The device is **pending** by default. An admin approves it, or an auto-approval rule does (e.g. "token X, at most 50 devices, hostname matches `ACME-*`").
5. Once approved, it gets a short-lived client cert (7 days like runners, auto-renewed) binding {device ID, org ID}.
6. Revoking is one click, effective on the next call.

Re-imaging or cloning: if two devices present the same identity, or the hardware facts change completely, the device is flagged and quarantined until an admin decides.

##### 6.10.4.5 Execution

- Each run gets a fresh working directory with an ACL limited to the run's account, deleted afterwards.
- `run_as`: SYSTEM/root (the default for scripts that need it), or a dedicated low-privilege local account. Approval covers `run_as`, so a script approved as low-privilege can't be dispatched as SYSTEM.
- The script hash is checked again just before execution, so a script swapped on disk after verification won't run.
- Timeout, output size limit and kill of the whole process tree (Windows job objects, Linux cgroups, macOS process groups).
- Secrets for a run (e.g. a vault item) are delivered inside the envelope, encrypted to the device's hybrid KEM key (`x25519+ml-kem-1024`), so a recording of the traffic or the queue stays safe if either half falls. They're written to a file only the run's account can read, and wiped afterwards. Output is scrubbed of them before it's reported.
- Windows: PowerShell runs with `-NoProfile -NonInteractive`, and script block logging stays on (it's the customer's EDR visibility, so we don't fight it). AMSI scans the content as usual.

##### 6.10.4.6 Tamper resistance and local controls

- Install directory, config and service definition are writable only by SYSTEM/root.
- Config (gateway URL, pinned CAs, root key fingerprint, ceiling) is plain and readable, so local admins can audit it.
- **Local audit log:** append-only and hash-chained (SHA-384). It records every envelope received, accepted or rejected (with the reason), and every policy change. It can be checked against Huxley's audit log, and a mismatch is evidence of tampering on one side or the other. Also sent to the local event log/syslog/unified log, so EDR/SIEM tools see it.
- **Local kill switch:** a local administrator can stop, disable or uninstall the agent, and the server can't block that. We don't fight the device owner.
- Uninstall tokens are optional (to stop casual removal by end users who have local admin). They never block a real administrator.

##### 6.10.4.7 Inventory

Hardware, OS and build, installed software, services, local users and admins, disks and encryption status (BitLocker/FileVault/LUKS), firewall and AV status (Windows Security Center, etc.), network interfaces, uptime, pending reboot, last logged-on user. Collected on a schedule and on demand, sent as diffs. It maps onto the CMDB (`huxley-cmdb`) as another source, with the existing reconciliation rules.

#### 6.10.5 Huxley deployment side

##### 6.10.5.1 Agent gateway

- A **separate service** (`huxley-agent-gateway`, own binary and container), not part of the API. In many installs it's the only internet-facing part apart from the web/API, and the API itself may be internal.
- Only these RPCs: enrol, renew, stream tasks, report result, push inventory, get policy, get update metadata.
- Its own database role, with grants only on the agent tables, plus RLS by org. It can't read secrets (except the per-run envelopes already encrypted to a device), workflows or anything else.
- Rate limits per device, per org and per IP; payload size caps; connection caps.
- Scales out horizontally. Tasks are delivered through the existing queue, so any replica can serve any device.
- Kubernetes: separate Deployment and NetworkPolicy. Compose/Podman: separate service on its own network, reaching only Postgres and the queue.

##### 6.10.5.2 Separate CA

The agent CA is not the runner CA. Runners are trusted infrastructure, endpoints are not. An agent cert must never be accepted by the runner gateway, and the reverse. Different CAs, different gateways, different EKUs/policy OIDs.

##### 6.10.5.3 Everything from agents is hostile input

An endpoint may be compromised, so for inventory, script output and exit data:

- Strict schemas and size caps, checked at the gateway.
- The device and org come from the cert, never from fields in the payload.
- Output is stored as data and sanitized before rendering. It's never evaluated as an expression or template.
- When it's passed to AI features it's marked as untrusted content, as a defence against prompt injection.
- Workflow steps receive output as typed step output, like any integration response.

##### 6.10.5.4 Dispatch

- The worker builds envelopes, signs them with the dispatch key and queues them for the gateway.
- Devices that are offline get their task when they reconnect, if it hasn't expired. Tasks never run late. The default expiry is set per action and is visible in the step's config.
- Group targeting (a device group, an org, "all Windows servers in client X") expands to one envelope per device.
- **Blast-radius guard** (decided 2026-12-02):
  - A run needs a passkey confirmation when it targets **more than 25 devices, or more than one client**. Orgs can lower the threshold; raising it needs an org admin.
  - A sliding-window count per technician and per workflow (default 100 devices in 15 minutes) stops a large run being split into small ones.
  - Scheduled and triggered workflows use a **standing approval**: a passkey-signed approval of {workflow version, target group, maximum device count}, expiring after 90 days by default. A new workflow version, or the group growing past the maximum, cancels it.
  - The guard runs on the server, so it protects against mistakes and compromised technician accounts, **not** a compromised server. Protection against a compromised server comes from signed approvals and device ceilings (§6.10.3).

##### 6.10.5.5 Workflow integration

Built-in **Huxley Agent** integration actions, mirroring RMM packs:

- `run_script` (device or group; returns a job), `get_job`, `get_job_output`, `wait_for_job` (built on `wait_for_callback`)
- `get_inventory`, `list_devices`
- triggers: `agent.device_enrolled`, `agent.device_offline`, `agent.inventory_changed`, `agent.task_rejected`

`agent.task_rejected` matters: an agent refusing a task (bad signature, wrong scope, ceiling) is a security event and goes to the audit log and SIEM export.

#### 6.10.6 Updates

- Delivered with **TUF** (The Update Framework). Root, targets, snapshot and timestamp roles are separate; offline root; protection against rollback, freeze and mix-and-match attacks. Every role's key is hybrid (§6.10.3.8): the root `ed25519+slh-dsa-sha2-256s`, the online roles `ed25519+ml-dsa-87`. The TUF spec allows custom key types, but `tough` only knows RSA, ECDSA and Ed25519, so A3 either extends it or implements the client side of the spec directly; the agent's update check is small enough that the latter may be simpler to audit.
- Every binary is also OS code-signed (Authenticode, Apple Developer ID + notarization). Those are classical and out of Huxley's hands, so every release artifact also has a detached `ed25519+ml-dsa-87` release signature, which is what Linux packages and `huxley agent verify` check. Agents trust updates through TUF, so the OS signatures are for installers, EDR and application control, not for the agent's own decisions.
- Staged rollout rings per org (canary → everyone), with automatic pause if the canary devices fail to report back.
- The agent never downgrades, unless the root-signed policy explicitly allows a rollback to a named version.
- Orgs can pin a version.

#### 6.10.7 Builds, installers and code signing

**Binaries are not generated per org or per instance.** Every Huxley install serves the same release build: reproducible, with an SBOM and Huxley's signatures. Reasons:

- Signing on demand would put a code-signing key on the server, which breaks the rule in §6.10.2.
- Reproducible, identical binaries are what customers, EDR vendors and auditors can check.

Per-org setup is passed **next to** the signed binary, never inside it:

- Windows: MSI public properties (`msiexec /i huxley-agent.msi ENROLL_TOKEN=… GATEWAY=… ROOT_FP=…`), or a `huxley-agent.toml` next to the MSI.
- macOS: a configuration profile (managed preferences) via MDM, or a config file read by the `.pkg` postinstall.
- Linux: `/etc/huxley-agent/agent.toml`, or flags to the install script.

The UI gives a ready-made install command and config file per org/token, and shows the **root key fingerprint** to pin.

##### 6.10.7.1 Bring your own code-signing cert

Since binaries are fixed, an implementor who wants their own signature **re-signs the official release**. That's supported:

- **Default:** Huxley-signed artifacts (Huxley's Windows cert, Apple Developer ID, release key). Nothing to set up.
- **Own signing:**
  - `huxley agent sign` (CLI) runs where the implementor's key lives, e.g. their CI, a signing machine, or with an HSM/cloud signer such as Azure Trusted Signing, a PKCS#11 HSM or a YubiKey. It removes our Authenticode signature and applies theirs (Windows); re-signs and notarizes with their Apple Developer account (macOS); adds their detached signature (Linux).
  - Before re-signing, it verifies the input against Huxley's release signatures and SBOM, so you can only re-sign a genuine release.
  - The signed artifacts are uploaded to Huxley, which only hosts them. **The signing key never touches the Huxley server.**
  - The implementor's own TUF targets key signs the update metadata for their artifacts. Agents installed with own signing pin that key instead of Huxley's.
  - The build is the same, so anyone can check that a re-signed binary is byte-identical to the official release apart from its signature.

Why someone would want this: EDR/AV allowlisting by their own publisher, application control (WDAC/AppLocker/Santa) rules they already have, and the client seeing their MSP's name as publisher.

##### 6.10.7.2 Bootstrap trust

A fresh install has to trust something. The agent pins the gateway CA and the org root key fingerprint from its install config. If the server is compromised at the moment a device is installed, it could serve config pointing to an attacker's root. Mitigations:

- Deploy through the MSP's own channel (Intune, GPO, MDM, RMM) with the root fingerprint as an explicit parameter, not fetched from Huxley.
- The fingerprint (SHA-384 over both public halves and the suite ID) is shown in the UI, in the client portal, and in the agent's local status command, so it can be checked out of band.
- Devices already enrolled aren't affected: they keep the root they pinned.

#### 6.10.8 Client control and transparency

Clients (in the portal, with a portal permission such as `portal:agents:manage`) can:

- see which of their devices have the agent, their ceiling, version and last check-in;
- see the root custody mode (§6.10.3.2) and the root fingerprint;
- see every run on their devices: script, approver(s), parameters (secrets redacted), output summary;
- **lower** the ceiling for their devices or groups (e.g. inventory only), or turn off ad-hoc scripts;
- require their own approval (a client contact's passkey) in addition to the MSP's for some or all scripts on their devices. This is a quorum rule in the policy;
- export the run history for audits. It fits GRC evidence collection (§8.18): "who can run code on our endpoints and what did they run" is a common questionnaire item.

Clients can't raise the ceiling beyond what's installed (§6.10.3.6), and they can't approve scripts on behalf of the MSP.

#### 6.10.9 Phasing

First decided (2026-12-02) for after 1.0. **Moved before 1.0 on 2026-12-06** (ADR-123): it's the most security-critical piece Huxley has and needs an external pen test, and testing it after 1.0 would mean a second, separate pen test. So every phase that adds attack surface (A1–A4) is built before 1.0, and the one external pen test covers the agent, the gateway, the signing flows and the update channel together with the rest of Huxley.

Each phase ships behind a feature flag and is off by default. Phases are built in order, since each depends on the one before.

| Phase | Contents | Notes |
|---|---|---|
| **A0** | STRIDE threat model, key hierarchy, wire formats (policy, approvals, envelopes) and the crypto suites (§6.10.3.8) as a tested crate | Also check that the RMM pack actions (run script, get job, get output) have the shape the Huxley Agent integration will use exactly, before the API freeze |
| **A1** | Agent (all three OSes), enrolment, gateway, agent CA, inventory → CMDB, local audit log, portal visibility | **No code execution.** Proves the infrastructure at low risk |
| **A2** | Root ceremony (both custody modes), hybrid approvals with passkeys, policy, task envelopes, script execution, Huxley Agent integration actions, blast-radius guard, client controls | The security-critical phase |
| **A3** | TUF updates, rollout rings, release signatures, `huxley agent sign` (BYO code signing) | |
| **A4** | Ad-hoc scripts (per-run passkey), client co-approval, CLI-only approval rules, GRC evidence hooks | |

The external review of the threat model happens with the pen test. Official builds need the project owner's signing certificates (§6.10.10); until then CI builds and tests on all three OSes with test keys.

#### 6.10.10 What it needs from people

- **Code-signing:** a Windows signing cert (e.g. Azure Trusted Signing) and an Apple Developer ID account for Huxley's official builds. The project owner has to set these up.
- **Signing macOS builds in CI** needs a macOS runner (GitHub-hosted is fine).
- **External review** of the threat model (A0) and the pen test, both part of the one pre-1.0 pen test.
- A **TUF root key ceremony** for Huxley's release root (offline, at least two hardware keys).

#### 6.10.11 Decisions

Decided 2026-12-02:

- **Lost root key:** §6.10.3.7.
- **Default ceiling:** §6.10.3.6.
- **Placement in the plan:** §6.10.9 (moved before 1.0 on 2026-12-06).
- **Cryptographic suites:** §6.10.3.8 (2026-12-06): CNSA 2.0 parameter sets, hybrid approvals, PQ-only key exchange to the gateway, SLH-DSA instead of LMS/XMSS for copied roots.
- **What approvers see:** §6.10.3.9 (2026-12-06): root ceremonies in the CLI only; CLI approvals that policy can require.
- **Blast-radius guard:** §6.10.5.4.
- **Licensing:** the agent is free, with no device limits, under the same license as Huxley. Limits are operational only: published tested capacity per gateway replica, scaled out by adding replicas.
- **Linux without systemd:** systemd only in A1; OpenRC/Alpine in a 1.x follow-up if asked for. The core process's network isolation is done in-agent (Landlock + seccomp, §6.10.4.2), so it doesn't depend on systemd.
- **Relays:** out of scope for A1–A4. Sites without direct internet use their existing HTTP(S) proxy (§6.10.4.3). If relays are built later, a relay only forwards the TLS connection without terminating it: mTLS stays end to end between agent and gateway, and tasks are signed, so a compromised relay can only drop traffic. Built on 2026-12-23 that way (ADR-138, §6.10.4.3).

Recorded in ADR-117, amended by ADR-123 (2026-12-06: before 1.0, and the cryptographic suites in §6.10.3.8). Build order: plan Phase 15.

---

## 7. Integrations Framework

### 7.1 OpenAPI import

1. An admin uploads or links an **OpenAPI 3.x spec** (Swagger 2.0 is auto-converted).
2. Huxley parses it into an **Integration Definition**:
   - **Actions**: one per operation (`operationId` or a generated name). Each action has an input schema (path, query, header, and body params merged) and an output schema (2xx response). Actions are grouped by tag.
   - **Auth schemes**: mapped from `securitySchemes` (API key in header/query/cookie, HTTP basic/bearer, OAuth2 client-credentials, OAuth2 authorization code with PKCE, OpenID Connect discovery). Additional custom schemes cover non-standard APIs, e.g., a token-exchange step (a mini-workflow) or AWS SigV4.
   - **Servers**: base URLs with variables, such as region or tenant subdomain, which become connection fields.
3. An **overlay editor** lets admins improve the import without editing the source spec: rename and hide actions, set friendly labels, choose pagination strategy (cursor, offset, link header, next-URL in body), configure rate limits, mark list actions as "pollable" and the item ID field, set retry rules, and define *resource models* used for datasets. Overlays are stored separately, so re-importing a newer spec version keeps customizations (diff shown on upgrade).
4. The result is a versioned integration. It can be exported as part of a pack.

### 7.2 Connections

- A connection is an instance of an integration's auth scheme plus server variables, owned by an org and optionally shared down (§5.2).
- OAuth2 authorization-code flows run in the UI with a consent redirect. Refresh tokens are rotated and stored encrypted. The refresh is serialized per connection with a distributed lock, so concurrent refreshes can't clobber each other.
- **Health checks**: an optional "test" action per integration. Connection status shows on dashboards, and expiring credentials raise notifications.
- **Multi-tenant partner patterns**: built-in support for the MSP pattern of one partner credential plus a per-client tenant ID, e.g., Microsoft GDAP/Partner Center, where a parent connection plus a child org variable equals the effective connection.

### 7.3 Integration packs

These are packs Huxley publishes to its community pack registry (packs.usehuxley.io), not built into the binary (ADR-118). Their source lives in the monorepo's `packs/` folder, next to the engine tests that exercise them, and the registry repository publishes them from a pinned commit. Instances install them from a configured registry, or by uploading the `.hxpack` when offline. They're built on the same OpenAPI mechanism with overlays: **Microsoft Graph / M365** (users, groups, licenses, mail, Teams), **Microsoft Partner Center / GDAP**, **Entra ID** (also used for OIDC), **Azure Resource Manager**, **Google Workspace**, plus later the common MSP tools (RMMs such as NinjaOne, Datto, ConnectWise Automate, N-able; IT Glue/Hudu; distributors such as Pax8, Ingram, TD SYNNEX; Dell/Lenovo/HP warranty APIs; QuickBooks Online/Xero). The community can add more as packs.

**On-prem execution through integrations.** RMM packs include script and job execution actions (run a script on a device or group, get the job's status and output). Workflows can therefore act inside customer networks without a Huxley agent (§6.9). Intune remediations and Azure Arc Run Command cover cloud-managed devices.

---

## 8. Platform Modules

All modules can be turned off (§8.0) and share the same patterns:

- Entities are owned by an org and protected by RBAC.
- Entities support **custom fields** (typed, per entity type, with optional scope to an org subtree), **tags**, **attachments**, an **activity timeline**, and **audit**.
- Every create, update, or state change emits a **domain event**.
- Every user-facing operation is also a **`core.*` workflow action**.

### 8.0 Feature modules and toggles

Everything outside the core platform is a **feature module** that an administrator can turn on or off. An MSP that only wants an automation engine runs Huxley with every module off and never sees ticketing, sales, or billing.

**Always on (core):** organizations, users, RBAC, audit, settings, the automation engine (workflows, triggers, scripts, forms, snippets, webhooks, callbacks), integrations and connections, organization variables, datasets, packs, Git sync, the AI assistant and MCP server, notifications, and analytics over core and dataset data.

**Toggleable modules:**

| Module | Covers | Requires |
|---|---|---|
| `crm` | Companies, contacts, sites, client 360 view | none |
| `servicedesk` | Tickets, queues, SLAs, mailbox ingestion, dispatch | `crm` |
| `cmdb` | Assets, relationships, dependency map | `crm` |
| `knowledge` | Knowledge base, client documentation | none |
| `contracts` | Agreements, warranties, product catalog | `crm` |
| `change` | Change and problem management | `servicedesk` |
| `projects` | Projects, templates, resource planning | `crm` |
| `inventory` | Stock, warehouses, purchase orders | `contracts` |
| `sales` | Pipeline, CPQ, sales orders | `crm`, `contracts` |
| `cx` | CSAT, NPS, client health | `servicedesk` |
| `billing` | Invoice generation, accounting sync | `contracts` |
| `expenses` | Expense tracking, reimbursement, billable expenses (§8.16) | none |
| `portal` | Client portal | `crm` |
| `workforce` | Skills, certifications, availability, timesheets (§8.15) | none |
| `advisory` | vCIO/vCISO: standards and alignment reviews, recommendations, roadmaps, technology budgets, business reviews (QBR/EBR) (§8.17) | `crm` |
| `grc` | Compliance frameworks, controls, evidence, assessments, risk register, policies, vendor risk (§8.18) | none |

**How a module plugs in.** Each module registers a manifest with the platform's module registry:
- its permissions
- its API routes
- its navigation entries and pages
- its domain events and `core.*` workflow actions
- its built-in pack of system workflows
- its search and reporting data sources

The registry is the single place that decides whether any of these are active.

**What turning a module off does:**
- Its navigation, pages, and command-palette entries disappear.
- Its API routes return `404` with problem type `module-disabled`, and its MCP tools are withdrawn.
- Its permissions are hidden from role editors, and its `core.*` actions are unavailable to new workflow versions.
- Its system workflows are paused, and its data sources leave the report builder.
- **Data is kept.** Turning a module back on restores everything as it was. Removing a module's data is a separate, explicit, audited admin action.

**Rules:**
- Enabling a module also enables what it requires, after confirmation.
- A module can't be disabled while an enabled module depends on it.
- Published workflows that call a disabled module's actions are flagged in the UI and fail with a clear error, rather than failing silently.
- Module settings are instance-wide by default and can be narrowed per provider org. For example, under one owner, one MSP brand might use the service desk while another runs automation only.
- Enabling and disabling require the `platform:modules:manage` permission and are audited.

**Setup.** `huxley admin bootstrap` and the first-run setup offer presets: *Automation only* (no modules), *Service desk* (`crm`, `servicedesk`, `cmdb`, `knowledge`, `portal`), and *Full PSA* (everything). Modules can be changed later at any time.

### 8.1 Companies, contacts, sites (CRM base)

- Client orgs *are* companies. Data: **sites** (addresses, hours, timezone), **contacts** (people at the client, optionally linked to a portal user and to directory identities like the Entra object ID), **company types/statuses**, and relationships (vendor, partner, prospect).
- A contact can belong to multiple companies with a primary.
- **Client 360 view** (technician): a header with health score, SLA status, and open items. Tabs: overview, tickets, assets, contacts, contracts, documents/KB, sales, invoices, runs, **Actions** (forms), and integration-sourced panels (e.g., M365 license summary from a dataset).

### 8.2 Service desk / ticketing (ITIL-aligned)

- **Ticket types**: Incident, Service Request, Problem, Change (§8.6), plus custom types. Each type has its own status workflow (status machine with allowed transitions and required fields per transition), forms, and templates.
- **Service queues, not boards**: tickets belong to a **queue** (e.g., *L1 Service Desk*, *Projects*, *Security Ops*). Queues define membership (technicians/teams), default SLA, routing rules, intake channels, and visibility. Technicians work from **My Work** (assigned to me), **queue views** (saved, shareable filtered lists with columns and sort), and an optional kanban *visualization* of a view (a visualization only, not the ownership model).
- **Priority matrix**: impact × urgency → priority, configurable.
- **SLA engine**: SLA policies with first-response, next-response, and resolution targets per priority. **Business-hours calendars** (holidays, timezone per site/company), pause-on-status (e.g., *Waiting on Client*), warnings and breach events (`sla.warning`, `sla.breached`) feeding escalation workflows. The scheduler drives SLA clocks.
- **Ticket features**: notes (public/internal/resolution), email threading, time entries (billable, work type, linked to agreement), tasks/checklists, parent/child and related tickets, merge, split, bulk edit, watchers/CC, attachments, a **collision indicator** (who's viewing or typing), canned responses with Jinja, macros (run a workflow from a ticket), and ticket templates.
- **Assignment and dispatch**: manual, round-robin, load-balanced, skill-based, or AI-assisted (§8.8), configured as a system workflow per queue. Skill-based and AI dispatch draw on people's skills, certifications and availability (§8.15). Without the `workforce` module, dispatch falls back to load and round-robin. A dispatch board/calendar provides scheduling.
- **Intake channels**: email (§8.4), portal, forms, API, webhooks, phone integrations (via workflows), chat/Teams (later).

### 8.3 Notifications

- A central notification service with channels: in-app (real-time), email, Teams/Slack (via integration actions), web push.
- User preferences set per event type. Rules are themselves system workflows, so admins can customize them.

### 8.4 Mailbox ingestion (M365 and IMAP)

- **Mailbox connections**: M365 via Graph (app registration, either per-mailbox delegated or application access policy scoped) or IMAP/SMTP with OAuth2 XOAUTH2 or a password.
- System workflow **"Poll mailbox"**: Graph delta queries (with optional change notifications/subscriptions for near-real-time) or IMAP IDLE with a polling fallback. It emits `email.received` with the parsed message (headers, bodies, attachments to object storage).
- System workflow **"Email to ticket"**:
  - Threading by `In-Reply-To`/`References`, a subject token `[HX#12345]`, and a hidden reply marker.
  - Sender → contact → company match, with an unknown-sender policy.
  - Spam and auto-reply detection, plus loop protection (rate and header checks).
  - Strips quoted replies and signatures (configurable) and creates a ticket or adds a note.
- Outbound mail goes through Graph `sendMail` or SMTP, with per-queue "from" addresses and DKIM-friendly configuration guidance.
- The instance's own email (sign-in links, invitations, password resets, notifications, `core.email`) goes through one SMTP server or Microsoft Graph app registration, set up in the database: in the first-run wizard, under Settings → Email, or with `huxley admin email`. Its password or client secret is sealed like connection secrets (ADR-121).

### 8.5 Assets, configuration and knowledge management

- **Assets / Configuration Items (CIs)**: CI types (workstation, server, network device, SaaS tenant, license, domain, certificate, application, …). Each type has a custom field schema, lifecycle status, owner/contact, site, and warranty.
- **Relationships and dependency mapping**: typed edges (`runs_on`, `depends_on`, `connects_to`, `hosts`, `licensed_by`, `backs_up`). Visualized as an interactive **SvelteFlow map** with impact analysis ("what breaks if this goes down?"), used by change management and incident correlation.
- **Discovery and sync**: assets are populated from integrations (RMM, M365, Azure) via **dataset → asset mapping rules**, with match keys (serial, MAC, hostname, object ID), conflict policy, and a provenance record per field.
- **Knowledge base**: articles with rich text and markdown, versioning, review/approval workflow, visibility (internal, client-specific, portal public), categories, linked to tickets, assets, and companies. Full-text search plus semantic search (pgvector). **Auto-documentation** (§8.8) can draft articles from resolved tickets.
- **Documentation / passwords**: a structured client documentation area. A credential vault is optional, uses the same envelope encryption, and logs every reveal as an audit event.

### 8.6 Change management

- Change types: standard (pre-approved templates), normal, emergency.
- Fields: risk assessment (questionnaire → risk score), impact (affected CIs from the dependency map), implementation, backout, and test plans, plus schedule windows.
- **Approvals / CAB**: approval policies (by risk, type, affected client) built on `approval` steps. Approvers can be internal or client contacts via the portal or email links.
- **Change calendar** with freeze/blackout windows and conflict detection.
- Post-implementation review. Changes link to the incidents and problems they resolve or cause.

### 8.7 Contracts, warranties, stock and inventory

- **Agreements/contracts**: managed services (per user/device/flat), block hours/retainers, time & materials, project. Coverage rules (which work types and CIs are covered), rate cards, and SLA policy binding. **Recurring billing lines** feed billing (§8.11). Renewal tracking emits `contract.renewal_due`.
- **Warranties**: per asset (start, end, type, provider). The *Warranty lookup* system workflow uses vendor integrations, and `asset.warranty_expiring` events drive renewal opportunities.
- **Product catalog**: products/services, SKUs, vendors, cost/price, bundles.
- **Inventory**: warehouses/locations (including technician vehicles), stock levels, serial/lot tracking, movements (receive, transfer, allocate to ticket/project/order, consume, return, RMA), reorder points emitting `stock.low`.

### 8.8 AI capabilities

All AI features go through a **provider abstraction** (BYOK). Supported providers include Anthropic, OpenAI, Azure OpenAI, and OpenAI-compatible endpoints such as Ollama or vLLM for fully self-hosted setups. Each org configures its provider; children can inherit it.

**Each AI feature is a system workflow** using `ai.*` steps, so MSPs can tune prompts, swap models, add guardrails, or turn features off.

| Feature | Behavior |
|---|---|
| **Sentiment analysis** | On each inbound message, store sentiment score, label, and confidence. Trend is aggregated per ticket, contact, and company. |
| **Triage** | Suggest or apply ticket type, category, priority (impact/urgency), and queue. Modes: suggest-only, or auto-apply above a confidence threshold. |
| **Dispatch** | Recommend the assignee using skills and certifications (§8.15), current load, availability/schedule and time off, past resolution history, and client familiarity. Certifications a ticket requires are hard constraints; the rest are weighed. Each recommendation shows its reasons. |
| **Skill gaps** | Flag work no available person is qualified for, and certifications expiring that queues or partner programs depend on. |
| **Ticket insights** | Summary, extracted entities (users, devices, error codes), similar past tickets, suggested KB articles, suggested next actions or Actions (forms). |
| **Auto-documentation** | On resolve, draft a resolution summary, time-entry notes, and an optional KB article draft (enters the review workflow). Draft time entries from a technician's ticket activity for them to confirm on their timesheet. |
| **Client health** | See §8.9. |
| **AI assistant** | Chat in the app (side panel, context-aware of the current page: ticket, client, workflow). Uses Huxley's MCP tools under the **user's own permissions**. Can answer questions, run Actions (with confirmation), and build workflows. |
| **Advisory and GRC** | Draft business review summaries and talking points that cite the review's data (§8.17). Suggest recommendations from misalignments and risks. Suggest which evidence supports which control, pre-fill questionnaires with cited answers, draft policies from templates, and suggest risks from findings (§8.18). Everything is a draft for a person to confirm. |

Guardrails:

- PII and secret redaction before prompts (configurable).
- Per-org opt-in for each feature.
- Token and cost budgets per org.
- Every AI call is logged (prompt metadata and token counts; full prompts optional).
- Every AI-applied change is labeled and reversible.
- **Embeddings** in pgvector power similar-ticket and KB search.

### 8.9 Customer experience: CSAT, NPS, client health

- **CSAT**: a survey sent on ticket resolution (configurable sampling and per-company opt-out), 1–5 or thumbs, with comments. One-click email links plus portal.
- **NPS**: periodic campaigns per company/contact list (system scheduled workflow).
- **Client health score**: a weighted, configurable model over sentiment trend, CSAT average and trend, NPS, SLA breach rate, ticket volume anomalies, reopen rate, overdue invoices, and contract renewal proximity. Each company gets a score, trend, and *reasons*. An `client.health_declining` event lets account managers be alerted or create follow-up tasks automatically.

### 8.10 Sales, CPQ and procurement

- **Leads → Opportunities**: lead capture (forms, email, API), qualification, conversion to opportunity plus company/contact.
- **Pipeline**: configurable stages with probability, a kanban plus list view, a stage-change history, and win/loss reasons.
- **Activities and communications**: tasks, calls, meetings, and emails logged against leads, opportunities, and companies. Email logging uses Graph/IMAP sync plus a BCC address. Meetings can be logged from the synced calendars (§8.15).
- **Forecasting**: weighted pipeline by period, rep, and team, plus commit/best-case categories and quota attainment.
- **Quoting (CPQ)**:
  - Quote builder from the product catalog and bundles, with distributor pricing lookups via integrations.
  - Margin and markup rules, recurring vs one-time lines, options/alternates, and branded quote templates (HTML → PDF).
  - A quote version history and a client acceptance page (portal/public link with e-signature capture and audit trail).
  - **Internal review and approval before a quote is sent.** The review model is shared with invoices (§8.11):
    - **When it's needed is customizable.** Rules on the quote decide whether review is needed and who reviews it: total, margin or discount past a threshold, product categories, a new client, the sales rep, or any field. With no rule matching, a quote can go straight out.
    - **The approval itself is a workflow.** It's a built-in pack using the approval step, like change approvals (§8.6), so chains, parallel reviewers, levels, escalations and timeouts are editable like any workflow.
    - **A review thread on the quote:** comments, on the whole quote or on a line, with `@mentions` that notify (in the app and by email). Threads can be resolved.
    - Reviewers approve, request changes or reject. A resubmitted quote shows what changed since the reviewed version.
    - **It can't be sent until approved,** except by someone with an override permission, which is recorded.
    - Every step is in the quote's audit trail, and raises events (`quote.submitted_for_review`, `quote.approved`, `quote.changes_requested`, `quote.rejected`).
- **Orders**: accepted quote → **Sales Order** → generates **Purchase Orders** to vendors (consolidated by vendor) → receiving into inventory → allocation/fulfillment → billing. Recurring lines can create or update agreements.
- **Presales scoping for projects**: a workspace on an opportunity where the work is scoped before it's quoted. It produces three linked artifacts, each drafted by AI (with the customer's own provider, §8.8) and edited and approved by people. They then assemble the quote.
  - **Discovery:** what the scoping draws on.
    - meeting notes, call transcripts and uploaded documents (RFPs, site surveys)
    - the client's environment from the CMDB (users, sites, devices, licences, lifecycle)
    - the client's agreements and history
    - similar past opportunities and projects (by meaning, §8.8)
  - **Scope of Work (SOW) builder:**
    - Sections from a template per kind of engagement: objectives, in scope, out of scope, deliverables, assumptions, client responsibilities, acceptance criteria, timeline, change control.
    - AI drafts each section from discovery and past SOWs, citing what it drew on. It never invents facts: gaps become open questions for the sales engineer.
    - Versioned, with a branded document that is attached to the quote and signed with it.
  - **Work Breakdown Structure (WBS) generator:**
    - Phases, tasks, milestones and dependencies, each task with hours by role and a low/likely/high estimate, drafted from the SOW's deliverables.
    - Grounded in actuals, not guesses: project templates (§8.14), and the hours logged against similar past projects' tasks.
    - Contingency is set by risk.
    - Every SOW deliverable must map to WBS tasks, and gaps are flagged.
  - **Bill of Materials (BOM) generator:**
    - Hardware, software, licences and third-party services, drafted from the SOW and the client's environment. For example, 45 users and 3 sites become licences, firewalls and access points.
    - Quantities follow drivers (users, sites, devices), so changing one updates the lines.
    - Lines are matched to the product catalog, with distributor pricing and availability (CPQ), alternates, and warnings for end-of-life or incompatible items.
  - **Quote assembly:**
    - WBS hours × the rate card become labour lines, priced per the billing method (fixed fee, by milestone, T&M, not-to-exceed, §8.14).
    - BOM lines become product lines under the margin rules, with recurring services alongside.
    - Consistency checks run before sending: every deliverable is costed, and every BOM item is referenced in the scope.
  - **On a win:** the WBS becomes the project (phases, tasks, estimates, budget, billing method; §8.14), and the BOM feeds the sales order and purchase orders.
  - **Learning:** when the project closes, estimated hours are compared with actuals by task and role, and the comparison feeds the next WBS.

### 8.11 Invoice generation and accounting sync

Huxley **generates** invoices from the work and sales it tracks, then **syncs** them to the MSP's accounting system through integrations. Huxley is the source of truth for *what to bill*. The accounting system is the system of record for posted invoices, payments, AR, and tax filing. Huxley does not process payments itself.

- **Invoice sources**:
  - Billable time entries. Agreement-aware: each entry is classified as covered or billable. Optionally only time on approved timesheets (§8.15).
  - Expenses.
  - Project billing (§8.14): fixed fee, milestone, T&M, not-to-exceed.
  - Product and sales order lines.
  - Agreement recurring charges, with proration and usage-based quantities from datasets (e.g., M365 seat counts).
- **Billing runs**: select period/companies → system generates invoice drafts → review (line edits, holds, notes, PDF preview) → approve → sync. Generated sources are marked billed so nothing is billed twice. Unbilled work in progress is always visible.
- **Internal invoice approval before anything leaves Huxley.** No invoice is sent to a client, or synced to the accounting system or any other integration, until it's approved. It uses the same review model as quotes (§8.10):
  - customizable rules (total, change from last period, credit memos, new clients, lines edited by hand, specific clients)
  - the approval as an editable workflow
  - review threads with line comments and `@mentions`
  - approve, request changes or reject, with a diff on resubmission
  - an audited override
  - Whole billing runs can be approved in one pass, with the exceptions flagged.
- **Accounting sync**: built-in QuickBooks Online and Xero packs plus others via integrations. The sync itself is a system workflow, so MSPs can adapt it or add other accounting platforms. It has three parts:
  - A mapping UI: companies ↔ customers, products/work types ↔ items, tax codes, classes/tracking categories, currencies.
  - Sync status per invoice.
  - An error queue with retry.
- **Status back-sync**: payment status, balance, and overdue state flow back from the accounting system onto the company record. They are used by the client portal, client health (§8.9), and optional credit-hold events (`company.credit_hold`).
- **Tax**: Huxley applies tax codes per line for preview, and the accounting system's calculation is authoritative. Multi-currency is in the model but optional.
- **Corrections**: after an invoice syncs it is locked in Huxley. Adjustments are made as credit memos generated and synced the same way.
- **Data model rule**: monetary values use `numeric(18,4)` with an explicit currency.

### 8.12 Analytics, reporting and dashboards

- **Semantic data layer**: a curated, permission-aware catalog of queryable *data sources*. These include core entities (tickets, time entries, assets, invoices…), with fields, joins, and measures defined once, plus **datasets** (§9). Users never write raw SQL by default. Queries compile from a structured query spec to parameterized SQL, with RLS and RBAC applied.
- **Widget builder**: choose a data source → fields, filters, group-by, measures → visualization (number/KPI, table, bar, line, area, pie, heatmap, gauge, list, map). Supports drill-through to records.
- **Dashboard builder**: grid layout, global filters (date range, company, queue), per-user, per-team, and per-org dashboards, and live refresh.
- **Reports**: tabular or paginated, exportable (CSV, XLSX, PDF), scheduled delivery via a system workflow.
- **Publishing workflow**: personal → *submit for publishing* → reviewer approves → published to selected roles, teams, orgs, or the client portal. Published items are versioned. Consumers can clone them.
- Heavy queries can be routed to a **read replica**. Results are cached with TTL. Query cost limits and timeouts apply.

### 8.13 Client portal

- A separate SvelteKit app (`portal`), white-labeled per provider org (logo, colors, domain/subdomain), and optionally per client.
- **Portal users** are contacts with portal access. Auth: local (magic link and/or password + MFA), or **OIDC with the client's own IdP** (e.g., the client's Entra tenant, matched by domain).
- Capabilities, all gated by **portal RBAC** (§11):
  - Tickets: view, create, comment, approve, CSAT.
  - Service catalog: forms that trigger workflows.
  - Assets, KB, published dashboards/widgets.
  - Quotes (accept), invoices (view, with links to the accounting system's view/pay page when available), project status, change approvals.
  - Advisory and GRC: the roadmap and budget, decisions on recommendations, business review pages, compliance status and the shared responsibility matrix, evidence requests, risk acceptance, and policy attestation (§8.17, §8.18).
  - Company-admin contacts can manage their colleagues' access.

### 8.14 Project management

- **Projects** belong to a client company. They can be linked to an opportunity/sales order, an agreement, and a project manager. Each project has a type, status workflow, start/end dates, and a health indicator (on track / at risk / off track, with reasons).
- **Structure**: phases → tasks → checklists, plus milestones. Tasks have finish-to-start dependencies.
- **Project tasks are tickets** (ticket type *Project Task*) in a project queue. Technicians see them in **My Work** next to service tickets and log time the same way. Notes, attachments, SLAs (optional), and automation work identically.
- **Templates**: reusable project templates (e.g., *New client onboarding*, *M365 migration*, *Server refresh*) with phases, tasks, default estimates, and attached workflows. A system workflow can create a project from a template when a sales order is approved (§8.10).
- **Views**: list, board (by status or phase), timeline/Gantt with dependencies and the critical path, and a calendar.
- **Resource planning**: estimated hours per task and role. A capacity view per technician/team is shared with the dispatch calendar (§8.2), with over-allocation warnings.
- **Budgets and actuals**: hour and cost budgets per project and phase, compared against time entries, expenses, and allocated products. Threshold events (`project.budget_threshold`) fire at configurable percentages.
- **Billing methods**: fixed fee (optionally split by milestone), T&M, not-to-exceed, or covered by an agreement. These feed invoice generation (§8.11).
- **Scope change requests**: change requests with client approval (portal/email via `approval` steps) adjust budget and schedule. These are separate from ITIL changes (§8.6) but can link to them.
- **Client visibility**: optional portal project view with milestones, status updates, and client-facing tasks.
- **Status reports**: scheduled project status summaries, AI-drafted from task progress and notes, sent to clients via workflow.
- **Events**: `project.created`, `project.status_changed`, `project.milestone_reached`, `project.task_completed`, `project.budget_threshold`, `project.overdue`.

---

### 8.15 Workforce: skills, certifications, availability and timesheets

The `workforce` module describes the MSP's people: what they can do, when they're available, and the time they work. Dispatch, project resource planning and billing all use it.

- **Skills:**
  - A skills catalog, in categories such as *Microsoft 365*, *Networking* or *Security*. Each skill is rated on levels: *learning*, *working*, *proficient*, *expert*.
  - Each person has skills at a level. A level is either self-assessed or verified by a lead, with who verified it and when.
  - **Requirements:** queues, ticket types and ticket templates can require skills, with a minimum level. AI triage (§8.8) can also suggest the skills a ticket needs.
  - A **skills matrix** view shows people against skills, with gaps highlighted per queue or team.
- **Certifications:**
  - A catalog of certifications, each with a vendor, name, code, and validity period, such as Microsoft *Azure Administrator* or Cisco *CCNA*.
  - What a person holds: when earned, when it expires, the credential ID and verification link, and an evidence attachment.
  - **Expiry events:** `certification.expiring` (at configurable lead times) and `certification.expired` feed a default reminder workflow, to the person and their lead.
  - **Hard requirements:** a queue or ticket type can require a certification. Dispatch then only assigns its work to someone holding it, unexpired. This suits regulated clients, or vendors that require certified engineers.
  - **Partner-program coverage:** for example, how many people hold each certification a vendor partner program counts, and when that will change.
- **Availability:**
  - **Working schedule:** each person has a working schedule (hours per weekday, timezone), which defaults from their team.
  - **Time off:** requested and approved through the approval step.
  - **Calendar sync:** people's work calendars, so Huxley knows when they're actually busy:
    - **Sources:**
      - Microsoft 365 (Graph) and Google Workspace. An admin consents once for the tenant or domain and picks who's synced; a person can also connect their own calendar.
      - A read-only ICS feed URL for anything else.
    - **Reading:**
      - Free/busy blocks (start, end, busy, tentative or out of office) are kept per person, a few weeks back and ahead.
      - Changes arrive by push (Graph change notifications, Google push channels), with periodic delta sync as the fallback and to catch missed notifications.
      - Private events are stored as *Busy* only. Titles are kept only where the admin allows it, and are shown only to the person and dispatchers.
    - **Writing:** dispatched appointments and scheduled project work are written to the person's calendar (an event Huxley owns, linked to the ticket), and updated or removed when the work moves, is reassigned or is cancelled. Writing is opt-in per connection.
    - **Conflicts:** an appointment overlapping a busy block is flagged when it's booked. A calendar change that newly conflicts with booked work raises `calendar.conflict`, which a workflow can route to the dispatcher.
    - **Out of office** in the calendar counts as away, alongside time off approved in Huxley.
  - **Uses:**
    - Dispatch skips people who are away, outside their hours, or busy in their calendar, and only offers slots that are actually free.
    - Capacity planning (§8.14) uses expected hours, less calendar time that's busy.
    - Timesheets compare logged time against expected time.
- **Time entries:**
  - Logged on tickets and project tasks (§8.2, §8.14), or as non-ticket time with a work type: *admin*, *internal meeting*, *training*, *travel* or *time off*.
  - Each entry is billable or not, has a work type and notes, and can be linked to an agreement.
  - Technicians can use a timer, and AI can draft entries from their ticket activity for them to confirm.
- **Timesheets:**
  - A timesheet covers a period, weekly by default and configurable.
  - **Flow:** the person submits it, their lead (team lead, manager, or a configured approver) approves it or rejects it with comments, and approved timesheets lock their entries.
  - **Corrections:** reopening an approved timesheet is audited and goes back through review.
  - **Reminders** are system workflows, so their rules can be changed. They go out for:
    - unsubmitted or late timesheets
    - days logged under expected hours
    - entries missing notes
  - **Uses:** billing runs can use only approved time (§8.11). A payroll export (CSV, or an integration pack) uses approved time and time off.
- **Analysis** (dashboards in §8.12):
  - utilization: billable over available hours
  - billable percentage
  - hours by client, agreement, work type and queue
  - overtime and under-logging
  - estimate against actual on tickets and project tasks
  - trends per person and team
- **Permissions:**
  - `workforce:read`
  - `workforce:manage`: catalogs, people's skills and certifications.
  - `timesheet:submit`: one's own.
  - `timesheet:approve`, scoped to the people one leads.

### 8.16 Expenses

The `expenses` module tracks money people spend. It covers the MSP's own costs, reimbursing staff, and expenses billed to clients through the ticket or project they were for.

- **Expense entries:**
  - date, amount and currency, a category (mileage, travel, meals, parts, software, subcontractor or custom), the vendor, notes and receipts (photos or PDFs, with AI reading the amount, date and vendor for the person to confirm, §8.8)
  - billable or not; reimbursable or company-paid
  - tax
- **Attached to work:** an expense can belong to a ticket, a project (a phase or task, §8.14) or a client, or be internal. On a ticket or project it shows beside the time logged.
  - Billable expenses carry a markup (by category or agreement), and are evaluated against agreement coverage like time.
  - They count against project budgets: cost budgets, and burn.
- **Mileage:** distance × a configurable rate, with a start and end, or a route.
- **Reports and approval:**
  - People group expenses into reports, which go to their lead (or a configured approver) for approval through the approval step. Approval chains are workflows.
  - Approve, reject or request changes, with comments.
  - Approved reports lock their entries.
  - Policies flag what's over a limit, missing a receipt or out of policy.
- **Reimbursement:** approved reimbursable expenses are marked paid when reimbursed, with an export, or synced to the accounting system as bills or expense claims through the accounting integrations (§8.11).
- **Billing:** approved billable expenses are invoice sources (§8.11). They're marked billed once invoiced, so nothing is billed twice.
- **Cards and imports:** company card transactions can be imported (CSV, or through integrations) and matched to entries.
- **Events** (`expense.submitted`, `expense.approved`, `expense_report.approved`, `expense.reimbursed`) let workflows automate the rest.

### 8.17 Advisory: vCIO and vCISO

The `advisory` module covers the strategic side of managed services: the vCIO and vCISO work of reviewing a client's technology and security, planning what to change, budgeting for it, and presenting it in business reviews. It uses the data other modules already hold (tickets, SLAs, CSAT, client health, assets, warranties, agreements, compliance and risk) rather than asking anyone to type it in again.

- **Client profile:**
  - Business goals and priorities, key stakeholders (decision maker, finance, technical contact, champion), and the advisors assigned (vCIO, vCISO, account manager).
  - A **service tier** that sets the review cadence and which review templates apply.
  - A one-page **strategic plan** per client: goals, alignment and risk posture, the roadmap and the budget.
- **Standards and alignment reviews:**
  - A **standards library** of the MSP's best practices, in categories such as *Identity*, *Backup*, *Endpoint*, *Network* and *Business continuity*. Each standard has:
    - the question, and why it matters, in business language
    - how to check it, its priority, and the usual remedy
    - optional scope to client types or tiers, inherited down the org tree
  - The library ships as a built-in pack that the MSP edits.
  - **Alignment reviews** check a client against the standards. Each standard is marked aligned, misaligned, not applicable (with a reason) or not reviewed, with notes and evidence. Reviews are assigned as tasks with due dates, and each standard has its own review interval (quarterly, annually).
  - **Automatic checks:** a standard can have a check, either a workflow or a dataset query. Examples: MFA enforced for every M365 user, backups succeeded in the last 24 hours, no unsupported operating systems in the CMDB. Checks run on a schedule and before each review, pre-fill the answer with the data as evidence, and raise `standard.misaligned` when a client drifts.
  - An **alignment score** per client and category, with a trend. It feeds client health (§8.9).
- **Recommendations and initiatives:**
  - A **recommendation** comes from a misalignment, a risk (§8.18), an expiring warranty or end-of-life asset (§8.5, §8.7), a ticket trend, or is written by hand. It has a business-language description, priority, estimated one-time and recurring cost, effort, and a target quarter.
  - Related recommendations group into **initiatives**, such as *Zero-trust identity* or *Server refresh 2027*.
  - The client approves, defers or declines each one, in a review meeting or in the portal. A decline is recorded with who declined and when, and can raise a risk acceptance (§8.18).
  - An approved initiative becomes an opportunity and quote (§8.10, with presales scoping), a project from a template (§8.14), or tickets. Its status follows that work.
- **Roadmap:** initiatives on a multi-year quarterly timeline per client, with status, cost and dependencies. Advisors drag to reschedule. The client sees it in the portal.
- **Technology budget:**
  - A multi-year budget per client, built from the roadmap (one-time and recurring), current agreements (§8.7), and the lifecycle forecast.
  - By category, quarter and year, with scenarios such as *minimum* and *recommended*.
  - Actuals fill in as quotes are accepted and invoices go out (§8.11). Exportable.
- **Asset lifecycle forecast:** from the CMDB and warranties, the hardware and software reaching end of warranty, end of support, or a configured age, with replacement costs from the catalog. It feeds recommendations and the budget.
- **Business reviews (QBR and EBR):**
  - **Cadence:** each tier has a review schedule, for example quarterly business reviews for one tier and twice-yearly executive business reviews for another. A system workflow creates the next review, assigns its prep tasks, and raises `review.due` ahead of time.
  - **Templates** define the agenda and sections:
    - service summary (ticket volume, SLA, CSAT, top issues) and client health
    - alignment score and what changed
    - security and compliance posture, and top risks (§8.18)
    - roadmap progress, budget, and recommendations for decision
    - custom sections: text, report widgets (§8.12), dataset queries
  - Templates are written per audience: an EBR for executives is short and business-level, a QBR carries more operational detail, and a security review is for the vCISO.
  - **Preparation:**
    - The review is assembled from live data for its period, then frozen as a snapshot so it doesn't change after delivery.
    - AI drafts an executive summary and talking points that cite the data (§8.8), for the advisor to edit.
    - Internal review before it's sent is optional, using the same review model as quotes (§8.10).
  - **Scheduling:** times are proposed from attendees' calendars (§8.15), invites are sent, and the meeting is linked to the review.
  - **Delivery:** a presentation mode in the app, a branded PDF, and a portal page the client can come back to.
  - **During and after:**
    - attendance and notes
    - a decision on each recommendation, recorded per item
    - action items for the MSP or the client, with owners and due dates
    - a follow-up summary to attendees
    - open action items carry into the next review
  - Every past review per client stays available, with what was decided.
- **vCISO work** uses the same reviews, recommendations and roadmap, with the `grc` module (§8.18) providing frameworks, controls, risks and policies. The security review template covers posture by framework, control status, open risks and acceptances, security incidents, awareness-training results and vulnerability trends (from integrations, through datasets), and cyber-insurance questionnaire readiness.
- **Advisor workload:** a dashboard of upcoming reviews, overdue preparation, clients past their review cadence, stale alignment reviews, and decisions waiting on clients.
- **Events:** `review.scheduled`, `review.due`, `review.delivered`, `standard.misaligned`, `recommendation.approved`, `recommendation.declined`, `initiative.status_changed`, `action_item.overdue`.
- **Permissions:**
  - `advisory:read`
  - `advisory:manage`: the standards library, templates and tiers.
  - `advisory:advise`: run reviews and manage recommendations, roadmaps and budgets, scoped to the clients one advises.

### 8.18 Governance, risk and compliance (GRC)

The `grc` module tracks compliance with frameworks and manages risk. It serves client organizations, as the MSP's vCISO or compliance service, and the MSP itself, for its own SOC 2, ISO 27001 or Cyber Essentials work. Any org in the tree can run its own compliance program.

- **Frameworks:**
  - A framework is versioned content: its requirements in a hierarchy (for example function → category → subcategory), with identifiers, titles, guidance and, where the framework has them, assessment objectives.
  - Frameworks are imported from **OSCAL** catalogs (NIST's machine-readable format) or CSV/JSON, and distributed as packs. They update without a Huxley release, and a new version sits beside the old one with a mapping between them.
  - **Built in**, where the licence allows redistribution: NIST CSF 2.0, NIST SP 800-53 Rev. 5 (with the SP 800-53B baselines as profiles), NIST SP 800-171 Rev. 3, and the HIPAA Security Rule. CMMC 2.0 Level 2 assesses against SP 800-171 **Rev. 2** (32 CFR 170), which NIST doesn't publish in OSCAL; it's added once there's a redistributable machine-readable source. Other government frameworks (such as the ASD Essential Eight and UK Cyber Essentials) are added after checking each licence.
  - **Bring your own copy:** frameworks whose text is copyrighted or licence-restricted (ISO/IEC 27001, SOC 2 Trust Services Criteria, PCI DSS, CIS Controls) are not shipped with their text. The MSP imports its licensed copy, and Huxley can ship identifiers and mappings where that's permitted (§18.2).
- **Controls and mappings:**
  - The MSP keeps a **control set**: the controls it implements, such as *MFA for all users* or *Immutable backups*. Each is mapped to requirements in any number of frameworks, so implementing it once counts towards every framework it maps to.
  - Mappings between frameworks ship from authoritative sources where they exist (NIST OLIR, the CSF 2.0 informative references), and can be edited.
  - An advisory standard (§8.17) can satisfy a control, so an alignment check is also compliance evidence.
- **Compliance programs:**
  - **Scope:** per org, the frameworks in scope and their version, level or profile (an SP 800-53 baseline, a CSF target profile), with notes on the systems, sites and data covered.
  - **Applicability:** each requirement is applicable or not, with a justification. A **Statement of Applicability** is generated from this.
  - **Implementation status** per control: not started, planned, partial, implemented, or not applicable, with an owner.
  - **Responsibility** per control: MSP, client, shared, or a third party. This forms the **shared responsibility matrix**, which the client reviews and signs off in the portal.
  - Maturity or target levels where a framework uses them (CSF tiers, Essential Eight maturity levels).
- **Evidence:**
  - **Manual:** files, links, notes, KB articles or client documentation attached to controls, with a collection date and a validity period. `evidence.expiring` fires before it lapses.
  - **Automated (continuous control monitoring):** control tests are workflows or dataset queries run on a schedule. Each run records its result and the data behind it as evidence. A failure raises `control.failed`, which a workflow can turn into a ticket. Built-in tests cover M365, Entra ID, Intune and RMM data, through datasets.
  - **Requests:** evidence requested from client contacts through the portal, with due dates and reminders.
  - Collected evidence can't be edited, only superseded by newer evidence. Every change is audited.
- **Assessments and audits:**
  - An **assessment** is a point-in-time evaluation of a program against a framework: a self-assessment, internal audit, readiness review, or an external audit. Each requirement is scored met, partially met, not met or not applicable, with findings.
  - **Findings** become **plan of action and milestones (POA&M)** items, with an owner, due date and milestones, linked to tickets, projects or recommendations (§8.17).
  - **Questionnaires** for cyber-insurance applications and customer or vendor security questionnaires are built on forms (§6.8). Answers are pre-filled from controls and evidence, with AI suggestions that cite their sources.
  - **Auditor access:** a time-limited, read-only portal role scoped to one program's controls and evidence. Every view is audited.
  - Assessments are kept as snapshots so they can be compared over time. Each framework gets a posture score with a trend.
- **Risk management:**
  - A **risk register** per org. Each risk has a title, description, category and owner, the assets and services affected (from the CMDB), threats and vulnerabilities, and linked controls.
  - **Scoring:** likelihood × impact on a configurable matrix (3×3 or 5×5, with labelled levels and an appetite threshold), as inherent and residual scores. A quantitative estimate (an annual loss range) is optional.
  - **Treatment:** mitigate (with linked controls, recommendations and tasks), transfer (for example to insurance, with the policy recorded), avoid, or accept.
  - **Risk acceptance:** a client accepting a risk goes through an approval step to a named client contact, in the portal or by email link, with the risk described in business terms. Who accepted it and when is recorded, and the acceptance expires for review. This gives the MSP a record that the client chose not to fix something.
  - Risks are raised from assessment findings, failed controls, vulnerability data, incidents, declined recommendations, or by hand.
  - Each risk has a review interval (`risk.review_due`). Views include a heat map, top risks, and trends.
- **Policies:**
  - A policy library with templates in a built-in pack (acceptable use, access control, incident response, backup, business continuity), mapped to the controls they support.
  - Versions go through review and approval, and are published to the client's portal.
  - **Attestations:** contacts or staff acknowledge a policy version. Acknowledgements are tracked with reminders and count as evidence.
  - `policy.review_due` reminds owners of the annual review.
- **Vendor risk:**
  - Third parties, from the vendors in procurement (§8.10) or added for a client, with a criticality and the data they handle.
  - Assessed by questionnaire, with documents such as SOC 2 reports and insurance certificates kept with their expiry dates, and linked risks.
  - Covers the MSP's own suppliers and each client's.
- **Security incidents:** tickets of a security type link to the risks, controls and program they touch, for post-incident review and for reporting obligations.
- **Reporting:** posture per framework and client, gaps, the Statement of Applicability, a POA&M export (CSV, XLSX), control status, the risk register and heat map, and policy attestations. These are report builder data sources (§8.12) and business review sections (§8.17). Assessment results can be exported as OSCAL.
- **Events:** `control.failed`, `control.status_changed`, `evidence.expiring`, `evidence.requested`, `assessment.completed`, `finding.created`, `risk.created`, `risk.score_changed`, `risk.review_due`, `risk.accepted`, `risk_acceptance.expiring`, `policy.published`, `policy.attestation_overdue`.
- **Permissions:**
  - `grc:read`
  - `grc:manage`: frameworks, the control set, templates and matrices.
  - `grc:assess`: control status, evidence and assessments.
  - `risk:manage`
  - Portal roles: `risk:accept` and policy attestation for client contacts, and `grc:audit` for auditors.

## 9. Custom Datasets

Datasets let users pull data from integrations into Huxley so it can be queried, reported on, joined, and used in workflows and forms without calling external APIs every time.

- **Definition**:
  - Source: an integration list action, a workflow output, or a CSV upload.
  - Schema: typed columns, inferred from the action's output schema and editable.
  - Primary key, and sync mode: full refresh, incremental (watermark), or upsert-by-key.
  - Schedule, retention, and per-org scoping. A dataset defined at a parent can sync per descendant org using each org's connection, e.g., "M365 users for every client".
- **Storage**: each dataset gets a **managed, typed table** in a dedicated `datasets` schema (generated DDL, with migrations when the schema changes) plus `org_id` and sync metadata. Typed tables keep queries fast and indexable. JSON-ish columns use `jsonb`.
- **Sync**: implemented as a system workflow (`dataset.sync`) using integration pagination and rate limits, so syncs are visible, retryable, and observable like any run.
- **Query**: through the semantic layer (§8.12), the `dataset.query` workflow step, form dynamic options, the Jinja `lookup()` helper, the API, and MCP. An optional **read-only SQL console** for admins runs as a restricted Postgres role limited to the `datasets` schema with RLS, a statement timeout, and row limits.
- **Mappings**: datasets can map into core entities (assets, contacts, licenses) via match and merge rules (§8.5).

---

## 10. AI Assistant and MCP

### 10.1 AI provider layer

- A `huxley-ai` crate with a `ModelProvider` trait covering chat, tool calls, structured output, embeddings, and streaming. Implementations: Anthropic, OpenAI, Azure OpenAI, and generic OpenAI-compatible.
- Providers are integrations (`source_format: ai`, ADR-140): Anthropic, OpenAI, Azure OpenAI, Google Gemini, Voyage AI and OpenAI-compatible servers. Keys are stored as encrypted connections and shared down the org tree.
- Model selection: AI steps name an integration and model, or a variable of type AI model; by default they use the `ai_model` variable. Platform features without a workflow (assistant, Explain with AI, embeddings) use Settings → AI's chat and embeddings choices.

### 10.2 MCP server

- **Transport**: Streamable HTTP at `/mcp` (plus stdio via `huxley mcp` for local clients).
- **Auth**: OAuth 2.1 (Huxley as the authorization server, per the MCP auth spec) or a personal access token. **All tool calls run as the authenticated user** and pass through the same RBAC as the API.
- **Tool groups** (each can be toggled per org/role):
  - *Automation*: integrations/actions catalog, workflow CRUD (drafts), validate, test-run, runs/logs, scripts, forms, variables (non-secret).
  - *Service desk*: search/get/create/update tickets, add notes, time entries.
  - *Clients and assets*: company/contact/asset lookups, dataset queries.
  - *Actions*: published workflows flagged `mcp_tool`, exposed as first-class tools with their input schemas.
- **Resources**: KB articles, workflow definitions, the HWF JSON Schema, integration action docs.
- Destructive tools need explicit confirmation semantics: they require a `confirm` parameter, or produce a draft that a human approves.

### 10.3 Built-in assistant

A chat panel in `web` (and optionally `portal`, with portal-scoped tools). It uses the same MCP tool layer internally, keeps conversation history per user (retention configurable), streams responses over SSE, and shows tool calls transparently with approve/deny prompts for side-effecting actions.

---

## 11. Identity, Authentication and Authorization

### 11.1 Identities

| Identity | Description |
|---|---|
| **Staff user** | MSP technicians and admins. Belongs to the instance. Has role assignments scoped to orgs. |
| **Portal user** | Linked to a client contact. Lives in a separate auth realm (separate session cookie and domain/path) and is limited to the portal API surface. |
| **Service account** | Non-human, for integrations and the CLI. Uses API tokens with scopes and expiry. |
| **Workflow identity** | Runs execute as either the *invoking user* (manual, form, MCP) or the workflow's configured *run-as service account* (schedule, webhook, event). Core actions check permissions against that identity. |

### 11.2 Authentication

- **Local accounts**: Argon2id hashing, breached-password check (k-anonymity, optional), lockout and backoff, email verification, password reset with single-use tokens (requested by the user, or sent by an administrator with `user:update`; only owners can send one to an owner).
- **MFA** (ADR-124): every local sign-in needs a second factor. Staff use passkeys (WebAuthn), with recovery codes for a lost device; a password sign-in without a passkey can only add one. Portal accounts use an authenticator app (TOTP) or a passkey. Single sign-on leaves MFA to the identity provider, and the MFA policy (per role, organization or everyone) can require a Huxley passkey when the provider doesn't report MFA. Passkey-only login supported.
- **OIDC SSO**: any OIDC provider, with first-class presets for **Microsoft Entra ID** (multi-tenant or single-tenant, group/app-role claim mapping to Huxley roles), Google, Okta, Authentik, and Keycloak. JIT provisioning with claim → role/team mapping. **SCIM 2.0** provisioning (`/scim/v2`, ADR-088). No SAML.
- **Sessions**: server-side sessions stored in Postgres. `HttpOnly`, `Secure`, `SameSite=Lax` cookies, rotation on privilege change, idle and absolute timeouts, a device/session list with revoke.
- **API tokens / PATs**: hashed at rest, scoped (subset of the user's permissions), expiring, last-used tracking.

### 11.3 Authorization (RBAC + scoped ABAC)

**Model**:

- **Permissions** are fine-grained strings, `resource:action[:qualifier]`. Examples: `ticket:read`, `ticket:update`, `ticket:update:status`, `ticket:delete`, `ticket.time_entry:create`, `ticket.note.internal:read`, `workflow:publish`, `connection:use`, `connection:manage`, `secret:reveal`, `invoice:post`, `report:publish`.
- **Roles** bundle permissions. Huxley ships defaults (Owner, Admin, Service Desk Manager, Technician L1/L2, Sales, Finance, Read-only, Automation Engineer; portal defaults: Client Admin, Client User, Client Approver). Custom roles are allowed.
- **Role assignments** = `(principal: user|team|service account, role, scope: org node, inherit_to_descendants: bool)`.
- **Conditions** (ABAC) attach to assignments or policies, e.g., "only tickets in queues the user is a member of", "only own time entries", "only assets with tag X", "only during business hours" (rare).
- **Field-level permissions**: sensitive fields (cost price, margin, salary-ish rates, credentials, internal notes) need explicit permissions. The API strips them from responses, and forms and widgets respect them.
- **Record-level**: org scope + conditions → enforced by query filters (and RLS for the org scope).
- **Portal RBAC**: the same engine with portal-specific roles, scoped to the contact's company (and optionally sub-orgs/sites). Rules like "can see all company tickets" vs "only own tickets".

**Engine**: assignments and conditions compile to **Cedar policies**, evaluated in-process by the `Authorizer` trait. Two kinds of check are supported:

1. Point checks: `can(principal, action, resource)`.
2. **Query filters**: compiled to SQL predicates for list endpoints, so pagination stays correct.

Decisions are cached per request.

**Implementation sequencing:** the first RBAC slice (Phase 1) evaluates role × org-scope grants with inheritance in-process, behind `Principal::can_at_path`, and derives the RLS scope from the same grants. Cedar takes over evaluation behind that interface when attribute conditions (ABAC) and field-level rules arrive, so handlers don't change. An admin **"effective permissions" / "why can/can't this user…"** explainer helps debugging.

---

## 12. Security Design

| Area | Design |
|---|---|
| **Secrets at rest** | Envelope encryption: each secret (connection credential, secret variable, vault item) is encrypted with AES-256-GCM using a per-provider-org data key (DEK), so each MSP brand under a common owner has separate keys. DEKs are encrypted by a key-encryption key (KEK) from a KMS provider: env/file (default), **Azure Key Vault**, HashiCorp Vault, or DO-compatible KMS. Supports key rotation and re-wrap. |
| **Secrets in use** | Decrypted only in the worker or API process at use time. Never returned by the API (write-only fields). Revealing requires `secret:reveal` and is audited. Redacted from logs, run history, AI prompts, and errors. |
| **Transport** | TLS everywhere (reverse proxy or native rustls). HSTS. mTLS between workers and runners. Hybrid post-quantum key exchange (X25519MLKEM768) on every connection Huxley makes or takes, and in the shipped deployment templates (ADR-120). |
| **Web app** | Strict CSP with nonces, CSRF protection (double-submit token + SameSite), output encoding (Svelte default), sanitized rich text (ammonia on the server), clickjacking protection, secure headers. |
| **SSRF / egress** | The HTTP node, integrations, and runners go through an **egress policy**: block private/link-local/metadata IP ranges by default (admin can allowlist), DNS rebinding protection (resolve-then-pin), protocol allowlist, size and time limits. |
| **Webhooks** | Unguessable IDs, signature verification, replay protection, per-endpoint rate limits, payload size limits. |
| **Rate limiting** | Per IP, user, token, and endpoint class, especially on auth endpoints. |
| **Audit log** | Append-only `audit_events` (who, what, when, from where, via UI/API/MCP/workflow, before/after diff for config changes). Hash-chained for tamper evidence. Exportable to a SIEM via syslog/webhook/stream. |
| **Input validation** | Strongly typed request DTOs (serde + validator). JSON Schema validation for dynamic inputs. Max sizes everywhere. |
| **Supply chain** | `cargo-deny` (licenses: MIT-compatible only; advisories), `cargo-audit`, `pnpm audit`, Grype image scanning, GitHub Actions pinned to commit SHAs, pnpm minimum release age and blocked install scripts, Renovate, reproducible builds, SBOM (CycloneDX), cosign-signed images, signed packs. |
| **Endpoint agent** | Before 1.0 (§6.10): a server compromise alone can't run code on endpoints. Root-signed policy, passkey-approved scripts, per-run signed task envelopes, install-time capability ceilings, a separate gateway and CA, TUF updates. |
| **Post-quantum** | ADR-120. Public-key cryptography is hybrid (classical + post-quantum, both required): X25519MLKEM768 for TLS; Ed25519 + ML-DSA-65 for pack and registry signatures; Ed25519 + SLH-DSA for long-lived roots (agent org root, TUF root). The agent uses CNSA 2.0 parameter sets where both ends are Huxley's (ML-DSA-87, ML-KEM-1024, SHA-384; ADR-123, §6.10.3.8). Signatures name their algorithm. Symmetric cryptography (AES-256-GCM, HMAC-SHA-256, SHA-256, Argon2id) is unchanged. |
| **Pack trust** | Packs are signed. Importing an unsigned or third-party pack shows a full manifest of what it adds (integrations, egress domains, scripts) and requires admin approval. |
| **Data protection** | Per-org data retention policies, export and erase tooling for contacts (GDPR), encrypted backups guidance. |
| **Security process** | `SECURITY.md` with a private disclosure policy, threat model kept in repo (STRIDE per component), periodic external review once mature. Target: **OWASP ASVS Level 2**. |

---

## 13. Reliability, Scalability and Operations

### 13.1 Reliability

- Stateless API with health endpoints (`/healthz` liveness, `/readyz` checking the database).
- Graceful shutdown: stop claiming jobs, finish or release in-flight work, drain WebSockets.
- Durable engine (§6.4): transactional outbox, heartbeats, reaper, idempotency keys, dead-letter view with bulk retry.
- Database migrations are **expand → migrate → contract**, so rolling deploys work without downtime. Migrations run via `huxley migrate` as an init job.
- Backups: Postgres PITR (managed DB on DO/Azure, or WAL-G/pgBackRest for self-run) plus object storage versioning. Documented restore drills.

### 13.2 Scaling

| Tier | Scaling approach |
|---|---|
| API | Horizontal (stateless). Sticky sessions not required (live updates fan out through Postgres `LISTEN/NOTIFY`). |
| Workers | Horizontal, autoscaled on queue depth/latency (KEDA on k8s; CPU-based on Container Apps/App Platform). Workers can be pooled by job class (e.g., `email`, `ai`, `default`) to isolate workloads. |
| Scheduler | Single active leader (Postgres advisory lock) with hot standby. Its work is lightweight (enqueue only). |
| Runners | Horizontal pool per language, autoscaled. |
| PostgreSQL | Vertical first. Read replicas for reporting and analytics. Partitioning for runs, step runs, audit events, and email. PgBouncer for connection pooling. |

### 13.3 Observability (OpenTelemetry)

**OpenTelemetry is the single instrumentation standard** across every Huxley component. Nothing is vendor-specific. Operators point OTLP at whatever backend they run: Grafana LGTM, Jaeger, Azure Monitor / Application Insights, Datadog, Honeycomb, etc.

- **Signals**: traces, metrics, and logs, all exported via OTLP (gRPC or HTTP).
  - Rust uses `opentelemetry`, `opentelemetry-otlp`, and `tracing-opentelemetry`.
  - Logs are bridged from `tracing`, so every log line carries trace and span IDs. Logs also go to stdout as structured JSON for setups without a collector.
  - An optional `/metrics` Prometheus scrape endpoint (OTel Prometheus exporter) supports setups that don't run a collector.
- **What is instrumented**:
  - All Rust roles: api, worker, scheduler, runner.
  - The SvelteKit servers via `@opentelemetry/sdk-node`. The browser SDK is optional and off by default.
  - Auto-instrumented spans for DB queries (sqlx), outbound HTTP, and gRPC.
- **Workflow runs as traces**:
  - Each run is a span, linked to the trace that triggered it (e.g., webhook request → run, or ticket update → event → run). Each step attempt is a child span.
  - Attributes: `huxley.workflow.key`, `huxley.workflow.version`, `huxley.run.id`, `huxley.step.id`, `huxley.step.type`, `huxley.step.attempt`, `huxley.org.id`, `huxley.integration`, outcome.
  - Long waits (`wait`, callbacks, approvals) close the span when the run parks. The resume starts a new span connected by a **span link**, so multi-day runs never hold spans open.
- **Context propagation** (W3C `traceparent`/`tracestate`):
  - API → job queue (trace context stored on the job row) → worker → runner (gRPC metadata, exposed to scripts as `TRACEPARENT`) → outbound integration calls.
  - Outbound propagation is configurable per integration, for APIs that reject unknown headers.
  - Inbound webhooks can optionally continue a caller's trace.
- **Metrics**: OTel semantic conventions where they exist (HTTP, DB, RPC), plus `huxley.*` metrics:
  - queue depth and latency, step duration, runs by status
  - integration requests, errors, and rate-limit hits per integration
  - SLA warnings and breaches, mail ingestion lag
  - AI tokens per provider and feature, DB pool usage

  Exemplars link metric spikes to example traces.
- **Privacy and cardinality**: no payloads, PII, or secrets in telemetry. The same redaction layer that protects run history scrubs span attributes and log fields. Per-org attributes can be turned off on large installs to control cardinality.
- **Sampling**: parent-based with a configurable ratio. The shipped collector config uses tail sampling that keeps all errors and slow runs.
- **Deployment**:
  - Compose includes an optional `otel-collector` profile with example exporters.
  - Azure templates wire OTLP to Azure Monitor.
  - Helm values expose OTLP endpoint and sampling settings.
  - Grafana dashboards and alert rules ship in `deploy/observability/`.
- **Two audiences**: in-app run history (stored in Postgres) remains the *user-facing* view of what workflows did. OpenTelemetry is the *operator-facing* view of how the platform behaves. Run detail pages show the trace ID, plus an optional "open in tracing backend" link built from a configurable URL template.
- An in-app **System Health** page for admins: workers, runners, queue, failed runs, connection health, mailbox lag.

### 13.4 Deployment targets

| Target | Shape |
|---|---|
| **Docker Compose** (reference) | `postgres`, `migrate`, `huxley` (roles=all), `web`, `portal`, `caddy` (TLS), an optional `runner` (with its own Podman for script sandboxes), optional `clamav` (attachment scanning) and `otel-collector` profiles. One-command install script with generated secrets. |
| **Kubernetes / Helm** | Separate deployments per role, worker pools by job kind, HPA/KEDA, PgBouncer, external Postgres, Ingress, cert-manager. |
| **DigitalOcean** | Droplet + Compose (small), or App Platform / DOKS + Managed PostgreSQL + Spaces. Terraform template. Marketplace image recipes (Packer) are ready, not yet published. |
| **Azure** | Azure Container Apps (recommended) or AKS + Azure Database for PostgreSQL Flexible Server + Blob Storage + Key Vault (KEK) + Entra (OIDC). Terraform template. |
| **AWS** | ECS Fargate (recommended) or EKS + RDS for PostgreSQL + S3 + KMS (KEK) + Secrets Manager + ALB, optionally CloudFront. Terraform template. |

Configuration uses 12-factor environment variables plus an optional `huxley.toml`. All secrets accept `*_FILE` variants for Docker and k8s secrets. The instance's own email is the exception: it's set up in the database, not the environment (ADR-121).

---

## 14. Data Model Overview

High-level groups. The full schema is defined per module in migrations.

```
platform:   organizations(path ltree, kind), org_settings, users, user_identities(oidc),
            sessions, api_tokens, teams, team_members, roles, role_permissions,
            role_assignments, policies, audit_events(partitioned), notifications,
            custom_field_defs, custom_field_values(jsonb on entities), tags, attachments,
            events_outbox, kms_keys

automation: integrations, integration_versions(spec+overlay), connections(enc),
            org_variables(enc for secret), scripts, script_versions, workflows,
            workflow_versions(hwf jsonb), triggers, webhooks, schedules, forms,
            form_versions, form_submissions, runs(partitioned), step_runs(partitioned),
            jobs, timers, callbacks, packs, pack_installs, datasets, dataset_syncs,
            git_sync_configs

crm/psa:    sites, contacts, contact_companies, queues, queue_members, ticket_types,
            status_workflows, tickets, ticket_notes, ticket_links, time_entries,
            sla_policies, business_calendars, sla_clocks, mailboxes, inbound_emails,
            assets(ci), ci_types, ci_relationships, kb_articles, kb_versions,
            changes, change_approvals, change_windows, agreements, agreement_lines,
            warranties, products, bundles, warehouses, stock_levels, stock_movements,
            serials

projects:   projects, project_templates, project_phases, project_milestones,
            project_task_deps (tasks are tickets), project_budgets,
            project_change_requests, resource_allocations, project_status_reports

cx/ai:      sentiment_scores, csat_surveys, csat_responses, nps_campaigns,
            nps_responses, health_scores, ai_settings, ai_budgets, ai_calls, embeddings(pgvector),
            assistant_conversations

sales:      leads, opportunities, pipeline_stages, activities, communications,
            quotes, quote_versions, quote_lines, sales_orders, purchase_orders,
            po_lines, receipts, forecasts

billing:    billing_runs, invoices, invoice_lines, credit_memos, billed_sources,
            tax_codes, accounting_mappings, accounting_sync_records,
            payment_status (synced from accounting)

advisory:   client_profiles, stakeholders, service_tiers, standards, standard_checks,
            alignment_reviews, alignment_answers, recommendations, initiatives,
            tech_budgets, budget_lines, review_templates, business_reviews,
            review_snapshots, review_decisions, action_items

grc:        frameworks, framework_versions, requirements, controls, control_mappings,
            programs, program_frameworks, applicability, control_implementations,
            evidence, control_tests, control_test_runs, assessments,
            assessment_results, findings, poam_items, risk_matrices, risks,
            risk_treatments, risk_acceptances, policies, policy_versions,
            attestations, vendor_assessments, questionnaires

reporting:  data_sources(semantic), widgets, dashboards, reports, publications,
            report_schedules
```

Conventions:

- UUIDv7 primary keys (sortable).
- `org_id` on all org-owned data.
- `created_at/by`, `updated_at/by`.
- Soft delete (`deleted_at`) where users expect restore.
- Optimistic concurrency via a `version` column.
- Human-friendly sequential numbers for tickets, projects, quotes, invoices, and POs. Sequences are instance-wide, with an optional per-provider-org prefix (e.g., `ACME-1042`).

---

## 15. Codebase Structure

A **single monorepo** for the platform, so API, engine, UI, and schema changes land atomically, plus a few satellite repos.

```
huxley/                              # main monorepo (MIT)
├── Cargo.toml                       # Rust workspace
├── crates/
│   ├── huxley-server/               # the `huxley` binary: roles, config, admin, CLI (workflows, sync, mcp)
│   ├── huxley-api/                  # axum routers, DTOs, OpenAPI (utoipa), MCP
│   ├── huxley-core/                 # shared domain types, ids, pagination
│   ├── huxley-db/                   # pool, tx helpers, RLS context, migrations, folders
│   ├── huxley-telemetry/            # OpenTelemetry: OTLP traces, metrics, logs
│   ├── huxley-crypto/               # envelope encryption, KMS providers
│   ├── huxley-storage/              # object storage: local FS, S3-compatible, Azure Blob
│   ├── huxley-scan/                 # attachment malware scanning (ClamAV, MetaDefender)
│   ├── huxley-auth/  huxley-sso/    # passwords, sessions, MFA; OIDC, SCIM
│   ├── huxley-authz/                # permissions, roles, scoped assignments
│   ├── huxley-orgs/                 # org tree, inheritance
│   ├── huxley-modules/              # feature module registry and toggles (§8.0)
│   ├── huxley-entity/               # custom fields and tags
│   ├── huxley-notify/  huxley-email/  huxley-mail/   # notifications; outgoing and inbound email
│   ├── huxley-hwf/  huxley-expr/    # workflow format; expressions
│   ├── huxley-engine/               # queue, journal, walker, workers, scheduler loops
│   ├── huxley-workflows/  huxley-triggers/  huxley-templates/
│   ├── huxley-forms/  huxley-scripts/  huxley-snippets/  huxley-variables/  huxley-datasets/
│   ├── huxley-runners/              # runner identity, gRPC gateway, protocol
│   ├── huxley-integrations/         # OpenAPI import, overlays, HTTP executor, OAuth
│   ├── huxley-packs/  huxley-pack-cli/   # the .hxpack format; `huxley pack` and `huxley-pack`
│   ├── huxley-ai/  huxley-analytics/     # AI providers; the semantic data layer
│   ├── huxley-portal/               # the client portal's sign-in realm
│   ├── huxley-crm/  huxley-servicedesk/  huxley-cmdb/  huxley-knowledge/  huxley-vault/
│   ├── huxley-contracts/  huxley-inventory/  huxley-sales/  huxley-billing/  huxley-expenses/
│   └── huxley-cx/  huxley-workforce/  huxley-advisory/  huxley-grc/   # feature modules
├── migrations/                      # sqlx migrations, in order
├── apps/
│   ├── web/                         # SvelteKit staff app (the workflow canvas and form designer live here)
│   ├── portal/                      # SvelteKit client portal
│   └── docs/                        # VitePress site for docs.usehuxley.io, built from docs/
├── packages/                        # pnpm workspace
│   ├── ui/                          # design system: components, tokens, CodeEditor, FormRenderer
│   ├── api-client/                  # generated TS client from OpenAPI
│   ├── widgets/                     # chart/widget renderer (shared web/portal)
│   └── sdk/                         # @usehuxley/sdk: TypeScript workflows-as-code → HWF
├── packs/                           # integration packs Huxley publishes (msgraph, slack, quickbooks, xero, …)
├── deploy/
│   ├── compose/                     # docker-compose + install script
│   ├── helm/huxley/                 # Helm chart
│   ├── kubernetes/                  # a script runner with the Kubernetes Jobs sandbox
│   ├── terraform/                   # AWS, Azure and DigitalOcean templates
│   ├── marketplace/                 # Packer image recipes
│   └── observability/               # Grafana dashboards, alert rules, collector config
├── examples/                        # Git sync CI pipelines, an SDK project
├── security/                        # penetration test kit
├── scripts/                         # benchmarks and other tooling
├── docs/                            # user docs, this design, the plan, ADRs
└── .github/workflows/
```

The endpoint agent (`huxley-agent`, `huxley-agent-gateway`) joins in Phase 15, before 1.0 (§6.10).

**Satellite repositories:**

- `huxley-packs`: Huxley's pack registry, published to packs.usehuxley.io (it also builds the packs in the monorepo's `packs/` from a pinned commit).
- `website`: the product site at usehuxley.io.

The TypeScript SDK lives in the monorepo (`packages/sdk`), so it changes in lockstep with the HWF schema.

**Public names:**

| Thing | Name |
|---|---|
| Product site | `usehuxley.io` |
| Documentation | `docs.usehuxley.io` |
| Pack registry | `packs.usehuxley.io` (index backed by the `huxley-packs` repo) |
| Published schemas | `https://usehuxley.io/schemas/hwf/v1.json` (plus forms and packs) |
| HWF `apiVersion` | `usehuxley.io/v1` |
| npm scope | `@usehuxley` (`@usehuxley/sdk`, `@usehuxley/api-client`) |
| Container images | `ghcr.io/usehuxley/huxley`, `…/web`, `…/portal`, `…/runner-pwsh`, `…/runner-python`, `…/runner-js`. Published from CI in the `usehuxley` GitHub org. |
| GitHub org | `github.com/usehuxley` (created) |
| Security contact | `security@usehuxley.io` (in `SECURITY.md`) |

---

## 16. UX Principles

- **Command palette** (`Ctrl/Cmd+K`) everywhere: jump to any ticket, client, asset, or workflow, or run any Action.
- **Global search** with typed results and keyboard-first navigation.
- **Context everywhere**: on a ticket, the client 360 side panel, related assets, recent runs, suggested KB articles, and suggested Actions are one click away.
- **Consistent list/detail pattern**: saved views, inline edit, bulk actions, keyboard shortcuts, density toggle.
- **Real-time** collaboration cues (presence, live updates) without page refreshes.
- **Light/dark themes**, accessible (WCAG 2.2 AA), responsive layouts, localization-ready (i18n keys from day 1).
- **Empty states that teach**: every module explains what to do next and offers templates.
- **First-run setup** (ADR-119): a new instance's first owner goes through a wizard before anything else: their name and a new password replacing the generated one, the company name, modules, built-in packs, and packs from configured registries (integrations among them).
- **One editor layout** for everything with a draft (workflows, forms, scripts, snippets): a top bar (breadcrumb, name with a pencil to rename, key, version, tags, the editor's views, versions, save and publish, a … menu), the canvas or code editor, and a side panel for what's selected or, with nothing selected, an overview.
- The design system lives in `packages/ui` and is shared by web and portal. The portal is themable.

---

## 17. Key Decisions

The founding decisions, recorded as ADR-001 to ADR-017. Every later decision is an ADR too: there are 122 so far, listed in `docs/adr/README.md`.

| # | Decision | Rationale |
|---|---|---|
| ADR-001 | Rust monolith binary with role subcommands | Simple small installs, independent scaling at size. Avoids microservice overhead. |
| ADR-002 | Postgres-backed job queue (Valkey optional) | Transactional enqueue, fewer moving parts, proven pattern. Can swap in a broker later behind a trait. |
| ADR-003 | Journal-based durable execution (not deterministic replay) | Easier to reason about for users and for a visual tool. Every step's I/O is inspectable. |
| ADR-004 | HWF as single canonical workflow format | Lets canvas, code, and MCP coexist with round-tripping. |
| ADR-005 | minijinja for expressions | Jinja requirement, Rust-native, sandboxed. |
| ADR-006 | Cedar for authorization evaluation (plain role × scope matching until conditions and field rules arrive) | Granular ABAC, formally analyzable, Rust-native, Apache-2.0. |
| ADR-007 | Scripts run only in isolated runners | Security boundary; PowerShell is a must for MSPs. |
| ADR-008 | Datasets as generated typed tables | Query performance, indexing, works with the semantic layer. |
| ADR-009 | Separate SvelteKit apps for staff and portal | Smaller attack surface, independent theming and auth realms, shared packages. |
| ADR-010 | Single-owner instances; multiple MSPs modeled as provider orgs in the org tree; RLS on org scope | Matches the intended use (one company, possibly owning several MSPs) without a tenant layer. RLS is defense in depth. |
| ADR-011 | System automations ship as packs of workflows | "Engine as the platform": everything inspectable and customizable. |
| ADR-012 | MIT-compatible dependencies only (enforced by cargo-deny/license checker) | Licensing integrity. |
| ADR-013 | On-prem execution via integrations (RMM, Intune, Arc); no first-party agent for now (extended by ADR-117 and ADR-123: an optional agent, built before 1.0) | Uses tooling MSPs already run; keeps runner protocol open for a future agent. |
| ADR-014 | Huxley generates invoices; accounting systems are the system of record | Avoids rebuilding AR, payments, and tax compliance; syncs via integration packs. |
| ADR-015 | OpenTelemetry as the only instrumentation standard (OTLP export) | Vendor-neutral; works with any backend operators already run, including Azure Monitor. |
| ADR-016 | TypeScript SDK compiles to HWF at build time; no SDK runtime | One execution path, one security model; code and canvas stay interchangeable. |
| ADR-017 | Everything outside the core platform is a toggleable feature module | Lets MSPs run Huxley as an automation engine only; one registry gates UI, API, permissions, and system workflows. Data is kept when a module is off. |

---

## 18. Decisions and Open Questions

### 18.1 Resolved (2026-11-21)

| Question | Decision | Where reflected |
|---|---|---|
| Multi-tenancy | One instance serves one owning company. Multiple MSPs are supported only when a parent company owns them, modeled as provider orgs in the org tree. Not sold as multi-tenant SaaS. | §4.4, §5.1, ADR-010 |
| On-prem script execution | Through integrations (RMM script execution, Intune, Azure Arc). A Huxley agent is a future possibility only. Superseded 2026-12-02: see "Huxley agent" in §18.1.1. | §6.9, §7.3, ADR-013 |
| Billing scope | Invoice generation in Huxley, synced to QuickBooks Online, Xero, etc. via integrations. No payments or AR in Huxley. | §8.11, ADR-014 |
| Project management | Included. Tasks are tickets, with templates, resource planning, budgets, and project billing. | §8.14 |
| Workflows-as-code | YAML HWF from Phase 4; TypeScript SDK (compiles to HWF) in Phase 7, once system packs have exercised HWF. | §6.7, ADR-016 |
| Chat / phone intake | Not needed early. Post-1.0 candidate. Workflows and webhooks can bridge in the meantime. | Plan "Beyond 1.0" |
| PSA importers | Eventually, not soon. Post-1.0 candidate, delivered as packs. | Plan "Beyond 1.0" |
| Domain | `usehuxley.io` | Header, §15 |
| Automation-only deployments | Every non-core feature is a module that can be turned off, instance-wide or per provider org. | §8.0, ADR-017 |
| Observability | OpenTelemetry throughout | §13.3, ADR-015 |
| Script sandboxes (2026-11-23) | Runners start each script in a rootless Podman container inside the runner container by default; Kubernetes Jobs (with a gVisor runtime class where available) are an option for installs on Kubernetes. Runners never get the Docker socket. | §6.9 |

### 18.1.1 Resolved later

| Question | Decision | Where reflected |
|---|---|---|
| Skills, certifications and timesheets (2026-11-24) | Added as the `workforce` module. Skills, certifications and availability come in Phase 5, with dispatch. Timesheets come in Phase 6, with agreements. Dashboards are in Phase 7, and AI dispatch and skill gaps in Phase 8. | §8.15, plan Phases 5–8 |
| Huxley agent (2026-12-02) | An optional first-party endpoint agent for Windows, macOS and Linux. First planned after 1.0; moved before 1.0 on 2026-12-06 so one external pen test covers it (ADR-123). Compromising the server alone can't run code on endpoints: an org root key (offline hardware or KMS, the implementor's choice) signs policy, scripts are approved with passkeys, and each device has a capability ceiling set at install. Free, no device limits. Clients see and limit it in the portal. | §6.10, ADR-117, ADR-123, plan Phase 15 |
| Post-quantum cryptography (2026-12-03) | After the NSA's December 2026 guidance: hybrid post-quantum everywhere Huxley chooses the algorithm. TLS moves to aws-lc-rs with X25519MLKEM768; pack and registry signatures to Ed25519 + ML-DSA-65; long-lived roots (agent, TUF) to Ed25519 + SLH-DSA. Symmetric cryptography stays. | §3, §6.10.3, §12, ADR-120 |
| Agent before 1.0, CNSA 2.0 suites (2026-12-06) | The agent moves before 1.0 so the one external pen test covers it. Its own cryptography uses the CNSA 2.0 parameter sets where both ends are Huxley's: ML-DSA-87, ML-KEM-1024, SHA-384, AES-256, always paired with a classical half. Approvals become hybrid (a passkey assertion plus an ML-DSA-87 key unlocked by the passkey's PRF). Root ceremonies run in the CLI only. Agent ↔ gateway TLS refuses classical-only key exchange. | §6.10.3.8, §6.10.3.9, ADR-123 |
| Integrations and first-run setup (2026-12-02) | Integrations aren't built into the binary: Huxley publishes them as packs in its registry, from `packs/` in the monorepo; registries stay opt-in. A setup wizard takes the first owner through a new password, the company name, modules, built-in packs and registry packs. | §7.3, §16, ADR-118, ADR-119 |
| Local sign-ins require MFA (2026-12-06) | No password sign-in without a second factor. Staff: passkeys (authenticator apps removed), recovery codes as the fallback, the last passkey can't be removed. Portal: authenticator app or passkey, always required. SSO exempt; the MFA policy covers SSO sessions. `auth.public_url` is required. | §11.2, ADR-124 |
| System email in the database (2026-12-04) | The instance's own email (SMTP or Microsoft Graph) is set up in the database, not environment variables: a required Email step in the setup wizard, Settings → Email (`platform:email:manage`), or `huxley admin email` for automated installs, with a test send before saving. The password or client secret is sealed with the root org's data key. Administrators can send users a password reset email. The `HUXLEY_EMAIL__*` variables are gone. | §8.4, §11.2, §13.4, ADR-121 |
| Valkey (2026-11-27) | Out of the stacks: shared rate limits moved to a PostgreSQL table, and nothing else needed it. It comes back only if large deployments show PostgreSQL is the bottleneck. | §2, §3, §4, §13, ADR-090 |
| Git sync (2026-12-02) | Outbound only: what's published is committed to the organization's repository (six Git hosts, direct or through a pull request); changes come back through CI. | §6.7, ADR-116 |
| Drafts for forms, scripts and snippets (2026-12-04) | They work like workflows: a draft, published versions with release notes, and earlier versions readable. Their name and description change at once, without a version. | §6.1, §6.6, §6.8, ADR-122 |
| Editors and pack upgrades (2026-12-05) | Every editor with a draft shares the workflow editor's layout, and forms get a visual designer. Pack upgrades keep what the installer changed unless they choose otherwise, preview each change and whom it breaks, and can be rolled back. | §6.6, §6.8, §16 |
| vCIO/vCISO and GRC (2026-11-29) | Added before 1.0 as two modules: `advisory` (standards, alignment reviews, recommendations, roadmaps, budgets, QBR/EBR) and `grc` (frameworks, controls, evidence, assessments, risk, policies, vendor risk). Built in Phase 14, GRC first. | §8.17, §8.18, plan Phase 14 |

### 18.2 Still open

| Question | Proposed default |
|---|---|
| Framework content licensing (§8.18) | Ship full text only for frameworks whose licence allows redistribution (NIST publications, the HIPAA Security Rule, and other government frameworks once each licence is checked). For ISO/IEC 27001, SOC 2, PCI DSS and CIS Controls, ship nothing by default; the MSP imports its licensed copy. Revisit shipping identifiers and mappings for those once each licence is checked. |
| Business review export formats (§8.17) | Presentation mode in the app, a branded PDF, and a portal page. No PowerPoint export at first. |

New questions get added here as they come up.
