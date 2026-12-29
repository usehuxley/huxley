# Running Huxley

This page covers the day-to-day work of keeping a Huxley instance healthy: outgoing email, updates, data retention, the audit log, running behind a CDN, and protecting the secrets Huxley stores.

**Who this is for:** people running the Huxley server, and administrators who manage its platform settings.

**Before you start:**

- Huxley is installed (see [Installing Huxley](installation.md)).
- For the **Settings** pages on this page, you need the permission each section names. The built-in Owner role has them all.
- For the command-line tasks, you need a shell where `huxley` runs with the server's configuration: `docker compose run --rm huxley …` with Compose, or `kubectl exec deploy/huxley-api -- huxley …` on Kubernetes.

For backups, see [Backup and restore](backup.md). For metrics and alerts, see [Observability](observability.md).

## Email

Huxley sends its own email (sign-in and portal links, invitations, password resets, notifications, reports, and the `core.email` workflow step) through an SMTP server or through Microsoft 365. Until it's set up, email is off and the features that need it are hidden. Service desk mailboxes send their replies with their own settings; see [Service desk](servicedesk.md).

You can set it up in three places:

- **The setup wizard.** Its **Email** step comes after **Company**, and setup can't be finished without it.
- **Settings → Email**, at any time. You need permission to set up Huxley's email (`platform:email:manage`).
- **The command line**, for automated installs. See [Set up email from the command line](#set-up-email-from-the-command-line).

Emails with links also need the staff app's address, `HUXLEY_AUTH__PUBLIC_URL` (see [Configuration](configuration.md#web-addresses-proxies-and-sessions)). Compose and Helm set it for you.

### Set up email in Settings

1. Go to **Settings → Email**.
2. Under **Send through**, choose **An SMTP server** or **Microsoft 365 (Microsoft Graph)**, and fill in its fields (below).
3. Fill in **From**, for example `Huxley <huxley@example.com>`.
4. Under **Send a test email to**, check the address and click **Send Test Email**. This tries the settings without saving them.
5. Click **Save**.

<Screenshot alt="Settings → Email with An SMTP server selected under Send through: the From, Server, Port, Security, Username and Password fields, the Send a test email to field with the Send Test Email button, and the Save button" />

Saved changes take effect at once in the server that saved them, and within 15 seconds in the others. The password or client secret is encrypted in the database (see [Protecting secrets](#protecting-secrets)) and never shown again: leave the field blank to keep the saved one.

### Send through an SMTP server

Fill in **Server**, **Port** and **Security**:

| Security | Usual port | Use it for |
|---|---|---|
| **STARTTLS** | 587 | Most mail providers (the default) |
| **TLS** | 465 | Providers that want TLS from the start |
| **None** | 25 | Only a relay on your own network |

Add a **Username** and **Password** if the server needs a login. Leave **Username** blank if it doesn't.

### Send through Microsoft 365

Use Microsoft Graph when SMTP sending (SMTP AUTH) is turned off in your tenant. No integration pack is needed.

1. In Microsoft Entra ID, register an app and add a client secret.
2. Grant the app the **Mail.Send** application permission, with admin consent.
3. In Huxley, enter the **Tenant ID** (or a domain, such as `contoso.onmicrosoft.com`), the app's **Client ID**, and the **Client secret**: the secret's value, not its ID.
4. Set **From** to a mailbox that exists in the tenant. A shared mailbox works. Mail goes out as that mailbox and is kept in its Sent Items.

::: warning
`Mail.Send` lets the app send as **any** mailbox in the tenant. To allow only Huxley's, limit the app with an Exchange Online [RBAC for Applications](https://learn.microsoft.com/en-us/exchange/permissions-exo/application-rbac) management scope (or the older application access policy).
:::

For another Microsoft cloud, open **Another Microsoft cloud** and enter its **Graph URL** (for example `https://graph.microsoft.us/v1.0`) and **Sign-in URL** (for example `https://login.microsoftonline.us`).

### Set up email from the command line

`huxley admin email` does the same as the settings page, for scripted installs. Passwords and secrets are read from standard input, so they stay out of shell history and process lists.

```sh
# SMTP. --port defaults to 587 and --security to starttls (or tls, none).
printf '%s\n' "$SMTP_PASSWORD" | huxley admin email smtp --host smtp.example.com \
  --username huxley@example.com --password-stdin --from 'Huxley <huxley@example.com>'

# Microsoft 365. Add --graph-url and --login-url for another Microsoft cloud.
printf '%s\n' "$CLIENT_SECRET" | huxley admin email graph --tenant-id contoso.onmicrosoft.com \
  --client-id 00000000-0000-0000-0000-000000000000 --client-secret-stdin \
  --from 'Huxley <huxley@example.com>'

huxley admin email show                     # the saved settings, without the secret
huxley admin email test --to you@example.com
```

`smtp` and `graph` replace the saved settings. Without `--password-stdin`, no SMTP password is kept. With Compose, add `-T` when piping in: `printf … | docker compose run --rm -T huxley admin email smtp …`.

Email used to be set with `HUXLEY_EMAIL__*` environment variables. They're no longer read, and the server logs a warning if any are still set. An instance that used them must set email up once under **Settings → Email**.

## Check the platform status

**Settings → Platform Status** shows whether the web app can reach the API, and the API its database, with the API's version. You need permission to turn modules on and off (`platform:modules:manage`). If it says the web app can't reach the API, check that the server is running and that the web app's `HUXLEY_API_URL` points at it.

For monitoring, probe the API directly:

- `/healthz`: the process is alive (liveness). Container health checks use `huxley healthcheck`, which calls it.
- `/readyz`: the process can serve requests, including reaching the database (readiness).

## Updates

Huxley checks for a new release a minute after the scheduler starts, then daily. It asks `updates.url`, GitHub's latest-release endpoint for `usehuxley/huxley` by default. The request sends only a User-Agent with the running version (for example `huxley/1.1.0`): no instance ID, address or usage.

### See whether an update is available

1. Go to **Settings → Updates**. You need **See which Huxley version is running and check for new releases** (`platform:updates:manage`). Owners and administrators have it.
2. The page shows the **Running** version, the **Latest release** with a link to its **Release notes**, when it was **Last checked**, and the **Last error**, if any.
3. Click **Check Now** to check straight away.

When a release is newer than the running version, every active owner is notified once for that version, in the app and by email (`system.update_available`), and workflows can start on the `system.update_available` event (`version`, `running`, `name`, `url`, `link`). Each owner can turn this off in their notification preferences. Huxley never updates itself: see [Updating](installation.md#updating) (Compose) or [Upgrading](kubernetes.md#upgrading) (Helm).

### Turn update checks off

For an air-gapped install, or if you don't want Huxley to call out:

- **Compose:** `HUXLEY_UPDATE_CHECK=false` in `.env`.
- **Helm:** `updates.check: false`.
- **Anywhere else:** `HUXLEY_UPDATES__CHECK=false`.

Huxley then never calls out, and **Settings → Updates** says checks are off.

## Data retention

Some data grows without end, so a daily sweep removes what's older than its retention. You need permission to set retention (`platform:retention:manage`).

| What | Kept for (default) | Notes |
| --- | --- | --- |
| **Finished workflow runs** | 12 months | With their step details, any data stored in file storage, and the integration events that started them. Runs still running or waiting are never removed. |
| **Delivered events** | 30 days | Events workflows haven't picked up yet stay. |
| **Read notifications** | 180 days | Unread ones stay. |
| **AI call records** | 365 days | Usage and cost history. |

To change them:

1. Go to **Settings → Data Retention**.
2. Change **Finished workflow runs (months)**, **Delivered events (days)**, **Read notifications (days)** or **AI call records (days)**.
3. Click **Save**.

The sweep runs in the scheduler a few minutes after it starts, then daily. Under **The Sweep**, the page shows what the last sweep removed, and **Sweep Now** runs it straight away. The sweep also clears expired short-lived records, such as used portal sign-in links and old rate-limit counters.

The **audit log** isn't swept. Export or stream it to your SIEM or archive instead (see [The audit log](#the-audit-log)).

## The audit log

Every change is recorded in the audit log. It's a hash chain: each record carries the hash of the one before it, so an edit or a deletion breaks the chain. Records are chained ("sealed") by the scheduler about a second after their change commits. The audit list and verification seal anything waiting first.

### Verify the audit log

```sh
huxley admin verify-audit
```

It recomputes the chain and reports whether it's intact. It exits non-zero if any record was altered or removed.

### Who can read it

Reading the audit log needs permission to view it (`audit:read`). Where it's granted decides what you see:

- **At the root organization:** every record, including instance-wide ones (settings, roles, exports).
- **At another organization:** that organization's records and, where the permission is inherited, those of the organizations below it. Records without an organization aren't included.

The export (`GET /api/v1/audit/export`) follows the same rule. It takes the same filters as the list (`action`, `impersonated`, `impersonationId`, `onBehalfOf`), plus `from` and `to`, so **Export** in **Settings → Audit Log** downloads what the page shows. The built-in Read-only role has this permission, so a read-only user at a client sees that client's audit trail.

### Streaming it to a SIEM

Audit streaming sends records to your SIEM as they're sealed, in order. You need permission to manage audit streams (`platform:audit_streams:manage`).

1. Go to **Settings → Audit Streaming** and click **New Stream**.
2. Give it a **Name** and choose a **Destination**:
   - **Webhook:** NDJSON, one record per line, POSTed to your **URL**. The secret goes in the **Header** you choose (`Authorization` by default) as the **Header value**. For syslog, Elastic, Microsoft Sentinel, Datadog and others, point a webhook at a forwarder such as [Vector](https://vector.dev) or [Fluent Bit](https://fluentbit.io).
   - **Splunk HEC:** the collector's **URL** (for example `https://splunk.example.com:8088`) and an **HEC token**. Events arrive with sourcetype `huxley:audit`.
3. To send the existing records too, tick **Send the whole audit log, not just what's recorded from now on**.
4. Click **Add Stream**, then **Send a Test** to check the destination.

Each record is the same as in an export: the actor, action, organization, target, details, its sequence number, the previous record's hash, and its own hash. Your SIEM can check the chain independently.

If the destination fails, the stream keeps its place, backs off (up to 10 minutes) and catches up when the destination is back. The page shows the error and how many records are waiting. Delivery is at least once, so deduplicate on `id` if your SIEM needs to.

Streams go out through the same egress rules as workflow steps. A destination on a private network has to be allowed with `engine.egress.private_hosts` or `engine.egress.allow_private` (see [Workflows](configuration.md#workflows)).

## When jobs wait for workers

Runs, timers, schedules and run timeouts all move through the job queue, and only worker processes take jobs from it. If the workers are down, stuck or too few, due jobs pile up.

- **Engine → Overview** warns everyone who can see workflows once the oldest due job has waited more than a minute: **Workflow jobs are waiting for workers**.
- **Settings → Workflow Jobs** (`platform:jobs:manage`) has a **Queue** card. It shows the jobs waiting and running for each kind, and the oldest wait. Worker pools can take only some kinds (`HUXLEY_ENGINE__KINDS`), so one stalled kind points to its pool.
- With telemetry export on, the `huxley.jobs.oldest_due` gauge and the `HuxleyJobsDelayed` and `HuxleyJobsWaiting` alerts report the same wait (see [Observability](observability.md)).

The API doesn't run these jobs itself while workers are away. The one exception is an approval past its expiry: deciding it in Huxley or the portal expires it on the spot.

## Retry jobs set aside

A workflow job that keeps failing for reasons outside the workflow, such as the database or a worker crashing, is set aside rather than retried forever. You need permission to see and retry failed jobs (`platform:jobs:manage`).

1. Go to **Settings → Workflow Jobs**. **Jobs Set Aside** lists each one with its kind, attempts and last error.
2. Fix the cause, then click **Retry** on an `advance` or `deadline` job.

A failed `step` job has already failed its run, so it has no **Retry** button: click **Open the Run** and resume the run from there instead.

## Behind a CDN

Huxley can sit behind Cloudflare, Azure Front Door, or a similar CDN or WAF, in front of Caddy (Compose) or your ingress (Kubernetes). Work through these five steps.

### 1. Lock the origin to the CDN

Only the CDN should be able to reach Huxley. Otherwise anyone can go around it, and around its WAF, and claim any client address.

- **Cloudflare:** run Cloudflare Tunnel, or turn on Authenticated Origin Pulls and allow only Cloudflare's IP ranges.
- **Azure Front Door:** use Private Link to the origin, or allow only the `AzureFrontDoor.Backend` service tag and check that the `X-Azure-FDID` header carries your Front Door's ID.

### 2. Tell Huxley where the client's address is

Sign-in rate limits and the audit log record the client's address. Behind a CDN, the nearest proxy reports the CDN's edge server, so set one of these:

- **The CDN's header (simplest).** Set `HUXLEY_HTTP__CLIENT_IP_HEADER` to `CF-Connecting-IP` (Cloudflare), `X-Azure-ClientIP` (Front Door) or `True-Client-IP` (Akamai and others). This works whatever your proxy does with `X-Forwarded-For`.
  - **Compose:** `HUXLEY_CLIENT_IP_HEADER` in `.env`. The web app and portal use the same header.
  - **Helm:** `clientIp.header`.
- **Hop counting.** Set `HUXLEY_HTTP__PROXY_HOPS=2`, so the client is two entries from the right of `X-Forwarded-For` (the CDN edge, then your proxy). In Helm, set `clientIp.proxyHops`. This only works if your proxy appends to the `X-Forwarded-For` it receives rather than replacing it: Caddy needs `trusted_proxies`, and ingress-nginx needs `use-forwarded-headers`.

Either way, `HUXLEY_HTTP__TRUST_FORWARDED_FOR` must be on (it is in Compose and Helm). Both rely on step 1: a header is only as trustworthy as the path it came through.

### 3. Don't cache what's dynamic

Bypass the cache for `/api/*`, `/hooks/*`, `/scim/*`, `/mcp*`, `/callbacks/*`, `/oauth/*` and `/.well-known/oauth-*`, and for every page of the staff app and portal: they're per user. Static files under `/_app/immutable/` can be cached for as long as you like, since their names change with every build.

### 4. Mind the timeouts

| CDN | Origin response timeout |
|---|---|
| Cloudflare | 100 seconds (Enterprise: configurable) |
| Azure Front Door | 60 seconds by default, up to 240 |

Live updates (server-sent events) send a keep-alive every 15 seconds, so they stay open. **Synchronous webhooks** (`response: sync`) can wait up to 5 minutes for a run. Behind a CDN, keep their `timeout` under its limit, or use `async`.

Uploads go up to `storage.max_upload_mb` (25 MB by default), within both CDNs' limits. To check them for malware, see [Malware scanning](attachment-scanning.md).

### 5. Let the WAF through where it must

Managed WAF rules sometimes block legitimate traffic. Add exceptions as needed:

- `/hooks/*`: webhook payloads from other systems, often JSON with HTML or SQL-looking text.
- `/scim/*`: your identity provider.
- `/mcp`: AI clients.
- `/api/v1/integrations` imports: OpenAPI documents.

Don't put the WAF's bot challenges on these paths: the callers are machines.

The script runner gateway (port 8443) and the agent gateway (port 8444) use mutual TLS. Never route them through the CDN. The same goes for anything between agents and the agent gateway: an [agent relay](agents.md#devices-without-internet-access-relays) or an HTTP proxy must pass the connection through with `CONNECT`, never end TLS itself.

## Rate limits

Huxley limits these requests each minute. The counters live in PostgreSQL, so every API replica enforces the same limit.

| What | Limit | Counted per |
|---|---|---|
| Sign-in attempts | 20 (`HUXLEY_HTTP__LOGIN_ATTEMPTS_PER_MINUTE`) | Client address |
| Public form submissions | 30 | Client address |
| OAuth registration, token and revocation requests | 30 | Client address |
| Integration event callbacks | 600 | Connection |

Accounts are also locked for a while after repeated failed sign-ins, whatever the address (see `HUXLEY_AUTH__LOCKOUT_*` in [Configuration](configuration.md#web-addresses-proxies-and-sessions)).

## Protecting secrets

Huxley encrypts the secrets it stores (connection credentials, MFA secrets, vault entries, AI keys, single sign-on client secrets, the email password or client secret) with per-organization **data keys**. The data keys are themselves encrypted ("wrapped") by a **key-encryption key** (KEK).

::: warning
Back the KEK up, apart from the database backups. Without it, encrypted data can't be recovered, ever. See [Backup and restore](backup.md).
:::

### Choose where the KEK lives

| Where | Settings | Notes |
|---|---|---|
| **Configuration** | `HUXLEY_CRYPTO__KEK` (or `_FILE`): 32 random bytes, base64. Make one with `huxley admin generate-kek`. | The simplest, and what Compose and Helm use. Keep it in your secret store. |
| **HashiCorp Vault or OpenBao** | `HUXLEY_CRYPTO__VAULT__ADDRESS`, plus a token, AppRole or Kubernetes sign-in | Transit with an `aes256-gcm96` key. Runs anywhere, including on-premises. |
| **Azure Key Vault** | `HUXLEY_CRYPTO__AZURE_KEY_VAULT__VAULT_URL` | An RSA key. Signs in like the Azure SDK. |
| **AWS KMS** | `HUXLEY_CRYPTO__AWS_KMS__KEY_ID` | A symmetric KMS key. Credentials from the AWS default chain. |

With a key service, the KEK never leaves it: Huxley asks it to wrap and unwrap data keys. Each wrap is tied to its data key and organization, so a wrapped key copied to another row is refused. Huxley checks at startup that it can wrap and unwrap with the key, and unwraps each organization's data key once per process, so the key service isn't on the request path.

Every setting for each option is in [Configuration](configuration.md).

### Use Vault or OpenBao

1. Make a Transit key for Huxley:

   ```sh
   bao secrets enable transit
   bao write -f transit/keys/huxley        # aes256-gcm96
   ```

2. Give Huxley a policy with `update` on `transit/encrypt/huxley` and `transit/decrypt/huxley`.
3. Set `HUXLEY_CRYPTO__VAULT__ADDRESS` and one way to sign in:
   - a periodic token: `HUXLEY_CRYPTO__VAULT__TOKEN`;
   - AppRole: `HUXLEY_CRYPTO__VAULT__APPROLE__ROLE_ID` and `HUXLEY_CRYPTO__VAULT__APPROLE__SECRET_ID`;
   - Kubernetes: `HUXLEY_CRYPTO__VAULT__KUBERNETES__ROLE`.
4. Optionally, set `HUXLEY_CRYPTO__VAULT__MOUNT` (default `transit`), `__KEY` (default `huxley`) and `__NAMESPACE`. For a privately issued server certificate, set `HUXLEY_CRYPTO__VAULT__CA_CERT_FILE` to the path of its CA's PEM file.

After rotating the key inside Vault, `huxley admin rewrap-keys --all` moves data keys to its newest version, so older versions can be retired with `min_decryption_version`.

### Use Azure Key Vault

1. Make an RSA key (3072 or 4096 bits) in a Key Vault or Managed HSM.
2. Give Huxley's identity the **Key Vault Crypto User** role on it.
3. Set `HUXLEY_CRYPTO__AZURE_KEY_VAULT__VAULT_URL`, for example `https://contoso.vault.azure.net`, and `__KEY` if the key isn't named `huxley`.

Huxley signs in with:

- managed identity by default (Container Apps, App Service or a VM); for a user-assigned identity, set `__AUTH__CLIENT_ID`;
- workload identity on AKS, when `AZURE_FEDERATED_TOKEN_FILE` is set;
- or an app registration's secret: `__AUTH__TENANT_ID`, `__AUTH__CLIENT_ID` and `__AUTH__CLIENT_SECRET`.

Rotate the key in Key Vault whenever you like. Each wrapped data key remembers its key version, and `huxley admin rewrap-keys --all` moves them all to the newest one.

### Use AWS KMS

1. Make a symmetric KMS key and turn on automatic key rotation. Old wraps keep decrypting after a rotation.
2. Allow Huxley's role `kms:Encrypt` and `kms:Decrypt` on the key. Every request carries the encryption context `huxley=data-key`, so you can require it in the key policy (`kms:EncryptionContext:huxley`), and CloudTrail shows it.
3. Set `HUXLEY_CRYPTO__AWS_KMS__KEY_ID` (the key ID, ARN or `alias/…`) and, unless it's an ARN, `__REGION` (or `AWS_REGION`).

Credentials come from the AWS default chain (ECS task role, EKS Pod Identity or IRSA, EC2 instance role). Outside AWS, set `__ACCESS_KEY_ID` and `__SECRET_ACCESS_KEY`.

### Rotate the key-encryption key

For a KEK in configuration (`HUXLEY_CRYPTO__KEK`):

1. Make a new KEK:

   ```sh
   huxley admin generate-kek
   ```

2. Set the new one as `HUXLEY_CRYPTO__KEK`, put the old one in `HUXLEY_CRYPTO__RETIRED_KEKS` (a list, for example `'["old-key"]'`), and restart every Huxley process.
3. Re-wrap the data keys:

   ```sh
   huxley admin rewrap-keys
   ```

   It re-wraps every data key with the new KEK and tells you which KEKs are no longer needed. The secrets themselves aren't re-encrypted.
4. Remove the retired KEK from the configuration, and replace your backup of the KEK with the new one.

With Compose, the KEK is the file `secrets/kek`. Write the new key there, and pass the retired one in a `docker-compose.override.yml` as `HUXLEY_CRYPTO__RETIRED_KEKS` for the `huxley` and `migrate` services (and `agent-gateway`, if you run it).

### Move the KEK to a key service

To move between any two places, for example from a configured KEK to AWS KMS:

1. Configure both the old KEK and the new one, and set `HUXLEY_CRYPTO__ACTIVE` to the new one (`local`, `vault`, `azure_key_vault` or `aws_kms`). Restart.
2. Run `huxley admin rewrap-keys`. It re-wraps every data key with the active KEK.
3. Remove the old KEK and `HUXLEY_CRYPTO__ACTIVE`.

The server refuses to start if any data key was wrapped by a KEK it doesn't have, so a missed step shows up straight away rather than as unreadable secrets.

## Command-line reference

`huxley admin` runs administrative tasks against the configured database. Every subcommand has `--help`.

| Command | What it does | See |
|---|---|---|
| `bootstrap` | Sets up a new instance: the root organization and the first owner | [Bootstrap options](installation.md#bootstrap-options) |
| `create-user` | Creates a local user; `--owner` also grants the Owner role | [If every owner is locked out](installation.md#if-every-owner-is-locked-out) |
| `email show`, `smtp`, `graph`, `test` | Shows, sets or tests outgoing email | [Email](#email) |
| `verify-audit` | Checks the audit log's hash chain | [Verify the audit log](#verify-the-audit-log) |
| `generate-kek` | Prints a new random KEK. Needs no database or configuration. | [Rotate the key-encryption key](#rotate-the-key-encryption-key) |
| `rewrap-keys` | Re-wraps data keys under the active KEK; `--all` includes keys already under it | [Protecting secrets](#protecting-secrets) |
| `prepare-restore` | Creates Huxley's database roles before restoring a backup | [Backup and restore](backup.md) |
| `verify-restore` | Checks a restored instance end to end; `--sample N` checks N files of each kind | [Backup and restore](backup.md) |
| `runner-ca` | Lists the script runner CAs; `--pem` prints the trusted ones | [Scripts and runners](runners.md) |
| `rotate-runner-ca` | Makes a new runner CA now; `--retire-previous` stops trusting the old ones at once | [Scripts and runners](runners.md) |
| `agent-gateway-login` | Creates or resets the agent gateway's database login | [The Huxley Agent](agents.md) |

The other top-level commands are `huxley serve` (run the server roles), `huxley migrate` (apply migrations, then exit), `huxley openapi` (print the API's OpenAPI document), `huxley healthcheck`, `huxley agent-gateway` and `huxley runner`. Tools for people building automations (`huxley pack`, `huxley workflows`, `huxley sync`, `huxley mcp`) are covered in the Automation guides. The full API is described in the [API reference](https://docs.usehuxley.io/api/reference/).
