# Backup and restore

This page explains what to back up so you can rebuild a Huxley instance after a failure, how to restore it, and how to check the restore worked.

**Who this is for:** people running the Huxley server.

## What to back up

A Huxley instance is four things. Back up all of them, and keep the key apart from the data it protects.

| What | Where | Without it |
|---|---|---|
| **The database** | PostgreSQL | Everything is lost. |
| **File storage** | `storage.url`: a folder, or an S3 or Azure Blob bucket | Attachments, receipts, inbound emails and large workflow data are lost. Their records remain. |
| **The key-encryption key** | `crypto.kek` (Compose: `secrets/kek`), or your key service (Vault, Azure Key Vault, AWS KMS) | Connection credentials, vault entries and other encrypted fields **can't be decrypted, ever**. |
| **Configuration and secrets** | `huxley.toml`, the environment, `.env`, Kubernetes Secrets, Terraform variables | You rebuild them by hand. |

Keep the key-encryption key somewhere other than the database backups, for example a password manager or your key service's own backup. Someone who steals a backup shouldn't get the key with it, but losing the key loses the encrypted data.

## Back up Huxley

### The database

- **Managed PostgreSQL** (Azure Flexible Server, Amazon RDS, DigitalOcean): turn on its automated backups with point-in-time recovery. Keep them as long as your clients' contracts require.
- **Your own PostgreSQL:**
  1. Run a nightly logical dump:

     ```sh
     pg_dump -Fc -d huxley -f huxley-$(date +%F).dump
     ```

  2. For point-in-time recovery, add WAL archiving with a tool such as pgBackRest or WAL-G.
  3. Copy the backups off the host.

### File storage

Back up file storage **after** the database, so every file the database refers to is in it. Extra files are harmless.

- **Buckets:** turn on versioning, or replicate to another region or account.
- **A folder:** copy it alongside the database dump.

### With Docker Compose

Run this every night, for example from cron, in `deploy/compose`. It dumps the database and archives the `huxley-objects` volume, where Compose keeps files:

```sh
cd huxley/deploy/compose && mkdir -p backups
docker compose exec -T postgres pg_dump -U huxley -d huxley -Fc > backups/huxley-$(date +%F).dump
docker run --rm -v huxley_huxley-objects:/objects:ro -v "$PWD/backups:/backups" alpine \
  tar czf /backups/objects-$(date +%F).tar.gz -C /objects .
```

Then copy `backups/` off the host. The key is `secrets/kek`: store a copy somewhere else, once (and again if you rotate it).

### On Kubernetes and the cloud templates

The database and file storage are outside the cluster or managed by the cloud, so use their own backups (above). The key-encryption key is in the Secret named by `kek.existingSecret` (Helm), or in the cloud's key service. The DigitalOcean App Platform template's key is in `terraform output -raw kek`.

## Restore from a backup

Restore with **the same Huxley version** the backup came from, or a newer one, then migrate.

1. **Create an empty database.** Connect as a user with the same name as the original database owner (often `huxley`): the dump's default privileges name that user.

2. **Create Huxley's roles.** PostgreSQL roles belong to the server, not the database, so a dump doesn't carry them. Without them, every grant is lost and Huxley can't run. With Huxley's configuration pointing at the empty database:

   ```sh
   huxley admin prepare-restore
   ```

   It creates `huxley_app`, `huxley_datasets_reader` and `huxley_agent_gateway` if they're missing. The connecting user needs `CREATEROLE`.

3. **Restore the dump.** Use `--exit-on-error`, so anything that doesn't restore stops the restore instead of being skipped:

   ```sh
   pg_restore -d huxley --no-owner --exit-on-error huxley-2026-11-27.dump
   ```

   With point-in-time recovery, restore through your provider or tool instead. Its server keeps the roles, so skip step 2.

4. **Restore file storage** to the bucket or folder `storage.url` points at.

5. **Configure the same key-encryption key**, or point Huxley at the same key in your key service.

6. **Check the restore:**

   ```sh
   huxley admin verify-restore           # every file; add --sample 500 for a large instance
   ```

   It checks that:
   - the migrations match the binary (or tells you to run `huxley migrate`);
   - Huxley runs as its application role and sees the data;
   - every data key unwraps with the configured key;
   - the audit log's hash chain is intact;
   - file storage is writable;
   - every attachment, receipt, inbound email and stored workflow payload the database refers to is in storage.

   It exits non-zero if anything is wrong, and says what.

7. **Recreate logins that live outside the database,** such as the datasets SQL console's login (`datasets.console_url`) and the agent gateway's:

   ```sql
   CREATE ROLE huxley_console LOGIN PASSWORD '…';
   GRANT huxley_datasets_reader TO huxley_console;
   ```

   For the agent gateway, run `huxley admin agent-gateway-login` (Compose and Helm do this for you when they start the gateway).

8. **Start Huxley** and sign in.

### Restore a Docker Compose install

On a fresh host with the same `huxley` checkout, `.env` and `secrets/` (including the original `secrets/kek`), and the backups in `deploy/compose/backups`:

1. Start only PostgreSQL:

   ```sh
   cd huxley/deploy/compose
   docker compose up -d postgres
   ```

2. Create Huxley's roles. `--no-deps` matters: without it, Compose runs migrations first and the database is no longer empty.

   ```sh
   docker compose run --rm --no-deps huxley admin prepare-restore
   ```

3. Restore the dump (use your backup's date):

   ```sh
   docker compose exec -T postgres pg_restore -U huxley -d huxley --no-owner --exit-on-error \
     < backups/huxley-2026-11-27.dump
   ```

4. Restore the files:

   ```sh
   docker run --rm -v huxley_huxley-objects:/objects -v "$PWD/backups:/backups:ro" alpine \
     tar xzf /backups/objects-2026-11-27.tar.gz -C /objects
   ```

5. Check the restore, then start everything:

   ```sh
   docker compose run --rm --no-deps huxley admin verify-restore
   docker compose up -d
   ```

## Practise restoring

Restore into a scratch environment every quarter, run `huxley admin verify-restore`, and sign in. A backup that has never been restored isn't known to work. Huxley's own CI does this on every change: it dumps the database the end-to-end tests filled, restores it into a new database, and runs `verify-restore`.
