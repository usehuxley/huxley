# Configuration

The `huxley` server reads its settings from, in increasing precedence:

1. built-in defaults;
2. a TOML file: `huxley.toml` in the working directory, or the file given by `--config` or `HUXLEY_CONFIG`;
3. environment variables, `HUXLEY_<SECTION>__<KEY>` (two underscores between levels).

So `[engine.egress] allow_private = true` in the file is `HUXLEY_ENGINE__EGRESS__ALLOW_PRIVATE=true` in the environment.

- **Secrets from files:** any variable can be read from a file instead by adding `_FILE`, e.g. `HUXLEY_CRYPTO__KEK_FILE=/run/secrets/kek`, for Docker and Kubernetes secrets.
- **Lists** are written as TOML arrays in the environment too: `HUXLEY_RUNNERS__HOSTS='[huxley, runners.example.com]'`.

With [Docker Compose](installation.md#with-docker-compose), the common settings have short names in `.env`; that page lists them.

Outgoing email isn't configured here: it's set up in the setup wizard, under **Settings → Email** or with `huxley admin email` (see [Email](operations.md#email)).

## The server

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_ROLES` | `all` | What `huxley serve` runs: `api`, `worker`, `scheduler`, or `all`, comma-separated. Run more workers to scale workflow execution. |
| `HUXLEY_MIGRATE_ON_START` | `false` | Apply database migrations when the server starts. Otherwise run `huxley migrate`. |
| `HUXLEY_HTTP__BIND` | `0.0.0.0:8080` | Where the API listens |
| `HUXLEY_HTTP__SHUTDOWN_GRACE_SECS` | `30` | How long to wait for requests and jobs in progress when stopping |

## Database

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_DATABASE__URL` | (required) | The PostgreSQL connection URL, `postgres://…` |
| `HUXLEY_DATABASE__READ_URL` | (unset) | A read replica for reporting queries (dashboards and the analytics API). Unset: they use the primary. |
| `HUXLEY_DATABASE__POOLED` | `false` | `URL` goes through a transaction-pooling PgBouncer. The pooler must run `SET ROLE huxley_app` and the statement timeout on each server connection. See [PgBouncer](kubernetes.md#pgbouncer). |
| `HUXLEY_DATABASE__DIRECT_URL` | (unset) | Straight to PostgreSQL when `URL` goes through a pooler: listening for notifications, migrations and admin commands use it |
| `HUXLEY_DATABASE__MAX_CONNECTIONS` | `20` | Connections per process |
| `HUXLEY_DATABASE__ACQUIRE_TIMEOUT_SECS` | `5` | How long to wait for a free connection |
| `HUXLEY_DATABASE__STATEMENT_TIMEOUT_MS` | `30000` | The longest any statement may run |

## Web addresses, proxies and sessions

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_AUTH__PUBLIC_URL` | (required for the API) | The staff app's URL as browsers see it, e.g. `https://huxley.example.com`. The API won't start without it, since every password sign-in needs a passkey (ADR-124). Needed for passkeys (bound to its host name: changing the host later invalidates them), single sign-on (redirect URI `<public URL>/login/oidc/callback`) and links in emails. |
| `HUXLEY_HTTP__PORTAL_PUBLIC_URL` | (unset) | The client portal's URL, e.g. `https://support.example.com`, for the sign-in links it emails. Unset: no portal links are sent. |
| `HUXLEY_HTTP__TRUST_FORWARDED_FOR` | `false` | Take the client's address from `X-Forwarded-For`. Only when every request comes through proxies you control. |
| `HUXLEY_HTTP__PROXY_HOPS` | `1` | How many proxies append to `X-Forwarded-For`: 1 for a reverse proxy alone, 2 with a CDN in front |
| `HUXLEY_HTTP__CLIENT_IP_HEADER` | (unset) | A header your CDN sets to the client's address (`CF-Connecting-IP`, `X-Azure-ClientIP`). Only with the origin locked to the CDN; see [Behind a CDN](operations.md#behind-a-cdn). |
| `HUXLEY_HTTP__COOKIE_SECURE` | `true` | Mark the session cookie `Secure`. Turn off only for local development over HTTP. |
| `HUXLEY_HTTP__LOGIN_ATTEMPTS_PER_MINUTE` | `20` | Sign-in attempts allowed per client address each minute |
| `HUXLEY_AUTH__SESSION_IDLE_MINUTES` | `480` | Sign people out after this long without activity |
| `HUXLEY_AUTH__SESSION_ABSOLUTE_HOURS` | `168` | Sign people out this long after they sign in, whatever they're doing |
| `HUXLEY_AUTH__LOCKOUT_THRESHOLD` | `5` | Failed sign-ins before an account locks for a while |
| `HUXLEY_AUTH__LOCKOUT_BASE_SECONDS` | `60` | The first lockout's length; it doubles with each further failure |
| `HUXLEY_AUTH__LOCKOUT_MAX_SECONDS` | `3600` | The longest a single lockout lasts |

## Secrets at rest

Secrets Huxley stores are encrypted with data keys, which a **key-encryption key** (KEK) protects. Set one of these; [Protecting secrets](operations.md#protecting-secrets) explains them and how to move between them.

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_CRYPTO__KEK` | (required unless a key service is set) | The KEK: 32 random bytes, base64. Make one with `huxley admin generate-kek`. Back it up: without it, encrypted data can't be recovered. |
| `HUXLEY_CRYPTO__RETIRED_KEKS` | `[]` | Previous KEKs, while `huxley admin rewrap-keys` moves data keys off them |
| `HUXLEY_CRYPTO__VAULT__ADDRESS` | (unset) | Keep the KEK in HashiCorp Vault or OpenBao Transit instead |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__VAULT_URL` | (unset) | Keep the KEK in Azure Key Vault instead |
| `HUXLEY_CRYPTO__AWS_KMS__KEY_ID` | (unset) | Keep the KEK in AWS KMS instead |
| `HUXLEY_CRYPTO__ACTIVE` | (the one configured) | `local`, `vault`, `azure_key_vault` or `aws_kms`: which one wraps new data keys when several are set |

Each key service has more settings, listed with it in [Protecting secrets](operations.md#protecting-secrets).

## Files

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_STORAGE__URL` | `./data/objects` (in the image: `/var/lib/huxley/objects`) | Where attachments and large workflow step data go: a directory, `s3://bucket[/prefix]` (AWS S3, DigitalOcean Spaces, MinIO) or `az://container`. Back up a local directory with the database. |
| `HUXLEY_STORAGE__OPTIONS__<NAME>` | | Credentials and endpoints for the store, e.g. `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, `AWS_ENDPOINT` |
| `HUXLEY_STORAGE__MAX_UPLOAD_MB` | `25` | The largest upload |
| `HUXLEY_UPLOADS__SCAN__PROVIDER` | `off` | Scan uploads for malware: `off`, `clamav` or `metadefender`. Its other settings are in [Malware scanning](attachment-scanning.md). |
| `HUXLEY_UPLOADS__SCAN__WHILE_PENDING` | `hold` | `hold`: files can't be downloaded until scanned clean. `allow`: they can, until a scan finds something. |

## Workflows

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_ENGINE__CONCURRENCY` | `8` | Workflow jobs each worker process runs at once |
| `HUXLEY_ENGINE__KINDS` | `[]` (all) | The job kinds this process takes: `advance`, `step`, `deadline`. For separate worker pools; see [Worker pools](kubernetes.md#worker-pools). |
| `HUXLEY_ENGINE__LEASE_SECS` | `60` | How long a crashed worker's jobs wait before another worker takes them |
| `HUXLEY_ENGINE__PAYLOAD__SPILL_KB` | `256` | Step inputs and outputs larger than this go to file storage, with a pointer in the database. `0` keeps them all in the database. |
| `HUXLEY_ENGINE__EGRESS__ALLOW_PRIVATE` | `false` | Let HTTP steps reach private and loopback addresses. Link-local addresses (cloud metadata) stay blocked. |
| `HUXLEY_ENGINE__EGRESS__PRIVATE_HOSTS` | `[]` | Host names that may resolve to private addresses anyway, e.g. `[api.internal, "*.corp.example"]` |
| `HUXLEY_ENGINE__EGRESS__DENIED_HOSTS` | `[]` | Host names workflows may never reach |
| `HUXLEY_ENGINE__EGRESS__MAX_RESPONSE_BYTES` | `1048576` | The largest response body an HTTP step reads |
| `HUXLEY_ENGINE__EGRESS__MAX_REDIRECTS` | `5` | Redirects an HTTP step follows |

## Script runners

See [Scripts and runners](runners.md).

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_RUNNERS__BIND` | (unset) | Where the API serves the runner gateway (gRPC, mutual TLS), e.g. `0.0.0.0:8443`. Unset: no gateway. |
| `HUXLEY_RUNNERS__HOSTS` | `[localhost]` | Names runners use to reach the gateway; its certificate covers them |
| `HUXLEY_RUNNERS__PUBLIC_URL` | (unset) | The gateway's address as runners see it, e.g. `https://runners.example.com:8443`, given to them when they enrol |
| `HUXLEY_RUNNERS__CLIENT_CA_FILE` | (unset) | A PEM bundle of your own CA: runners with certificates from it are accepted when registered by name |

## Packs and datasets

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_PACKS__REGISTRIES` | `[]` | Pack registries to browse, e.g. `[{url="https://packs.usehuxley.io/index.json", key="hxfp_…"}]`. See [Packs](packs.md#from-a-registry). |
| `HUXLEY_PACKS__TRUSTED_KEYS` | `[]` | Fingerprints of publisher keys (`hxfp_…`) whose signed packs are trusted |
| `HUXLEY_DATASETS__CONSOLE_URL` | (unset) | A connection URL for the datasets SQL console, as a login that's a member of `huxley_datasets_reader` and nothing else. Unset: no console. See [Datasets](datasets.md). |

## Updates

See [Updates](operations.md#updates).

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_UPDATES__CHECK` | `true` | Check daily for a new Huxley release and tell owners. `false`: Huxley never calls out (air-gapped installs). |
| `HUXLEY_UPDATES__URL` | `https://api.github.com/repos/usehuxley/huxley/releases/latest` | Where releases are looked up: a GitHub-style latest-release endpoint, e.g. a mirror |

## Telemetry

See [Observability](observability.md).

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_TELEMETRY__OTLP_ENDPOINT` | (unset) | An OTLP gRPC endpoint for traces, metrics and logs, e.g. `http://otel-collector:4317`. Unset: nothing is exported. |
| `HUXLEY_TELEMETRY__SAMPLE_RATIO` | `1.0` | The share of new traces to sample, `0.0` to `1.0` |
| `HUXLEY_TELEMETRY__ENVIRONMENT` | `development` | The environment name on everything exported |
| `HUXLEY_TELEMETRY__SERVICE_NAME` | `huxley` | The service name on everything exported |
| `HUXLEY_TELEMETRY__LOG_FORMAT` | `json` | Log format on standard output: `json` or `pretty` |
| `HUXLEY_TELEMETRY__LOG_FILTER` | `info` | Which logs to write, e.g. `info,huxley=debug`. `RUST_LOG` overrides it. |

## Custom CSS

Unsupported extra stylesheets for the web apps, read at startup. See [Custom CSS](theming.md#custom-css).

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_UI__STAFF_CUSTOM_CSS` | (unset) | A CSS file (at most 256 KB) the staff app loads after its theme |
| `HUXLEY_UI__PORTAL_CUSTOM_CSS` | (unset) | A CSS file (at most 256 KB) the client portal loads after its theme |

## The web apps

The staff app and the client portal are Node servers with a few settings of their own.

| Variable | What it does |
|---|---|
| `HUXLEY_API_URL` | Where they reach the API, e.g. `http://huxley:8080`. Only their servers call it; browsers never do. |
| `ORIGIN` | Their public URL, e.g. `https://huxley.example.com` |
| `BODY_SIZE_LIMIT` | The largest request they accept. Uploads pass through the staff app, so set it above `HUXLEY_STORAGE__MAX_UPLOAD_MB`, e.g. `30M`. |
| `ADDRESS_HEADER`, `XFF_DEPTH` | Behind a proxy, where to find the client's address, e.g. `X-Forwarded-For` and `1` |
