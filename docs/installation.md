# Installing Huxley

This page takes you from an empty server to a running Huxley you can sign in to. It covers the common case, Docker Compose on one host, step by step, and points you to the other ways to run it.

**Who this is for:** people installing and running the Huxley server. If someone else runs it and you only need to sign in, start with [Huxley basics](basics.md).

::: warning Pre-release
Huxley hasn't had a release yet. Expect breaking changes between versions, and don't use it for production work yet.
:::

## Choose how to run it

| Option | Good for | Guide |
|---|---|---|
| **Docker Compose** | One server: trying Huxley, or a small install | [With Docker Compose](#with-docker-compose), below |
| **Kubernetes (Helm)** | Larger installs that scale out | [Kubernetes](kubernetes.md) |
| **A plain host (systemd)** | One server without containers | [On a plain host](systemd.md) |
| **Cloud templates (Terraform)** | AWS, Azure or DigitalOcean with managed services | [Cloud templates](cloud.md) |
| **Marketplace image** | A ready-made server on a cloud marketplace, once Huxley is listed | [From a marketplace image](cloud.md#from-a-marketplace-image) |

There are no operating system packages (deb, rpm) for the server; [`deploy/systemd`](systemd.md) has unit files for running it without them. The installers under `packaging/` in the repository are for the [Huxley Agent](agents.md) that runs on managed devices, not for the server.

### What you're installing

Whichever option you pick, a Huxley install has the same parts:

- **The `huxley` server.** One binary with three roles: `api` (the REST API, webhooks, SCIM and MCP), `worker` (runs workflow steps) and `scheduler` (timers, schedules, retention, audit sealing). A small install runs all three in one process.
- **The staff web app** and **the client portal**, two small Node servers. Browsers talk to them, and they talk to the API.
- **PostgreSQL 16 or later.** Huxley's migrations create the `ltree`, `pgcrypto` and `pg_trgm` extensions, so they must be available. `pgvector` is used if it's there.
- **File storage** for attachments and large workflow data: a folder, or an S3 or Azure Blob bucket.
- **A key-encryption key** that protects the secrets Huxley stores. See [Protecting secrets](operations.md#protecting-secrets).

## With Docker Compose

The Compose stack in [`deploy/compose`](https://github.com/usehuxley/huxley/tree/main/deploy/compose) runs everything on one host: PostgreSQL, the server, the web app, the portal, and Caddy in front, which gets TLS certificates for you.

**Before you start:**

- A Linux host with Docker and the Compose plugin (or Podman with Compose). Until images are published, Compose builds Huxley from source, which needs about 8 GB of memory.
- Two DNS names pointing at the host: one for the staff app (for example `huxley.example.com`) and one for the client portal (for example `support.example.com`).
- Ports 80 and 443 reachable from the internet, so Caddy can get certificates.
- Somewhere safe to keep a backup of the key-encryption key, such as a password manager.

<Video title="Installing Huxley with Docker Compose" summary="2–3 min: clone the repository, run install.sh, set the two domains in .env, docker compose up, run admin bootstrap, then sign in and reach the setup wizard" />

### Install it

1. Get the files and prepare the secrets:

   ```sh
   git clone https://github.com/usehuxley/huxley.git
   cd huxley/deploy/compose
   ./install.sh
   ```

   `install.sh` copies `.env.example` to `.env` and creates `secrets/`: the database password and connection URL, the **key-encryption key** (`secrets/kek`), and a database login for the optional agent gateway. It never overwrites a file that exists, so it's safe to run again.

2. **Back up `secrets/kek` now**, somewhere other than this server. Without it, the secrets Huxley stores can't be decrypted, ever. See [Backup and restore](backup.md).

3. Open `.env` and set your two host names:

   ```sh
   HUXLEY_DOMAIN=huxley.example.com
   HUXLEY_PORTAL_DOMAIN=support.example.com
   ```

   The other settings in `.env` are optional; see [Settings in .env](#settings-in-env).

4. Build and start the stack:

   ```sh
   docker compose up -d --build
   ```

   The first build takes a while. Database migrations run before the server starts. Check that everything is up with `docker compose ps`: `huxley`, `web` and `portal` should show `healthy`.

5. Create your organization and the first user:

   ```sh
   docker compose run --rm huxley admin bootstrap \
     --email you@example.com --name "Your Name" --preset service-desk
   ```

   This prints a generated password **once**. Copy it. The first user gets the **Owner** role. See [Bootstrap options](#bootstrap-options) for the other flags.

6. Open `https://huxley.example.com` (your `HUXLEY_DOMAIN`), sign in with your email and the generated password, and complete the setup wizard (next section).

### Complete the setup wizard

The first time the first owner signs in, Huxley opens **Set up Huxley**. Until it's finished, that owner is sent back to it from every page. Other users aren't affected.

1. **Passkey.** Every password sign-in in Huxley also needs a passkey: your fingerprint, face, device PIN or a security key. Give it a **Passkey name**, type the **Password you were given**, click **Add a Passkey** and follow your browser's prompt. Save the **recovery codes** Huxley shows; they appear only once.
2. **Your account.** Type **Your name**, the **Password you were given**, and a **New password** (twice). The new password must be different.
3. **Start.** **Start New** carries on with the steps below. **Restore From Backup** makes this new instance the one in a backup instead (see [Restore from the setup wizard](backup.md#restore-from-the-setup-wizard)), and the wizard ends there.
4. **Company.** The **Company name** of the organization at the top of Huxley: your MSP, or the company that owns it. Your clients go below it.
5. **Email.** How Huxley sends password resets, invitations and notifications: **An SMTP server** or **Microsoft 365 (Microsoft Graph)**. **Send Test Email** tries the settings without saving them. Click **Save and Continue**. You can't go past this step until email is set up. See [Email](operations.md#email) for what to enter.
6. **Modules.** The features to turn on. The preset's are ticked, and modules another one needs are turned on with it.
7. **Built-in packs.** Workflows and content that ship with Huxley, installed at your company. Their workflows arrive in the **System** folder, published with their triggers off, so nothing runs until you switch it on.
8. **From a registry.** Integrations and other packs from your configured [pack registries](packs.md#from-a-registry). With none configured, the step explains how to add one; you can also upload a pack later under **Settings → Packs**.
9. **You're set up.** Click **Go to Huxley**.

<Screenshot alt="The Set up Huxley wizard on its Email step: the row of steps at the top (Passkey, Your account, Start, Company, Email, Modules, Built-in packs, From a registry) with Email highlighted, the Send through choice between An SMTP server and Microsoft 365 (Microsoft Graph), the From, Server, Port and Security fields, and the Send Test Email and Save and Continue buttons" />

Everything you choose here can be changed later under **Settings**. Passkeys are bound to the staff app's host name (`HUXLEY_DOMAIN`, or `HUXLEY_AUTH__PUBLIC_URL` outside Compose), so always sign in at that exact address, and choose it before anyone adds a passkey: changing it later means everyone adds their passkeys again.

### Bootstrap options

`huxley admin bootstrap` sets up a new instance once. It applies migrations first, and fails if the instance is already set up.

| Flag | Default | What it does |
|---|---|---|
| `--email` | (required) | The first user's email |
| `--name` | The email's local part | The first user's name. The wizard asks again. |
| `--org-name` | `My Company` | The root organization's name. The wizard asks again. |
| `--preset` | `automation` | Which feature modules start on (below) |
| `--password-stdin` | | Read the first user's password from the first line of standard input instead of generating one |
| `--skip-setup` | | Mark setup as finished, so nobody sees the wizard. For automated installs: set email up with `huxley admin email` instead (see [Email](operations.md#email)). |

| Preset | Modules |
|---|---|
| `automation` | None: Huxley as an automation engine |
| `service-desk` | Clients and contacts, service desk, change and problem management, workforce, assets and CMDB, knowledge base, client portal |
| `full` | Every module |

Change modules any time under **Settings → Modules**.

### Settings in .env

`.env` holds short names for the settings most installs change. Compose passes them to the server under their full names, listed in [Configuration](configuration.md).

| Setting | Default | What it's for |
|---|---|---|
| `HUXLEY_DOMAIN`, `HUXLEY_PORTAL_DOMAIN` | `localhost`, `portal.localhost` | The staff app's and the client portal's host names. Caddy gets their certificates. |
| `HUXLEY_VERSION` | `latest` | The image tag to run when you pull images instead of building them |
| `HUXLEY_ENVIRONMENT` | `production` | The environment name on telemetry |
| `HUXLEY_OTLP_ENDPOINT` | (empty) | Where to send traces, metrics and logs; see [Observability](observability.md) |
| `HUXLEY_CLIENT_IP_HEADER` | (empty) | Behind a CDN: the header with the client's address; see [Behind a CDN](operations.md#behind-a-cdn) |
| `HUXLEY_SCAN_PROVIDER` | `off` | Malware scanning of uploads: `off`, `clamav` or `metadefender`; see [Malware scanning](attachment-scanning.md) |
| `HUXLEY_SCAN_WHILE_PENDING` | `hold` | `hold` or `allow`: whether files can be downloaded before their scan |
| `HUXLEY_CLAMAV_ADDRESS` | `tcp://clamav:3310` | The ClamAV server to use: the one `--profile clamav` starts, or your own |
| `HUXLEY_METADEFENDER_URL`, `HUXLEY_METADEFENDER_API_KEY` | MetaDefender Cloud, (empty) | The MetaDefender server and its API key |
| `HUXLEY_UPDATE_CHECK` | `true` | `false` stops the daily check for a new release; see [Updates](operations.md#updates) |
| `HUXLEY_PACK_REGISTRIES`, `HUXLEY_PACK_TRUSTED_KEYS` | `[]` | Pack registries to browse, and publisher keys to trust; see [Packs](packs.md#from-a-registry) |
| `HUXLEY_AGENTS_ENABLED`, `HUXLEY_AGENT_DOMAIN` | `false`, `agents.example.com` | The [Huxley Agent](agents.md) and the name devices use to reach its gateway |

After changing `.env`, run `docker compose up -d` to apply it.

For any other server setting, add a `docker-compose.override.yml` next to `docker-compose.yml`. Compose reads it automatically:

```yaml
services:
  huxley:
    environment:
      HUXLEY_AUTH__SESSION_IDLE_MINUTES: "240"
      HUXLEY_STORAGE__MAX_UPLOAD_MB: "50"
```

### Optional services

Compose profiles add services to the stack. Start one with `--profile`, for example `docker compose --profile runner up -d`.

| Profile | What it adds | Also set |
|---|---|---|
| `runner` | A script runner, for scripts in workflows. Enrol it first; see [Scripts and runners](runners.md). | |
| `observability` | An OpenTelemetry Collector | `HUXLEY_OTLP_ENDPOINT=http://otel-collector:4317` |
| `clamav` | ClamAV, to scan uploads | `HUXLEY_SCAN_PROVIDER=clamav` |
| `agents` | The Huxley Agent gateway, published on port 8444 | `HUXLEY_AGENTS_ENABLED=true` and `HUXLEY_AGENT_DOMAIN`; see [The Huxley Agent](agents.md) |

## Updating

Huxley tells owners when a new release is out (see [Updates](operations.md#updates)), but never updates itself. To update a Compose install:

1. Back up first: see [Backup and restore](backup.md).
2. Get the new version and rebuild:

   ```sh
   cd huxley/deploy/compose
   git pull
   docker compose up -d --build
   ```

   Migrations run before the new server starts.
3. Recreate Caddy so it picks up any change to the Caddyfile:

   ```sh
   docker compose up -d --force-recreate --no-deps caddy
   ```

   The Caddyfile is mounted as a single file, so a running Caddy keeps the old copy when `git pull` replaces it.

To pull published images instead of building, set `HUXLEY_VERSION` in `.env` to the release's tag and run `docker compose pull && docker compose up -d`. No images are published yet.

On Kubernetes, see [Upgrading](kubernetes.md#upgrading).

## If every owner is locked out

If no owner can sign in, create a new owner from the server's command line. `huxley admin create-user --owner` creates a local user and grants the **Owner** role at the root organization:

```sh
docker compose run --rm huxley admin create-user --owner \
  --email you@example.com --name "Your Name"
```

It prints a generated password once. To choose the password, pipe it in with `--password-stdin` (add `-T` to `docker compose run`). At the new owner's first sign-in, Huxley asks them to add a passkey.

If only one person has lost their passkey and recovery codes, an administrator can remove their passkeys instead; see [Users and access](accounts.md).

On Kubernetes, run the same command in the API pod: `kubectl -n huxley exec deploy/huxley-api -- huxley admin create-user --owner …`.

## Next

- [Running Huxley](operations.md): email, updates, retention, the audit log, CDNs and protecting secrets.
- [Backup and restore](backup.md): set up backups before you rely on Huxley.
- [Configuration](configuration.md): every server setting.
- [Users and access](accounts.md): add your team, single sign-on and roles.
