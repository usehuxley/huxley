# Backup and restore

This page explains what to back up so you can rebuild a Huxley instance after a failure, how to restore it, and how to check the restore worked. Huxley can make encrypted backups itself ([Built-in backups](#built-in-backups)); you can also back up the database and files with your own tools.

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

## Built-in backups

Huxley can back itself up on a schedule: the database and file storage, **encrypted on the server** to public keys you hold, then uploaded to one or more S3 (or S3-compatible) buckets or Azure blob containers. Restoring needs the matching private key, which Huxley never sees.

Built-in backups are a full, off-site copy any instance can have from the UI. They don't replace point-in-time recovery: with managed PostgreSQL, keep its automated backups on too.

### Set it up

1. **Make a key pair** on your own computer, not the server. With Huxley's CLI:

   ```sh
   huxley backup keygen --out huxley-backup-key.txt
   ```

   Or with [age](https://age-encryption.org) 1.3 or later: `age-keygen -pq -o huxley-backup-key.txt`. Both print the **public key** (`age1pq1…`). Keep the private key file offline (a password manager, a safe, a second copy somewhere else). If you lose it, the backups can't be read.

   For age tools older than 1.3, make a classic key with `huxley backup keygen --classic` (`age1…`). A list of keys must be all post-quantum or all classic.

2. **Add a storage integration** for each bucket, with a connection, to the root organization, if you haven't: **Integrations → Add Storage** (see [Integrations](integrations.md)). A bucket on your own network (MinIO, Azurite) needs `engine.egress.allow_private` or `private_hosts`, as for workflows.

   Give the connection's key only what backups need: write, read, list and delete under the folder. Better still, use a bucket of its own with versioning or object lock, so a stolen key can't erase old backups.

3. Go to **Settings → Backups** and fill in:
   - **Destinations**: up to five. For each, **Storage** and **Connection** (the integration and connection), **Bucket** (empty for the integration's default) and **Folder** (the key prefix, `huxley-backups/` unless you change it). **Add Destination** adds another, for example a bucket in a second region or with another provider. Every backup is made once and uploaded to all of them at the same time.
   - **Public Keys**: one a line. Any one of the matching private keys can restore, so you can add a second key kept somewhere else.
   - **Include Stored Files**: attachments, receipts, inbound email, signed documents and large workflow data. Turn it off when file storage is a bucket with its own versioning or replication.
   - **All Files Every**: how often a backup has every stored file (default every 7th backup). The backups between are **incremental**: they upload only the files that are new or changed since the backup before (the database is always backed up whole). Set it to 1 for every backup to have all files.
   - **Schedule**: **Daily** or **Weekly** at a time, or **Custom (Cron)**, in the **Time Zone** (default 02:00 UTC every day).
   - **Keep Backups**: how many to keep (default 14). **Delete After (Days)**: also delete backups older than this. The newest is always kept, and so is every backup a kept incremental one needs (the ones before it, back to the last one with all files), so you may see a few more than you asked for.
   - **Test Restores**: see [Test restores](#test-restores).
4. Tick **Back Up on Schedule**, click **Save**, then **Back Up Now** to check it works. The backup starts within a minute; **Status** and **History** show how it went.

You need the **`platform:backup:manage`** permission (owners have it).

### Test restores

A backup you've never restored is a hope, not a backup. With **Test Restore on a Schedule** on, Huxley checks the newest backup on the **Test Schedule** (cron, in the backups' time zone; default `0 4 * * 0`, Sundays at 04:00), or when you click **Test Restore Now**:

1. It downloads the newest backup from a destination that has it (and, for an incremental one, the earlier backups it needs).
2. It decrypts it and restores it into a **new scratch database** on the same PostgreSQL server, named `huxley_restore_test_…`: migrations, every table, every foreign key, and every stored file read and checked (files aren't written anywhere).
3. It drops the scratch database, whether the restore worked or not. It never restores into the live database: the scratch one is made new each time, and the restore refuses a database that already has Huxley's tables.

**Status** shows the last test restore. When one fails, the people with `platform:backup:manage` get the same notification as for a failed backup (**A backup test restore failed**), the audit log records `backup.test_failed` (`backup.test_succeeded` when it works), and the event `backup.test_failed` can start a workflow.

What it needs and what it changes:

- **A key Huxley can decrypt with.** Huxley never has your private keys, so when test restores are on it makes an age key pair of its own and adds the public key to every backup's recipients (the same kind as yours, post-quantum or classic). The private key is stored encrypted with this instance's key-encryption key. Whoever has both the database and that key could decrypt the backups, which is no more than they could read in the live database already. Turning test restores off forgets the key; backups made before can't be tested after that. The first backup after turning them on has all files, so the whole chain can be read.
- **Permission to create databases (required)**: the database login Huxley migrates with needs the `CREATEDB` privilege (and to create the extensions Huxley uses, as for the live database). Managed PostgreSQL's admin user has it. For a login of your own, run this as a superuser (or the admin user), with your login's name:

  ```sql
  ALTER ROLE huxley CREATEDB;
  ```

  Huxley checks it first: without it, **Save** with test restores on and **Test Restore Now** refuse with a message that names the login and that command, and a scheduled test restore fails and alerts with the same message.
- **Room**: the scratch database is as big as the live one while the test runs. Schedule it when the server is quiet.

### What's in a backup

One file per backup, `huxley-backups/huxley-backup-20261224T020000Z.tar.gz.age` (or `…Z-incremental.tar.gz.age` for an incremental one), the same file in every destination: a tar archive, gzipped, encrypted with age. With the private key you can look inside:

```sh
age -d -i huxley-backup-key.txt huxley-backup-20261224T020000Z.tar.gz.age | tar tz
```

| Included | Not included: keep these yourself |
|---|---|
| Every table, from one consistent snapshot | The **key-encryption key** (`crypto.kek`, `secrets/kek`, or your key service), unless you include the encryption keys |
| Dataset tables and their rows | `huxley.toml`, the environment, `.env`, Kubernetes Secrets |
| Stored files (unless turned off): all of them, or the changed ones and an index of where the rest are | PostgreSQL logins: the datasets console's and the agent gateway's |
| | The backups' private keys |

Without the key-encryption key, connection credentials, vault entries and other encrypted fields restore but can't be read, ever. Keep it apart from the backups, or include the encryption keys.

### Include the encryption keys (optional)

Huxley encrypts secrets with data keys, and the data keys with the key-encryption key (KEK). Normally a backup has the data keys only as the KEK wrapped them, so restoring needs the same KEK. With **Include Encryption Keys** on (off by default), each backup also carries every data key, encrypted a second time to your backup public keys (`keys.age` inside the archive). A restore with one of the private keys then re-wraps them with the restoring instance's own KEK, so the backup restores on an instance with a different KEK or key service, or after the old KEK is lost.

**The trade-off:** whoever holds one of the backups' private keys can read every secret in the backups (connection credentials, vault entries, everything encrypted), with nothing else. With the option off they would also need the KEK. Turn it on only if you keep the private keys as carefully as you would the KEK. Turning it on or off is audited (`backup.keys_inclusion_changed`). The keys aren't encrypted to the [test restore](#test-restores) key, so test restores never read them.

`huxley backup restore` adopts the keys when the backup has them and a KEK is configured; it prints how many it adopted. The keys are read in the same database snapshot as the rows, so a backup always has the key of every organization in it (a provider organization made while a backup runs is in the next one).

### When a backup fails

- People with `platform:backup:manage` get a notification, **A system backup failed**, in the app and by email, with the reason (also sent when a [test restore](#test-restores) fails).
- With more than one destination, one that fails (a bucket gone, a key revoked) doesn't stop the others: the backup is still uploaded to them, but it counts as failed, and **History** shows which destination failed. The next backup then has all files again, so every destination has a whole chain.
- The audit log records `backup.failed` (and `backup.succeeded`).
- The events `backup.failed` and `backup.succeeded` can start a workflow, for example to post to Teams or open a ticket.
- With metrics on, `huxley_backup_failures` and `huxley_backup_last_success_seconds` feed the alert rules `HuxleyBackupFailing` and `HuxleyBackupStale` (no successful backup for two days). See [Observability](observability.md).

A backup that was running when its server stopped is marked failed (**interrupted**) within a few minutes; the next scheduled one runs as usual.

### Restore a built-in backup

Use the same Huxley version the backup came from, or a newer one. On the machine you restore from, Huxley's configuration points at the **new, empty database** and the file storage to restore into, with the **same key-encryption key** (or any key-encryption key, if the backup [includes the encryption keys](#include-the-encryption-keys-optional)).

1. **New PostgreSQL server only:** create Huxley's roles with `huxley admin prepare-restore`.
2. **Restore** from the bucket (credentials from the usual environment variables: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, `AWS_ENDPOINT` for S3; `AZURE_STORAGE_ACCOUNT_NAME` and `AZURE_STORAGE_ACCOUNT_KEY` for Azure), or from a file you downloaded:

   ```sh
   huxley backup restore s3://acme-backups/huxley-backups/huxley-backup-20261224T020000Z.tar.gz.age \
     --identity huxley-backup-key.txt
   huxley backup restore ./huxley-backup-20261224T020000Z.tar.gz.age --identity huxley-backup-key.txt
   ```

   It migrates the database to the backup's version, loads every table in one transaction (checking every foreign key at the end), and writes the files. If anything fails, the rows are rolled back: fix the problem and run it again. `--no-files` restores only the database; `--replace` restores over a database that already has Huxley's tables (they're emptied first).

   **Incremental backups:** restore the newest one. Its index names the earlier backups holding the files it didn't upload, and the restore reads them from the same folder (or bucket prefix) as the one you named, back to the last backup with all files: keep them together if you download them. It can't follow them from standard input (`-`): restore from a file or a bucket, or pass `--no-files`. A missing earlier backup fails the restore before any rows are kept.
3. If this Huxley is newer than the backup, run `huxley migrate`.
4. **Check it** with `huxley admin verify-restore`, recreate logins that live outside the database (step 7 of [Restore from a backup](#restore-from-a-backup)), and start Huxley.

With Docker Compose, run the commands in the `huxley` service with `--no-deps` (so Compose doesn't migrate first), passing the key file in:

```sh
docker compose run --rm --no-deps -v "$PWD/huxley-backup-key.txt:/key.txt:ro" \
  -e AWS_ACCESS_KEY_ID -e AWS_SECRET_ACCESS_KEY -e AWS_REGION \
  huxley backup restore s3://acme-backups/huxley-backups/huxley-backup-20261224T020000Z.tar.gz.age \
  --identity /key.txt
```

`huxley backup now` makes a backup from the command line with the saved settings, and waits for it.

### Restore from the setup wizard

A new instance can become the one in a backup from its first-run wizard, without the command line. Restoring is never offered under Settings: on an instance in use, restore with `huxley backup restore`.

1. Install Huxley as usual, with an empty database, and run `huxley admin bootstrap` (see [Installation](installation.md)).
2. Sign in with the password it printed, add a passkey and choose your own password (the wizard's first two steps).
3. On **Start**, fill in **Restore From Backup**:
   - **Storage**: **S3 or S3-Compatible** or **Azure Blob Storage**.
   - **Backup URL**: the newest backup, such as `s3://acme-backups/huxley-backups/huxley-backup-20261224T020000Z.tar.gz.age`. For an incremental backup, the earlier ones are read from the same folder.
   - The bucket's credentials: **Access Key ID**, **Secret Access Key**, **Region** and **Endpoint** (empty for AWS), or the Azure **Account Name** and **Account Key**. Left empty, the server's own environment is used (an instance role, for example).
   - **Private Key**: the backup's `AGE-SECRET-KEY-…`. It's used for this restore only and isn't stored.
   - **Restore Stored Files** (on by default), and tick **Replace everything here with the backup**.
4. Click **Restore From Backup**. The page shows how it goes. Huxley first restores the backup into a scratch database to check it, so a wrong key, a missing earlier backup or a backup from a newer Huxley changes nothing. Then it empties this instance's database, restores the backup into it (adopting the backup's [encryption keys](#include-the-encryption-keys-optional) if it has them), and migrates it to this version.
5. When it's done, every Huxley server process stops and is started again, so each one reads the restored database afresh. A process that was briefly cut off from the database when the restore finished notices within 30 seconds. The page waits for it, then goes to sign-in. The account you made in step 2 is gone with the rest of the new instance: sign in with an account from the backup.

The processes exit with status 75 for their supervisor to start them again: the Docker Compose file's `restart: unless-stopped` and Kubernetes do; so do the [systemd units](systemd.md) (`Restart=on-failure`). If nothing restarts Huxley, the page says so after two minutes: start it yourself (every server process, and the agent gateway if you run one).

Who can do it: only the root owner of an instance whose setup isn't complete, which means whoever has the one-time password `huxley admin bootstrap` printed on the server, and has added a passkey and their own password. Reaching the wizard isn't enough. It also needs the backup's private key, which the server never has. Without the backup's encryption keys, this server needs the old instance's key-encryption key configured, as for `huxley backup restore`. The API server connects as the database owner for it (the login migrations use); if it can't, the wizard says to use the command line. That login needs `CREATEDB` for the check in a scratch database, as for [test restores](#test-restores); without it the wizard says so before anything changes.

If the restore fails after the check (rare: the bucket went away halfway, say), the database is left empty: restart Huxley, which migrates it, and run `huxley admin bootstrap` again.

## Back up Huxley yourself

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
