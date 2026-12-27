# Configuration

This page lists every setting the `huxley` server reads at startup, with its default. Most installs only change a few: the database, the web addresses and the key-encryption key, which the [installation](installation.md) handles for you.

**Who this is for:** people running the Huxley server.

Settings you change inside Huxley, such as outgoing email, modules or data retention, aren't here: they live in the database and are changed under **Settings**. See [Running Huxley](operations.md).

## How settings are read

The server reads its settings from three places. A later one overrides an earlier one:

1. Built-in defaults.
2. A TOML file: `huxley.toml` in the working directory, or the file given with `--config` or `HUXLEY_CONFIG`.
3. Environment variables.

Every setting has a name in the file and in the environment. In the environment, it's `HUXLEY_`, then the section and key in capitals, with **two underscores** between levels. So this in `huxley.toml`:

```toml
[engine.egress]
allow_private = true
```

is this in the environment:

```sh
HUXLEY_ENGINE__EGRESS__ALLOW_PRIVATE=true
```

The tables below give the environment name. Lower-case it and turn `__` into dots for the file: `HUXLEY_DATABASE__URL` is `url` under `[database]`.

- **Secrets from files.** Add `_FILE` to any variable to read its value from a file, for example `HUXLEY_CRYPTO__KEK_FILE=/run/secrets/kek`. This is how Docker and Kubernetes secrets are passed. A trailing newline is ignored.
- **Lists** are written as TOML arrays in the environment too, for example `HUXLEY_RUNNERS__HOSTS='[huxley, runners.example.com]'`.
- **Settings whose own name ends in `_file`** (`HUXLEY_RUNNERS__CLIENT_CA_FILE`, `HUXLEY_CRYPTO__VAULT__CA_CERT_FILE`, `HUXLEY_CRYPTO__VAULT__KUBERNETES__JWT_FILE` and `HUXLEY_CRYPTO__AZURE_KEY_VAULT__AUTH__FEDERATED_TOKEN_FILE`) take a path, like any other setting. For these four, the `_FILE` ending is part of the name, so it doesn't mean "read the value from a file".
- **Changes need a restart.** The server reads its settings once, when it starts.

### Where to set them

- **Docker Compose:** the common settings have short names in `.env` (see [Settings in .env](installation.md#settings-in-env)). Set anything else in a `docker-compose.override.yml`.
- **Helm:** the chart's `values.yaml` covers the common settings. Set anything else with `extraEnv` or `extraEnvFrom`. See [Kubernetes](kubernetes.md).
- **Cloud templates:** the Terraform variables cover the common settings. See [Cloud templates](cloud.md).

## The server

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_CONFIG` | `./huxley.toml`, if it exists | The TOML file to read. The same as `--config`. |
| `HUXLEY_ROLES` | `all` | What `huxley serve` runs: `api`, `worker`, `scheduler` or `all`, comma-separated. The same as `--roles`. Run more worker processes to run more workflows. |
| `HUXLEY_MIGRATE_ON_START` | `false` | Apply database migrations when the server starts. Otherwise run `huxley migrate` before starting a new version. |
| `HUXLEY_HTTP__BIND` | `0.0.0.0:8080` | Where the API listens |
| `HUXLEY_HTTP__SHUTDOWN_GRACE_SECS` | `30` | How long to wait for requests and jobs in progress when stopping |

## Database

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_DATABASE__URL` | (required) | The PostgreSQL connection URL, `postgres://user:password@host:5432/huxley`. The user owns Huxley's schema; Huxley switches to its restricted `huxley_app` role for normal work. |
| `HUXLEY_DATABASE__READ_URL` | (unset) | A read replica for reporting queries (dashboards and the analytics API). Unset: they use the primary. |
| `HUXLEY_DATABASE__POOLED` | `false` | `URL` goes through a transaction-pooling PgBouncer. The pooler must run `SET ROLE huxley_app` and set the statement timeout on each server connection; Huxley checks it does. See [PgBouncer](kubernetes.md#pgbouncer). |
| `HUXLEY_DATABASE__DIRECT_URL` | (unset) | Straight to PostgreSQL when `URL` goes through a pooler. Listening for notifications, migrations and admin commands use it. |
| `HUXLEY_DATABASE__MAX_CONNECTIONS` | `20` | Connections each process keeps |
| `HUXLEY_DATABASE__ACQUIRE_TIMEOUT_SECS` | `5` | How long to wait for a free connection |
| `HUXLEY_DATABASE__STATEMENT_TIMEOUT_MS` | `30000` | The longest any statement may run |

## Web addresses, proxies and sessions

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_AUTH__PUBLIC_URL` | (required for the API) | The staff app's URL as browsers see it, for example `https://huxley.example.com`. The API role won't start without it, because every password sign-in needs a passkey. Passkeys are bound to its host name, so changing the host later invalidates them. Single sign-on redirects to `<public URL>/login/oidc/callback`, and emails link to it. |
| `HUXLEY_HTTP__PORTAL_PUBLIC_URL` | (unset) | The client portal's URL, for example `https://support.example.com`, for the sign-in links it emails and for portal passkeys. Unset: no portal links are sent. |
| `HUXLEY_HTTP__TRUST_FORWARDED_FOR` | `false` | Take the client's address from `X-Forwarded-For`. Only when every request comes through proxies you control (Compose and Helm turn it on). |
| `HUXLEY_HTTP__PROXY_HOPS` | `1` | How many proxies append to `X-Forwarded-For`: `1` for a reverse proxy alone, `2` with a CDN in front of it |
| `HUXLEY_HTTP__CLIENT_IP_HEADER` | (unset) | A header your CDN sets to the client's address (`CF-Connecting-IP`, `X-Azure-ClientIP`, `True-Client-IP`). Only with the origin locked to the CDN; see [Behind a CDN](operations.md#behind-a-cdn). |
| `HUXLEY_HTTP__COOKIE_SECURE` | `true` | Mark the session cookie `Secure`. Turn off only for local development over plain HTTP. |
| `HUXLEY_HTTP__LOGIN_ATTEMPTS_PER_MINUTE` | `20` | Sign-in attempts allowed per client address each minute |
| `HUXLEY_AUTH__SESSION_IDLE_MINUTES` | `480` | Sign people out after this long without activity |
| `HUXLEY_AUTH__SESSION_ABSOLUTE_HOURS` | `168` | Sign people out this long after they sign in, whatever they're doing |
| `HUXLEY_AUTH__LOCKOUT_THRESHOLD` | `5` | Failed sign-ins in a row before an account locks for a while |
| `HUXLEY_AUTH__LOCKOUT_BASE_SECONDS` | `60` | The first lockout's length; it doubles with each further failure |
| `HUXLEY_AUTH__LOCKOUT_MAX_SECONDS` | `3600` | The longest a single lockout lasts |
| `HUXLEY_AUTH__IMPERSONATION_MINUTES` | `30` | How long impersonating someone lasts (5 to 240), however busy it is ([ADR-144](adr/0144-impersonation.md)) |
| `HUXLEY_AUTH__IMPERSONATION_NOTIFY` | `true` | Send staff a security notice when someone impersonates them |

## Secrets at rest

Secrets Huxley stores are encrypted with data keys, which a **key-encryption key** (KEK) protects. Configure at least one KEK. [Protecting secrets](operations.md#protecting-secrets) explains the choices and how to move between them.

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_CRYPTO__KEK` | (required unless a key service is set) | The KEK: 32 random bytes, base64. Make one with `huxley admin generate-kek`. Back it up: without it, encrypted data can't be recovered. |
| `HUXLEY_CRYPTO__RETIRED_KEKS` | `[]` | Previous KEKs, kept readable while `huxley admin rewrap-keys` moves data keys off them |
| `HUXLEY_CRYPTO__ACTIVE` | (the only one configured) | `local`, `vault`, `azure_key_vault` or `aws_kms`: which KEK wraps new data keys when more than one is configured |

### HashiCorp Vault or OpenBao

Setting `ADDRESS` turns this on. Set exactly one way to sign in: `TOKEN`, `APPROLE__…` or `KUBERNETES__…`.

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_CRYPTO__VAULT__ADDRESS` | (unset) | The server, for example `https://vault.internal:8200` |
| `HUXLEY_CRYPTO__VAULT__MOUNT` | `transit` | Where the Transit engine is mounted |
| `HUXLEY_CRYPTO__VAULT__KEY` | `huxley` | The Transit key's name (`aes256-gcm96` recommended) |
| `HUXLEY_CRYPTO__VAULT__NAMESPACE` | (unset) | A Vault Enterprise or OpenBao namespace |
| `HUXLEY_CRYPTO__VAULT__TOKEN` | (unset) | A token; use a periodic one |
| `HUXLEY_CRYPTO__VAULT__APPROLE__ROLE_ID`, `…__SECRET_ID` | (unset) | AppRole sign-in |
| `HUXLEY_CRYPTO__VAULT__APPROLE__MOUNT` | `approle` | Where AppRole is mounted |
| `HUXLEY_CRYPTO__VAULT__KUBERNETES__ROLE` | (unset) | Kubernetes service account sign-in |
| `HUXLEY_CRYPTO__VAULT__KUBERNETES__JWT_FILE` | `/var/run/secrets/kubernetes.io/serviceaccount/token` | The service account token |
| `HUXLEY_CRYPTO__VAULT__KUBERNETES__MOUNT` | `kubernetes` | Where Kubernetes auth is mounted |
| `HUXLEY_CRYPTO__VAULT__CA_CERT_FILE` | (unset) | Extra CA certificates (PEM) for a privately issued server certificate |
| `HUXLEY_CRYPTO__VAULT__ID` | `vault:<namespace/><mount>/<key>` | The name recorded against data keys this key wraps. Keep it stable. |
| `HUXLEY_CRYPTO__VAULT__TIMEOUT_SECS` | `10` | How long to wait for Vault |

### Azure Key Vault

Setting `VAULT_URL` turns this on. With no `AUTH__…` settings, Huxley uses managed identity, or workload identity when `AZURE_FEDERATED_TOKEN_FILE` is set.

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__VAULT_URL` | (unset) | The vault, for example `https://contoso.vault.azure.net`, or a Managed HSM |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__KEY` | `huxley` | The RSA key's name (3072 or 4096 bits recommended) |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__KEY_VERSION` | (the current one) | Wrap with this version instead |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__AUTH__TENANT_ID` | `AZURE_TENANT_ID` | The Entra tenant |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__AUTH__CLIENT_ID` | `AZURE_CLIENT_ID` | An app registration, or a user-assigned identity |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__AUTH__CLIENT_SECRET` | (unset) | The app registration's secret |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__AUTH__FEDERATED_TOKEN_FILE` | `AZURE_FEDERATED_TOKEN_FILE` | Workload identity's token |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__AUTH__AUTHORITY_HOST` | `AZURE_AUTHORITY_HOST`, then the public cloud | The sign-in host, for another Microsoft cloud |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__AUTH__MANAGED_IDENTITY_ENDPOINT` | (detected) | Overrides the managed identity endpoint |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__RESOURCE` | From the vault's host | The OAuth resource for tokens, for another Microsoft cloud |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__ID` | `azure:<vault>/<key>` | The name recorded against data keys this key wraps. Keep it stable. |
| `HUXLEY_CRYPTO__AZURE_KEY_VAULT__TIMEOUT_SECS` | `10` | How long to wait for Key Vault |

### AWS KMS

Setting `KEY_ID` turns this on. Without access keys, credentials come from the AWS default chain (ECS task role, EKS Pod Identity or IRSA, EC2 instance role).

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_CRYPTO__AWS_KMS__KEY_ID` | (unset) | The symmetric key: its ID, ARN, or an alias such as `alias/huxley` |
| `HUXLEY_CRYPTO__AWS_KMS__REGION` | `AWS_REGION`, then `AWS_DEFAULT_REGION` | The key's region (not needed with an ARN) |
| `HUXLEY_CRYPTO__AWS_KMS__ENDPOINT_URL` | (unset) | A VPC endpoint |
| `HUXLEY_CRYPTO__AWS_KMS__ACCESS_KEY_ID`, `…__SECRET_ACCESS_KEY`, `…__SESSION_TOKEN` | (unset) | Static credentials, for Huxley outside AWS |
| `HUXLEY_CRYPTO__AWS_KMS__ID` | `aws:<key_id>` | The name recorded against data keys this key wraps. Keep it stable. |
| `HUXLEY_CRYPTO__AWS_KMS__TIMEOUT_SECS` | `10` | How long to wait for KMS |

## Files

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_STORAGE__URL` | `./data/objects` (in the container image: `/var/lib/huxley/objects`) | Where attachments and large workflow data go: a directory, `s3://bucket[/prefix]` (AWS S3, DigitalOcean Spaces, MinIO) or `az://container`. Back up a local directory with the database. |
| `HUXLEY_STORAGE__OPTIONS__<NAME>` | | The store's settings and credentials, for example `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, `AWS_ENDPOINT` (for anything other than AWS), `AZURE_STORAGE_ACCOUNT_NAME`, `AZURE_STORAGE_ACCESS_KEY`. Without them, the provider's own `AWS_*` or `AZURE_*` environment variables are used, so a cloud role or managed identity needs none. |
| `HUXLEY_STORAGE__MAX_UPLOAD_MB` | `25` | The largest upload |

## Malware scanning

See [Malware scanning](attachment-scanning.md).

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_UPLOADS__SCAN__PROVIDER` | `off` | `off`, `clamav` or `metadefender` |
| `HUXLEY_UPLOADS__SCAN__WHILE_PENDING` | `hold` | `hold`: files can't be downloaded until scanned clean. `allow`: they can, until a scan finds something. |
| `HUXLEY_UPLOADS__SCAN__CLAMAV__ADDRESS` | `tcp://localhost:3310` | clamd's address: `tcp://host:port` or `unix:/path/to/clamd.sock` |
| `HUXLEY_UPLOADS__SCAN__CLAMAV__TIMEOUT_SECONDS` | `120` | How long to wait for ClamAV |
| `HUXLEY_UPLOADS__SCAN__METADEFENDER__URL` | `https://api.metadefender.com/v4` | MetaDefender Cloud, or your Core server, for example `http://metadefender:8008` |
| `HUXLEY_UPLOADS__SCAN__METADEFENDER__API_KEY` | (unset) | The API key. Cloud needs one. |
| `HUXLEY_UPLOADS__SCAN__METADEFENDER__RULE` | (unset) | Core: the workflow rule to scan with |
| `HUXLEY_UPLOADS__SCAN__METADEFENDER__TIMEOUT_SECONDS` | `300` | How long to wait for a result before trying again later |
| `HUXLEY_UPLOADS__SCAN__METADEFENDER__POLL_MILLISECONDS` | `1000` | How often to ask for the result |

## Workflows

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_ENGINE__CONCURRENCY` | `8` | Workflow jobs each worker process runs at once (1 to 256) |
| `HUXLEY_ENGINE__KINDS` | `[]` (all) | The job kinds this process takes: `advance`, `step`, `deadline`. For separate worker pools; see [Worker pools](kubernetes.md#worker-pools). |
| `HUXLEY_ENGINE__LEASE_SECS` | `60` | How long a crashed worker's jobs wait before another worker takes them |
| `HUXLEY_ENGINE__PAYLOAD__SPILL_KB` | `256` | Step inputs and outputs larger than this go to file storage, with a pointer in the database. `0` keeps them all in the database. |
| `HUXLEY_ENGINE__EGRESS__ALLOW_PRIVATE` | `false` | Let HTTP steps reach private and loopback addresses. Link-local addresses (cloud metadata) stay blocked. |
| `HUXLEY_ENGINE__EGRESS__PRIVATE_HOSTS` | `[]` | Host names that may resolve to private addresses anyway, for example `[api.internal, "*.corp.example"]` |
| `HUXLEY_ENGINE__EGRESS__DENIED_HOSTS` | `[]` | Host names workflows may never reach (same patterns) |
| `HUXLEY_ENGINE__EGRESS__MAX_RESPONSE_BYTES` | `1048576` | The largest response body an HTTP step reads |
| `HUXLEY_ENGINE__EGRESS__MAX_REDIRECTS` | `5` | Redirects an HTTP step follows |
| `HUXLEY_ENGINE__POLLS__FORGET_AFTER_DAYS` | `30` | Poll triggers forget an item that's no longer listed after this many days (1 to 3650); if it comes back later, it counts as new |
| `HUXLEY_ENGINE__POLLS__KEEP_ITEMS` | `5000` | The most items each poll trigger remembers (100 to 1,000,000), forgetting the longest unseen first. Items in the latest check are always kept. |
| `HUXLEY_ENGINE__EGRESS__MAX_TRANSFER_BYTES` | `5368709120` | The largest object a `storage.put` step copies from a URL (`from_url`), sent in parts (5 GiB by default) |
| `HUXLEY_ENGINE__AI__AWS__SERVER_ROLE` | `false` | Let Amazon Bedrock connections with no credentials use this server's own AWS role: EKS IRSA, ECS or EKS Pod Identity, or the EC2 instance profile (IMDSv2). Only connections owned by an MSP organization can use it. Turn it on only if everyone who can manage connections there may spend from that AWS account. The metadata endpoints are reached directly, not through the egress policy, which still blocks them for workflows. |
| `HUXLEY_ENGINE__AI__AWS__STS_ENDPOINT` | `https://sts.<region>.amazonaws.com` | The STS endpoint Bedrock connections assume roles through, for example a VPC endpoint |
| `HUXLEY_ENGINE__DATABASE_IDENTITY__AWS` | `false` | Let database connections that opt in (`identity: server`) sign in with this server's own AWS role, for DynamoDB and AWS IAM sign-ins (ADR-155). Only connections owned by an organization listed in `ORGS` can use it. |
| `HUXLEY_ENGINE__DATABASE_IDENTITY__AZURE` | `false` | The same for this server's Azure managed identity (AKS workload identity, App Service, or the VM's, with `AZURE_CLIENT_ID` for a user-assigned one), for Microsoft Entra sign-ins |
| `HUXLEY_ENGINE__DATABASE_IDENTITY__ORGS` | `[]` | The organization IDs whose connections may use the server's identity, for example `[0193…, 0194…]`. Empty: none. Their admins can reach whatever the role or identity can, so give it only the database rights those organizations' workflows need. Their clients use it only through connections the listed organization shares. |
| `HUXLEY_ENGINE__DATABASE_IDENTITY__AZURE_IMDS_ENDPOINT` | `http://169.254.169.254` | The Azure instance metadata endpoint |
| `HUXLEY_ENGINE__AI__AWS__IMDS_ENDPOINT` | `http://169.254.169.254` | The EC2 instance metadata endpoint, for example `http://[fd00:ec2::254]` on IPv6-only instances |

The egress settings also apply to audit streams; see [Streaming it to a SIEM](operations.md#streaming-it-to-a-siem).

## Script runners

See [Scripts and runners](runners.md).

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_RUNNERS__BIND` | (unset) | Where the API serves the runner gateway (gRPC with mutual TLS), for example `0.0.0.0:8443`. Unset: no gateway. |
| `HUXLEY_RUNNERS__HOSTS` | `[localhost]` | Names runners use to reach the gateway; its certificate covers them |
| `HUXLEY_RUNNERS__PUBLIC_URL` | (unset) | The gateway's address as runners see it, for example `https://runners.example.com:8443`, given to them when they enrol |
| `HUXLEY_RUNNERS__CLIENT_CA_FILE` | (unset) | A PEM bundle of your own CA: runners with certificates from it are accepted when registered by name |

## The Huxley Agent

Off by default. See [The Huxley Agent](agents.md).

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_AGENTS__ENABLED` | `false` | Turn the agent on: the server makes the agent CA and serves the agent API. Set it on the server and on the gateway. |
| `HUXLEY_AGENTS__GATEWAY__BIND` | `0.0.0.0:8444` | Where `huxley agent-gateway` listens |
| `HUXLEY_AGENTS__GATEWAY__HOSTS` | `[localhost]` | Names devices use to reach the gateway; its certificate covers them |
| `HUXLEY_AGENTS__GATEWAY__DATABASE_URL` | (unset) | The gateway's own login, a member of `huxley_agent_gateway` and nothing else (`huxley admin agent-gateway-login` creates it). The gateway refuses the server's own login. |
| `HUXLEY_AGENTS__GATEWAY__MAX_CONNECTIONS` | `10` | Database connections the gateway keeps |
| `HUXLEY_AGENTS__GATEWAY__PUBLIC_ADDRESS` | The first host and the bind port | Where devices connect, `host:port`, written into install configs |
| `HUXLEY_AGENTS__GATEWAY__UPDATES_DIR` | (unset) | The agent release repository to serve updates from. Unset: no updates are served. |
| `HUXLEY_AGENTS__GATEWAY__BROKER_BIND` | `127.0.0.1:8446` | Where the gateway's internal tunnel broker listens, for database steps through agents. Only the Huxley server connects to it (mutual TLS with a certificate only the server can get). Never publish it. |
| `HUXLEY_AGENTS__GATEWAY__BROKER_HOSTS` | `[localhost]` | Names the server uses to reach this replica's broker; its certificate covers them |
| `HUXLEY_AGENTS__GATEWAY__BROKER_ADDRESS` | The first broker host and the bind port | Where the server dials this replica's broker, `host:port`. With several replicas, each needs its own (for example its pod's name). |

## Packs and datasets

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_PACKS__REGISTRIES` | `[]` | Pack registries to browse, for example `[{url="https://packs.usehuxley.io/index.json", key="hxfp_…"}]`. With a `key`, the registry's index must be signed by it. See [Packs](packs.md#from-a-registry). |
| `HUXLEY_PACKS__TRUSTED_KEYS` | `[]` | Fingerprints of publisher keys (`hxfp_…`) whose signed packs are trusted |
| `HUXLEY_DATASETS__CONSOLE_URL` | (unset) | A connection URL for the datasets SQL console, as a login that's a member of `huxley_datasets_reader` and nothing else. Unset: no console. See [Datasets](datasets.md). |

## Updates

See [Updates](operations.md#updates).

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_UPDATES__CHECK` | `true` | Check daily for a new Huxley release and tell owners. `false`: Huxley never calls out (air-gapped installs). |
| `HUXLEY_UPDATES__URL` | `https://api.github.com/repos/usehuxley/huxley/releases/latest` | Where releases are looked up: a GitHub-style latest-release endpoint, for example a mirror |

## Telemetry

See [Observability](observability.md).

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_TELEMETRY__OTLP_ENDPOINT` | (unset) | An OTLP gRPC endpoint for traces, metrics and logs, for example `http://otel-collector:4317`. Unset: nothing is exported. |
| `HUXLEY_TELEMETRY__SAMPLE_RATIO` | `1.0` | The share of new traces to sample, `0.0` to `1.0` |
| `HUXLEY_TELEMETRY__ENVIRONMENT` | `development` | The environment name on everything exported (Compose and Helm set `production`) |
| `HUXLEY_TELEMETRY__SERVICE_NAME` | `huxley` | The service name on everything exported |
| `HUXLEY_TELEMETRY__LOG_FORMAT` | `json` | Log format on standard output: `json` or `pretty` |
| `HUXLEY_TELEMETRY__LOG_FILTER` | `info` | Which logs to write, for example `info,huxley=debug`. `RUST_LOG` overrides it. |

## Custom CSS

Extra stylesheets for the web apps, read when the server starts. They're unsupported: class names and page structure change between releases, so prefer [themes](theming.md). See [Custom CSS](theming.md#custom-css).

| Variable | Default | What it does |
|---|---|---|
| `HUXLEY_UI__STAFF_CUSTOM_CSS` | (unset) | The path to a CSS file (at most 256 KB) the staff app loads after its theme |
| `HUXLEY_UI__PORTAL_CUSTOM_CSS` | (unset) | The path to a CSS file (at most 256 KB) the client portal loads after its theme |

A missing, unreadable or oversized file stops the server from starting, so a typo shows up straight away.

## The web apps

The staff app and the client portal are Node servers with a few settings of their own. They don't read `huxley.toml`.

| Variable | What it does |
|---|---|
| `HUXLEY_API_URL` | Where they reach the API, for example `http://huxley:8080`. Only their servers call it; browsers never do. |
| `ORIGIN` | Their public URL, for example `https://huxley.example.com` |
| `BODY_SIZE_LIMIT` | The largest request they accept. Uploads pass through the staff app (and files sent with secret requests through the portal), so set it above `HUXLEY_STORAGE__MAX_UPLOAD_MB`, for example `30M`. |
| `ADDRESS_HEADER`, `XFF_DEPTH` | Behind a proxy, where to find the client's address, for example `X-Forwarded-For` and `1` |
| `HOST`, `PORT` | Where they listen. The images use `0.0.0.0` and `3000`. |
