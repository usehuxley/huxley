# Installing Huxley

Huxley is one server binary (`huxley`), the staff web app, the client portal and PostgreSQL. The simplest way to run them together is the Docker Compose stack in [`deploy/compose`](https://github.com/usehuxley/huxley/tree/main/deploy/compose), on one host. For larger installs, see [Kubernetes](kubernetes.md) and the [cloud templates](cloud.md).

::: warning Pre-release
Huxley hasn't had a release yet. Expect breaking changes between versions, and don't use it for production work yet.
:::

## With Docker Compose

You need a Linux host with Docker (or Podman) and Compose, and DNS names for the staff app and the client portal pointing at it. Ports 80 and 443 must be reachable for Caddy to get certificates.

```sh
git clone https://github.com/usehuxley/huxley.git
cd huxley/deploy/compose
./install.sh
```

`install.sh` creates `.env` from `.env.example` and generates the database password and the **key-encryption key** in `secrets/`. It never overwrites files that exist, so it's safe to re-run. Back up `secrets/kek`: without it, the secrets Huxley stores can't be decrypted (see [Protecting secrets](operations.md#protecting-secrets)).

Set your host names in `.env`:

```sh
HUXLEY_DOMAIN=huxley.example.com
HUXLEY_PORTAL_DOMAIN=support.example.com
```

Then start the stack and create the first user:

```sh
docker compose up -d --build
docker compose run --rm huxley admin bootstrap \
  --org-name "Your MSP" --email you@example.com --name "Your Name" \
  --preset service-desk
```

`bootstrap` creates the root organization and the first user, who gets the Owner role, and prints a generated password once. `--org-name` and `--name` are optional: the setup wizard asks for both.

### First-run setup

Sign in at `https://<HUXLEY_DOMAIN>` with the generated password. Before anything else, the **setup wizard** takes the first owner through:

1. **Your account:** your name, and a new password to replace the generated one. It must be different.
2. **Company:** the name of the root organization, your MSP or the company that owns it.
3. **Email:** how Huxley sends email: an SMTP server (host, port, security, and a username and password if it needs a login) or Microsoft 365 through Microsoft Graph (tenant ID, client ID and client secret). **Send a test email** tries the settings without saving them. See [Email](operations.md#email).
4. **Modules:** which feature modules to use. The preset's are ticked. Modules another one needs are turned on with it.
5. **Built-in packs:** workflows and content that ship with Huxley, installed at your company. Their workflows arrive published with their triggers off, so nothing runs until you switch it on.
6. **From a registry:** integrations and other packs from your configured [pack registries](packs.md#from-a-registry). With none configured, this step explains how to add one, or to upload a pack later.

Until the wizard is finished, the first owner is sent back to it from every page. Other users aren't affected. Every choice can be changed later under **Settings**. For automated installs, `bootstrap --skip-setup` marks setup complete, so nobody sees the wizard; set email up with `huxley admin email` instead (see [Email](operations.md#email)). Instances set up before the wizard existed don't get it.

The **preset** chooses which feature modules start on:

| Preset | Modules |
|---|---|
| `automation` | None: Huxley as an automation engine |
| `service-desk` | Clients and contacts, service desk, changes and problems, workforce, assets, knowledge base, client portal |
| `full` | Everything released |

Change them any time under **Settings → Modules**.

### What's in `.env`

| Setting | What it's for |
|---|---|
| `HUXLEY_DOMAIN`, `HUXLEY_PORTAL_DOMAIN` | The staff app's and the client portal's host names. Caddy gets their certificates. |
| `HUXLEY_VERSION` | The image tag to run when pulling images instead of building |
| `HUXLEY_ENVIRONMENT` | The environment name on telemetry, e.g. `production` |
| `HUXLEY_OTLP_ENDPOINT` | Where to send traces, metrics and logs (see [Observability](observability.md)) |
| `HUXLEY_CLIENT_IP_HEADER` | Behind a CDN: the header with the client's address (see [Behind a CDN](operations.md#behind-a-cdn)) |
| `HUXLEY_SCAN_PROVIDER`, `HUXLEY_SCAN_WHILE_PENDING`, `HUXLEY_METADEFENDER_URL`, `HUXLEY_METADEFENDER_API_KEY` | Malware scanning of uploads (see [Malware scanning](attachment-scanning.md)) |
| `HUXLEY_UPDATE_CHECK` | `false` stops the daily check for a new release (see [Updates](operations.md#updates)) |
| `HUXLEY_PACK_REGISTRIES`, `HUXLEY_PACK_TRUSTED_KEYS` | Pack registries to browse, and publisher keys to trust (see [Packs](packs.md#from-a-registry)) |

These map onto the server's own settings. Anything else in [Configuration](configuration.md) can be set by adding it to the `huxley` service's `environment` in a `docker-compose.override.yml`.

### Optional services

Compose profiles add services to the stack:

| Profile | What it adds |
|---|---|
| `runner` | A script runner, for scripts in workflows. Enrol it first; see [Scripts and runners](runners.md). |
| `observability` | An OpenTelemetry Collector. Set `HUXLEY_OTLP_ENDPOINT=http://otel-collector:4317` too. |
| `clamav` | ClamAV, to scan uploads. Set `HUXLEY_SCAN_PROVIDER=clamav` too. |

Start them with `--profile`, e.g. `docker compose --profile runner up -d`.

## Updating

Back up first (see [Backup and restore](backup.md)), then:

```sh
cd huxley/deploy/compose
git pull
docker compose up -d --build                          # migrations run before the server starts
docker compose up -d --force-recreate --no-deps caddy # pick up Caddyfile changes
```

Caddy is recreated because the Caddyfile is mounted as a single file. A running container keeps the old copy when `git pull` replaces it.

To pull images instead of building them, set `HUXLEY_VERSION` in `.env` and leave out `--build`.

## If every owner is locked out

`huxley admin create-user --owner` creates a new owner from the server's command line:

```sh
docker compose run --rm huxley admin create-user --owner --email you@example.com --name "Your Name"
```

## Next

- [Configuration](configuration.md): every server setting.
- [Running Huxley](operations.md): email, retention, the audit log, CDNs and secrets.
- [Users and access](accounts.md): sign-in, single sign-on, teams and API tokens.
- [Your first workflow](getting-started.md).
