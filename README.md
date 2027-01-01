# Huxley

Huxley is a free, open-source automation platform for MSPs, MSSPs and service desks.

At its core is a workflow engine. Build automations on a visual canvas, as code, or with AI over MCP, and connect any system by importing its OpenAPI spec. On top of the engine sit the modules service providers run on: ticketing, assets, knowledge, contracts, projects, sales and quoting, reporting, invoicing, and a client portal.

Every module runs on the engine. Mailbox polling, SLA escalation, AI triage and technician actions are all workflows you can open, copy and change.

> **Status:** pre-release. Huxley hasn't had a release yet: expect breaking changes, and don't use it for production work yet.

- **Website:** [usehuxley.io](https://usehuxley.io)
- **Documentation:** [docs.usehuxley.io](https://docs.usehuxley.io)
- **Packs:** [packs.usehuxley.io](https://packs.usehuxley.io)
- **Community:** [Discord](https://discord.gg/qkXXGe2wSR)
- **License:** [MIT](LICENSE)

## What's in it

- **[Workflows](https://docs.usehuxley.io/workflows)** start on a schedule, from webhooks, events or forms, or on demand. Huxley runs them durably and records every step. Build them in the visual editor, as YAML, or in [TypeScript](https://docs.usehuxley.io/sdk).
- **[Integrations](https://docs.usehuxley.io/integrations)** are APIs imported from their OpenAPI specs. Microsoft Graph and Slack are built in.
- **[Forms](https://docs.usehuxley.io/forms)**, **[scripts](https://docs.usehuxley.io/runners)** (run in sandboxes on your own runners), **[datasets](https://docs.usehuxley.io/datasets)** and **[snippets](https://docs.usehuxley.io/snippets)** give workflows inputs, code and data to work with.
- **[AI](https://docs.usehuxley.io/ai)** uses your own provider and key: AI steps in workflows, an [assistant](https://docs.usehuxley.io/assistant) in the app, and an [MCP server](https://docs.usehuxley.io/mcp) for AI clients.
- **Modules** for running a service business, each of which can be turned on or off: [service desk](https://docs.usehuxley.io/servicedesk), [assets](https://docs.usehuxley.io/assets), [knowledge base](https://docs.usehuxley.io/knowledge), [agreements](https://docs.usehuxley.io/agreements), [projects](https://docs.usehuxley.io/projects), [sales and quoting](https://docs.usehuxley.io/sales), [invoicing](https://docs.usehuxley.io/billing), [advisory](https://docs.usehuxley.io/advisory), [compliance](https://docs.usehuxley.io/compliance), the [client portal](https://docs.usehuxley.io/portal), and more.
- **[Packs](https://docs.usehuxley.io/packs)** are signed bundles of all of the above, to share between instances.

## Running it

To run Huxley with Docker Compose on one host:

```sh
git clone https://github.com/usehuxley/huxley.git
cd huxley/deploy/compose
./install.sh                     # creates .env and generates secrets
docker compose up -d --build
docker compose run --rm huxley admin bootstrap \
  --org-name "Your MSP" --email you@example.com --name "Your Name" \
  --preset service-desk          # or automation, or full
```

Set `HUXLEY_DOMAIN` and `HUXLEY_PORTAL_DOMAIN` in `.env` first. Then sign in with the password `bootstrap` prints.

The documentation covers the rest:

- [Installing](https://docs.usehuxley.io/installation), including updating
- [Configuration](https://docs.usehuxley.io/configuration): every setting
- [Kubernetes](https://docs.usehuxley.io/kubernetes) and the [cloud templates](https://docs.usehuxley.io/cloud)
- [Running Huxley](https://docs.usehuxley.io/operations), and [Backup and restore](https://docs.usehuxley.io/backup)

## Development

**Prerequisites:**
- Rust 1.101, installed automatically from `rust-toolchain.toml`
- Node 24 or later, and pnpm 12
- Docker
- [just](https://just.systems)

```sh
just setup     # pnpm install, and Playwright's browser
just dev-up    # Postgres, Mailpit, and OpenTelemetry with Grafana

just server    # the API on :8080 (applies migrations on start)
just bootstrap # once: the root organization and first user (prints a password)
just web       # the staff app on :5173
just portal    # the client portal on :5174
```

- **Signing in:** go to http://localhost:5173 with `admin@example.com` and the printed password.
- **Grafana:** http://localhost:3000 shows traces, logs and metrics from your local server.
- **Mailpit:** http://localhost:8025 catches the email it sends.

**Before you push**, run `just check`. It runs what CI runs.

**Other recipes:**
- `just test-db`: database integration tests
- `just e2e`: end-to-end tests, which need `E2E_EMAIL` and `E2E_PASSWORD` for the tests that use the API
- `just api-client`: regenerates the TypeScript client after API changes

Run `just` for the full list.

### Repository layout

| Path | What it is |
|---|---|
| `crates/huxley-server` | The `huxley` binary: the API, worker and scheduler roles, and the admin CLI |
| `crates/huxley-api` | The HTTP API and its OpenAPI document |
| `crates/huxley-engine`, `huxley-hwf`, `huxley-expr` | The workflow engine, the workflow format, and expressions |
| `crates/huxley-db`, `huxley-core` | PostgreSQL access (row-level security per organization, the audit log, the outbox) and shared types |
| `crates/huxley-*` | One crate per area: auth, integrations, packs, the service desk, sales, and so on |
| `migrations/` | SQL migrations, embedded in the binary |
| `apps/web`, `apps/portal` | The staff web app and the client portal (SvelteKit) |
| `apps/docs` | The documentation site, built from `docs/` |
| `packages/ui`, `packages/widgets` | The design system and dashboard widgets both apps share |
| `packages/api-client`, `packages/sdk` | The TypeScript API client, and the SDK for writing workflows in TypeScript |
| `schemas/` | The workflow format's JSON Schema |
| `docker/`, `deploy/` | Container images, and Compose, Helm, Kubernetes, Terraform and marketplace deployments |
| `docs/` | User documentation, the [design document](docs/DESIGN_DOCUMENT.md), the [implementation plan](docs/IMPLEMENTATION_PLAN.md) and [architecture decisions](docs/adr/) |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Report security issues privately, as described in [SECURITY.md](SECURITY.md).
