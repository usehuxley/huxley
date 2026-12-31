# On a plain host (systemd)

This page explains how to run Huxley on a Linux server without containers, with the systemd units in [`deploy/systemd`](https://github.com/usehuxley/huxley/tree/main/deploy/systemd). For most single-server installs the [Docker Compose install](installation.md#with-docker-compose) is simpler: it builds everything and puts Caddy in front for you.

**Who this is for:** people who run services with systemd and would rather not use Docker.

**Before you start:**

- A Linux host with systemd 250 or later (Debian 12, Ubuntu 22.04, RHEL 9 and newer).
- PostgreSQL 16 or later, on this host or elsewhere, with the `ltree`, `pgcrypto` and `pg_trgm` extensions available. Huxley's database user owns its schema and needs `CREATEROLE` (migrations create Huxley's own roles), plus `CREATEDB` for [test restores](backup.md#test-restores).
- The `huxley` binary, built from source (`cargo build --release -p huxley-server`, Rust 1.101 or later) until releases are published.
- Node.js 24 and pnpm, to build and run the staff web app and the client portal.
- A reverse proxy for TLS, such as Caddy or nginx, and DNS names for the staff app and the client portal. [`deploy/compose/Caddyfile`](https://github.com/usehuxley/huxley/blob/main/deploy/compose/Caddyfile) shows what goes where.

## What the units run

| Unit | What it runs |
|---|---|
| `huxley.service` | `huxley migrate`, then `huxley serve --roles all`: the API, workers and scheduler in one process, on port 8080 (see [Migrations](#migrations)) |
| `huxley-frontend@web.service` | The staff web app, a Node server |
| `huxley-frontend@portal.service` | The client portal, a Node server |
| `huxley-agent-gateway.service` | Optional: the gateway [Huxley Agents](agents.md) connect to, on port 8444 |

Each one restarts after a failure (`Restart=on-failure`, 5 seconds later, at most 10 times in 5 minutes). That includes the setup wizard's [Restore From Backup](backup.md#restore-from-the-setup-wizard): afterwards every Huxley process exits with status 75 to be started again. `systemctl stop` stops it for good.

## Install

1. Create the `huxley` user and the folders, with the [sysusers.d](https://www.freedesktop.org/software/systemd/man/latest/sysusers.d.html) and [tmpfiles.d](https://www.freedesktop.org/software/systemd/man/latest/tmpfiles.d.html) files in `deploy/systemd`:

   ```sh
   sudo install -Dm0644 deploy/systemd/huxley.sysusers.conf /etc/sysusers.d/huxley.conf
   sudo install -Dm0644 deploy/systemd/huxley.tmpfiles.conf /etc/tmpfiles.d/huxley.conf
   sudo systemd-sysusers
   sudo systemd-tmpfiles --create huxley.conf
   ```

   That makes a system user and group `huxley` (home `/var/lib/huxley`, no shell), `/etc/huxley` (only root reads it) and `/opt/huxley/web` and `/opt/huxley/portal` for the two apps. The units make `/var/lib/huxley` themselves, owned by `huxley`.

2. Install the binary:

   ```sh
   cargo build --release --locked -p huxley-server
   sudo install -m 0755 target/release/huxley /usr/local/bin/huxley
   ```

3. Put the secrets in files only root reads. systemd passes them to the service as [credentials](https://systemd.io/CREDENTIALS/), so the `huxley` user can't read them outside it:

   ```sh
   # The database URL, for the user that owns Huxley's schema.
   echo 'postgres://huxley:PASSWORD@127.0.0.1:5432/huxley' | sudo tee /etc/huxley/db_url >/dev/null
   # A new key-encryption key. Keep a copy somewhere safe.
   openssl rand -base64 32 | sudo tee /etc/huxley/kek >/dev/null
   sudo chmod 0600 /etc/huxley/db_url /etc/huxley/kek
   ```

   If the KEK lives in a key service (Vault, Azure Key Vault or AWS KMS), set that up in `huxley.env` instead and remove the `kek` lines from the unit with a drop-in (see [Protecting secrets](operations.md#protecting-secrets)).

4. Write the settings to `/etc/huxley/huxley.env`, one `HUXLEY_…=value` a line (see [Configuration](configuration.md)). At least:

   ```sh
   HUXLEY_AUTH__PUBLIC_URL=https://huxley.example.com
   HUXLEY_HTTP__PORTAL_PUBLIC_URL=https://support.example.com
   HUXLEY_HTTP__BIND=127.0.0.1:8080
   HUXLEY_HTTP__TRUST_FORWARDED_FOR=true
   HUXLEY_TELEMETRY__LOG_FORMAT=json
   ```

   Files go in `/var/lib/huxley/objects` unless you set `HUXLEY_STORAGE__URL` to a bucket.

5. Build the staff app and the portal, and install them:

   ```sh
   pnpm install --frozen-lockfile
   for app in web portal; do
     pnpm --filter "@usehuxley/$app" build
     sudo rm -rf /opt/huxley/$app/build
     sudo cp -r apps/$app/build /opt/huxley/$app/
     echo '{ "type": "module" }' | sudo tee /opt/huxley/$app/package.json >/dev/null
   done
   ```

   And their settings, `/etc/huxley/web.env`:

   ```sh
   PORT=3000
   HUXLEY_API_URL=http://127.0.0.1:8080
   ORIGIN=https://huxley.example.com
   BODY_SIZE_LIMIT=30M
   ADDRESS_HEADER=X-Forwarded-For
   XFF_DEPTH=1
   ```

   `/etc/huxley/portal.env` is the same with `PORT=3001` and `ORIGIN=https://support.example.com`. They listen on 127.0.0.1 only: point the reverse proxy at them.

6. Install the units and start them:

   ```sh
   sudo cp deploy/systemd/huxley.service deploy/systemd/huxley-frontend@.service /etc/systemd/system/
   sudo systemctl daemon-reload
   sudo systemctl enable --now huxley huxley-frontend@web huxley-frontend@portal
   ```

7. Create the first owner, then sign in and complete the [setup wizard](installation.md#complete-the-setup-wizard):

   ```sh
   sudo sh -c 'set -a; . /etc/huxley/huxley.env; HUXLEY_DATABASE__URL_FILE=/etc/huxley/db_url HUXLEY_CRYPTO__KEK_FILE=/etc/huxley/kek huxley admin bootstrap'
   ```

   Run other `huxley admin` commands the same way.

Logs go to the journal: `journalctl -u huxley -f`.

### The agent gateway

Only if you use [Huxley Agents](agents.md). Create the gateway's database login (see [Elsewhere](agents.md#elsewhere)), put its URL in `/etc/huxley/agent_gateway_db_url` (mode 0600), and its settings in `/etc/huxley/agent-gateway.env`, for example:

```sh
HUXLEY_AGENTS__GATEWAY__HOSTS=[agents.example.com]
HUXLEY_AGENTS__GATEWAY__UPDATES_DIR=/var/lib/huxley/agent-updates
```

Set `HUXLEY_AGENTS__ENABLED=true` in `huxley.env` too, then:

```sh
sudo cp deploy/systemd/huxley-agent-gateway.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now huxley-agent-gateway
```

Open TCP 8444 to the host. TLS ends at the gateway, so don't put it behind the reverse proxy.

## Migrations

`huxley.service` runs `huxley migrate` before the server each time it starts. It compares the database's applied migrations with the binary's and applies only the missing ones, so it only changes anything when a new binary brings new migrations, or the database is behind (a restored older backup, or the empty database a failed restore leaves). Otherwise it logs `database already up to date: no migrations to apply` and takes a few milliseconds: one connection and a few small queries. A restart, including the automatic one after [Restore From Backup](backup.md#restore-from-the-setup-wizard) (which has migrated already), costs nothing extra.

The server waits up to 30 minutes for migrations (`TimeoutStartSec`), since a large update can rewrite big tables. Each runs in a transaction: if one is stopped, it rolls back and runs again on the next start.

## Hardening

The units run as the unprivileged `huxley` user with no capabilities, a read-only view of the system (`ProtectSystem=strict`, `ProtectHome`), private `/tmp` and `/dev`, and a system call filter (`@system-service`). The Huxley units also set `MemoryDenyWriteExecute`; the Node units can't, because Node's JIT needs it. Huxley writes only to `/var/lib/huxley`.

To change a unit, add a drop-in with `sudo systemctl edit <unit>` instead of editing the file, so updates don't overwrite it. For example, files in a folder elsewhere:

```ini
[Service]
Environment=HUXLEY_STORAGE__URL=/srv/huxley-objects
ReadWritePaths=/srv/huxley-objects
```

If something you've turned on is refused (a log line with `Operation not permitted`), `systemd-analyze security huxley` lists what each setting does; relax the one in the way with a drop-in, and tell us in an issue.

## Updating

1. Back up first: see [Backup and restore](backup.md).
2. Build and install the new binary and the two apps as above (steps 2 and 5), and copy the unit files again in case they changed.
3. `sudo systemctl daemon-reload && sudo systemctl restart huxley huxley-frontend@web huxley-frontend@portal` (and `huxley-agent-gateway`). The new binary's migrations run before the new server starts.

## Testing the units

[`deploy/systemd/test-install.sh`](https://github.com/usehuxley/huxley/blob/main/deploy/systemd/test-install.sh) installs Huxley this way inside a throwaway Podman container that boots systemd, with PostgreSQL in the same container, and checks that the units come up as `huxley`, that `/healthz` and the apps answer, and that a restart applies no migrations. Nothing is installed on the machine you run it on:

```sh
cargo build -p huxley-server
pnpm --filter @usehuxley/web build && pnpm --filter @usehuxley/portal build
deploy/systemd/test-install.sh target/debug/huxley
```

With `NEXT_BIN=<a newer huxley>` it also swaps in that binary and checks that its new migrations are applied on restart. The script's header lists its other settings.
