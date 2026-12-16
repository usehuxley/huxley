# Running Huxley

Notes for whoever runs a Huxley instance.

To back up an instance and restore it, see [Backup and restore](backup.md).

## Email

Huxley sends its own email (sign-in and portal links, invitations, password resets, notifications, and the `core.email` step) through an SMTP server or through Microsoft 365. Until it's set up, email is off and the features that need it are hidden.

Set it up in any of these places:

- **The setup wizard.** Its **Email** step comes after **Company**, and setup can't be finished without it.
- **Settings → Email**, later (`platform:email:manage`).
- **The command line**, for automated installs (see below).

The wizard and **Settings → Email** both have **Send a test email**, which tries the settings without saving them. Saved changes take effect at once in the server that saved them, and within 15 seconds in the others.

The password or client secret is encrypted in the database, like integration secrets (see [Protecting secrets](#protecting-secrets)). It's never shown again: leave it blank to keep the saved one.

Emails with links also need `HUXLEY_AUTH__PUBLIC_URL` (see [Configuration](configuration.md#web-addresses-proxies-and-sessions)).

**An SMTP server:** the host, port and security:

| Security | Usual port | |
|---|---|---|
| STARTTLS | 587 | The default |
| TLS | 465 | |
| None | 25 | Only for a relay on your own network |

Add a username and password if the server needs a login.

**Microsoft 365, through Microsoft Graph:** for tenants where SMTP sending (SMTP AUTH) is turned off.

1. In Entra ID, register an app, add a client secret, and grant it the **Mail.Send** application permission, with admin consent.
2. Enter the tenant ID (or a domain, e.g. `contoso.onmicrosoft.com`), the app's application (client) ID and the client secret's value.
3. Mail goes out as the mailbox of the From address, which must exist in the tenant (a shared mailbox works), and is kept in its Sent Items.

`Mail.Send` lets the app send as **any** mailbox in the tenant. To allow only Huxley's, limit the app with an Exchange Online [RBAC for Applications](https://learn.microsoft.com/en-us/exchange/permissions-exo/application-rbac) management scope (or the older application access policy).

For another Microsoft cloud, open **Another Microsoft cloud** and give its Graph URL (e.g. `https://graph.microsoft.us/v1.0`) and sign-in URL (e.g. `https://login.microsoftonline.us`).

**The From address:** e.g. `Huxley <huxley@example.com>`, required with either. Service desk replies are sent from their mailbox's address instead: see [Service desk](servicedesk.md). A Microsoft 365 mailbox can send its replies through its own Graph connection, without either of these.

**From the command line:** `huxley admin email` does the same, for scripted installs. Passwords and secrets are read from stdin, so they stay out of shell history and process lists. `smtp` and `graph` replace the saved settings: without `--password-stdin`, no password is kept.

```sh
# SMTP (--port defaults to 587, --security to starttls; or tls, none)
printf '%s\n' "$SMTP_PASSWORD" | huxley admin email smtp --host smtp.example.com \
  --username huxley@example.com --password-stdin --from 'Huxley <huxley@example.com>'

# Microsoft 365 (add --graph-url and --login-url for another cloud)
printf '%s\n' "$CLIENT_SECRET" | huxley admin email graph --tenant-id contoso.onmicrosoft.com \
  --client-id 00000000-0000-0000-0000-000000000000 --client-secret-stdin \
  --from 'Huxley <huxley@example.com>'

huxley admin email show             # the saved settings, without the secret
huxley admin email test --to you@example.com
```

Email used to be set with `HUXLEY_EMAIL__*` environment variables. They're no longer read (ADR-121), and the server logs a warning if any are still set. An instance that used them must set email up once under **Settings → Email**.

## Data retention

Some data grows without end, so a daily sweep removes what's older than its retention (ADR-085). Set the retentions in **Settings → Data Retention** (`platform:retention:manage`).

| What | Kept for (default) | Notes |
| --- | --- | --- |
| Finished workflow runs | 12 months | With their step details and any payloads stored in object storage. Runs still running or waiting are never removed. |
| Delivered domain events | 30 days | Events workflows haven't picked up yet stay. |
| Read notifications | 180 days | Unread ones stay. |
| AI call records | 365 days | Usage and cost history. |

The sweep runs in the scheduler role a few minutes after start, then daily. **Sweep Now** runs it straight away, and the page shows what the last sweep removed. Run partitions the sweep empties are dropped.

The **audit log** isn't swept. It's a hash chain (`huxley admin verify-audit` checks it), so export it to your SIEM or archive instead of deleting it.

## Platform status

**Settings → Platform Status** (`platform:modules:manage`) shows whether the web app can reach the API and the API its database, as `/readyz` reports it, with the API's version. For monitoring, probe `/healthz` (liveness) and `/readyz` (readiness) directly.

## Updates

Huxley checks for a new release a minute after the scheduler starts, then daily (ADR-126). It asks `updates.url`, GitHub's latest-release endpoint for `usehuxley/huxley` by default. The request sends only a User-Agent with the running version (`huxley/1.1.0`): no instance ID, address or usage.

**Settings → Updates** (`platform:email:manage`) shows the running version, the latest release with its release notes, when it last checked and the last error. **Check Now** checks straight away.

When a release is newer than the running version, every active owner is notified once for that version, in the app and by email (`system.update_available`; each owner can turn it off under their notification preferences). Several scheduler processes don't send it twice. Huxley never updates itself: see [Updating](installation.md#updating) (Compose) or [Upgrading](kubernetes.md#upgrading) (Helm).

To turn checks off, for example on an air-gapped install, set `HUXLEY_UPDATES__CHECK=false` (Compose: `HUXLEY_UPDATE_CHECK=false` in `.env`; Helm: `updates.check: false`). Then Huxley never calls out, and the page says checks are off.

## The audit log

Every change is recorded in the audit log, which is a hash chain. Each record carries the hash of the one before it, so an edit or a deletion breaks the chain. `huxley admin verify-audit` checks it.

Records are chained ("sealed") about a second after their change commits, by the scheduler role (ADR-086). The audit list and verification seal anything waiting first.

**Who reads it.** `audit:read` held at the root organization shows every record, instance-wide ones included (settings, roles, exports). Held at an organization, it shows that organization's records and, where it's inherited, those of the organizations below; records without an organization aren't included. The export (`GET /api/v1/audit/export`) follows the same rule. The built-in Read-only role has it, so a read-only user at a client sees that client's audit trail.

### Streaming it to a SIEM

Settings → Audit streaming sends audit records to your SIEM as they're sealed, in order. You need `platform:audit_streams:manage`. There are two kinds of stream:

- **Webhook:** NDJSON, one record per line, POSTed to your URL. A secret goes in the header you choose (`Authorization` by default). For syslog, Elastic, Microsoft Sentinel, Datadog and others, point a webhook at a forwarder such as [Vector](https://vector.dev) or [Fluent Bit](https://fluentbit.io).
- **Splunk HEC:** the collector's URL (for example `https://splunk.example.com:8088`) and an HEC token. Events arrive with sourcetype `huxley:audit`.

Each record is the same as in an export: the actor, action, organization, target, details, its sequence number, the previous record's hash, and its own hash. Your SIEM can check the chain independently.

A new stream sends what's recorded from then on, unless you tick the option to send the whole audit log. If the destination fails, the stream keeps its place, backs off (up to 10 minutes), and catches up when the destination is back. The settings page shows the error and how many records are waiting. Delivery is at least once, so deduplicate on `id` if your SIEM needs to.

Streams go out through the same egress policy as workflow steps. A destination on a private network has to be allowed with `engine.egress.private_hosts` or `allow_private`.

## Behind a CDN

Huxley can sit behind Cloudflare, Azure Front Door, or a similar CDN or WAF, in front of Caddy (Compose) or your ingress (Kubernetes). Five things need setting.

### 1. Lock the origin to the CDN

Only the CDN should be able to reach Huxley. Otherwise anyone can go around it, and around its WAF, and claim any client address.

- **Cloudflare:** run Cloudflare Tunnel, or turn on Authenticated Origin Pulls and allow only Cloudflare's IP ranges.
- **Azure Front Door:** use Private Link to the origin, or allow only the `AzureFrontDoor.Backend` service tag and check that the `X-Azure-FDID` header carries your Front Door's ID.

### 2. Tell Huxley where the client's address is

Sign-in rate limits and the audit log record the client's address. Behind a CDN, the nearest proxy reports the CDN's edge server, so set one of these:

- **The CDN's header (simplest):** `HUXLEY_HTTP__CLIENT_IP_HEADER` set to `CF-Connecting-IP` (Cloudflare), `X-Azure-ClientIP` (Front Door) or `True-Client-IP` (Akamai and others).
  - **Compose:** set `HUXLEY_CLIENT_IP_HEADER` in `.env`.
  - **Helm:** set `clientIp.header`.
  - This works whatever your proxy does with `X-Forwarded-For`.
- **Hop counting:** `HUXLEY_HTTP__PROXY_HOPS=2`, so the client is two entries from the right of `X-Forwarded-For` (CDN edge, then your proxy). In Helm, set `clientIp.proxyHops`. This only works if your proxy appends to the `X-Forwarded-For` it receives, rather than replacing it: Caddy needs `trusted_proxies`, and ingress-nginx needs `use-forwarded-headers`.

Either way, `HUXLEY_HTTP__TRUST_FORWARDED_FOR` must be on (it is in Compose and Helm). Both rely on step 1: a header is only as trustworthy as the path it came through.

### 3. Don't cache what's dynamic

Bypass the cache for `/api/*`, `/hooks/*`, `/scim/*`, `/mcp*`, `/callbacks/*`, `/oauth/*` and `/.well-known/oauth-*`, and for every page of the staff app and portal: they're per user. Static assets under `/_app/immutable/` can be cached for as long as you like, since their names change with every build.

### 4. Mind the timeouts

| | Origin response timeout |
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

The script runner gateway (port 8443, mutual TLS) is internal. Never route it through the CDN.

## Rate limits

Sign-in attempts (`HUXLEY_HTTP__LOGIN_ATTEMPTS_PER_MINUTE`, 20 by default), public form submissions and OAuth client requests are limited per client address each minute. The counters live in PostgreSQL, so every API replica enforces the same limit (ADR-090). Accounts are also locked after repeated failed sign-ins, whatever the address.

## Protecting secrets

Secrets Huxley stores (connection credentials, MFA secrets, vault entries, AI keys, SSO client secrets, the email password or client secret) are encrypted with per-organization data keys. The data keys are encrypted ("wrapped") by a **key-encryption key** (KEK) (ADR-018). The KEK can be one of:

| Where | Settings | Notes |
|---|---|---|
| **Configuration** | `HUXLEY_CRYPTO__KEK` (or `_FILE`): 32 random bytes, base64. Make one with `huxley admin generate-kek`. | The simplest. Keep it in your secret store, and back it up with the database. |
| **HashiCorp Vault / OpenBao** | `HUXLEY_CRYPTO__VAULT__ADDRESS`, `__MOUNT` (default `transit`), `__KEY` (default `huxley`), plus a token, AppRole or Kubernetes auth. | Transit with an `aes256-gcm96` key. Runs anywhere, including on-premises. |
| **Azure Key Vault** | `HUXLEY_CRYPTO__AZURE_KEY_VAULT__VAULT_URL`, `__KEY` (an RSA key), plus a client secret, workload identity or managed identity. | Signs in like the Azure SDK. |
| **AWS KMS** | `HUXLEY_CRYPTO__AWS_KMS__KEY_ID` (key id, ARN or `alias/…`), `__REGION` (or `AWS_REGION`). | A symmetric KMS key. Credentials come from the AWS default chain (ECS task role, EKS Pod Identity or IRSA, EC2 instance role), or `__ACCESS_KEY_ID` and `__SECRET_ACCESS_KEY` outside AWS. |

With a key service, the KEK never leaves it: Huxley asks it to wrap and unwrap data keys. Each wrap is tied to its data key and organization, so a wrapped key copied to another row is refused.

**What an AWS role needs:** `kms:Encrypt` and `kms:Decrypt` on the key. Every request carries the encryption context `huxley=data-key`, so you can require it in the key policy (`kms:EncryptionContext:huxley`), and CloudTrail shows it. Turn on automatic key rotation; old wraps keep decrypting.

### Vault and OpenBao

Make a Transit key for Huxley:

```sh
bao secrets enable transit
bao write -f transit/keys/huxley        # aes256-gcm96
# Huxley's policy: update on transit/encrypt/huxley and transit/decrypt/huxley.
```

Then set `HUXLEY_CRYPTO__VAULT__ADDRESS` and one way to sign in:

- a periodic token: `HUXLEY_CRYPTO__VAULT__TOKEN`;
- AppRole: `HUXLEY_CRYPTO__VAULT__APPROLE__ROLE_ID` and `HUXLEY_CRYPTO__VAULT__APPROLE__SECRET_ID`;
- Kubernetes: `HUXLEY_CRYPTO__VAULT__KUBERNETES__ROLE`.

Optionally, set `HUXLEY_CRYPTO__VAULT__MOUNT` (default `transit`), `__KEY` (default `huxley`), `__NAMESPACE`, and `__CA_CERT_FILE` for a private CA.

Huxley checks at startup that it can wrap and unwrap with the key. It unwraps each organization's data key once per process, so Vault isn't on the request path.

After rotating the key inside Vault, `huxley admin rewrap-keys --all` moves data keys to its newest version, so older versions can be retired with `min_decryption_version`.

### Azure Key Vault

Make an RSA key (3072 or 4096 bits) in a Key Vault or Managed HSM, and give Huxley's identity the *Key Vault Crypto User* role on it. Then set `HUXLEY_CRYPTO__AZURE_KEY_VAULT__VAULT_URL`, e.g. `https://contoso.vault.azure.net`, and `__KEY` if the key isn't named `huxley`.

Huxley signs in with:

- managed identity by default (Container Apps, App Service, or a VM); for a user-assigned identity, set `__AUTH__CLIENT_ID`;
- workload identity on AKS, when `AZURE_FEDERATED_TOKEN_FILE` is set;
- or an app registration's secret: `__AUTH__TENANT_ID`, `__AUTH__CLIENT_ID` and `__AUTH__CLIENT_SECRET`.

Rotate the key in Key Vault whenever you like. Each wrapped data key remembers its key version, and `huxley admin rewrap-keys --all` moves them all to the newest one.

### Changing where the KEK lives

1. Configure both the old KEK and the new one, and set `HUXLEY_CRYPTO__ACTIVE` to the new one (`local`, `vault`, `azure_key_vault` or `aws_kms`).
2. Run `huxley admin rewrap-keys`. It re-wraps every data key with the active KEK. The secrets themselves aren't re-encrypted.
3. Remove the old KEK.

### Rotating a configured KEK

1. Make a new KEK with `huxley admin generate-kek`.
2. Set it as `HUXLEY_CRYPTO__KEK`, with the old one in `HUXLEY_CRYPTO__RETIRED_KEKS`, and restart.
3. Run `huxley admin rewrap-keys`.
4. Remove the retired KEK.

The server refuses to start if any data key was wrapped by a KEK it doesn't have, so a missed step shows up straight away rather than as unreadable secrets.

