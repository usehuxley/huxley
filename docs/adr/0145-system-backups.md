# ADR-145: Built-in system backups: encrypted with age, uploaded to a storage integration

- **Status:** Accepted
- **Date:** 2026-12-24

## Context

The product owner asked (sc-311) for a setting that backs Huxley up on a schedule, encrypted, to an S3 bucket or an Azure blob container.

Until now backups were the operator's job ([Backup and restore](../backup.md)): `pg_dump` of the database, a copy of file storage, and the key-encryption key kept apart. That still works, but many MSPs run Huxley from the Compose stack or a marketplace image and never set it up. A backup the application makes itself can be turned on from the UI, watched, and alerted on.

Constraints:

- **The server image is distroless** (`gcr.io/distroless/cc-debian13`): no `pg_dump`, no shell. Bundling `pg_dump` means copying it and its libraries (libpq, OpenSSL, LDAP, GSSAPI, compression) into the image, and keeping its major version at or above every PostgreSQL an operator might run (16 to 18 today). The Helm chart and cloud templates use the same image.
- **Backups leave the instance** for a bucket someone else runs. They must be encrypted before they leave, and a backup must be restorable when the instance (and its key-encryption key service, and its database) are gone.
- **Size.** Databases of several gigabytes and file stores larger than that must not be held in memory or written to a local disk (containers often have a read-only root and little scratch space).
- Buckets and their credentials are already integrations (ADR-142), with SigV4, Shared Key, SAS and Entra ID, through the engine's egress policy.

## Decision

### What's backed up

One file per backup, `<prefix>huxley-backup-<UTC time>.tar.gz.age`: a **tar archive, gzipped, encrypted with age**. Decrypted (`age -d -i key.txt … | tar tz`) it holds:

| Entry | What |
|---|---|
| `huxley-backup.json` | The manifest: format version, Huxley and PostgreSQL versions, when, the migrations applied, every table and its columns, the partitions the database made at runtime (months of runs) with their bounds, each sequence's position, and whether files follow |
| `db/<schema>.<table>/<part>.copy` | Each table's rows in PostgreSQL's `COPY` text format, in parts of about 32 MiB |
| `files/<key>` | Every object in file storage (`storage.url`): attachments, receipts, inbound email, spilled workflow payloads, signed documents |
| `end.json` | Counts of tables, rows, files and bytes: a restore that doesn't reach it fails |

- **The database is read from one snapshot**: a `REPEATABLE READ, READ ONLY` transaction on the owner's connection (`direct_url` when the pool is behind PgBouncer), so every table is from the same moment and RLS doesn't hide rows. Tables in `public` and `datasets` are read (`_sqlx_migrations` is described by the manifest instead); partitioned tables are read through their parent; generated columns are left out (they're computed again).
- **Rows, not DDL.** Huxley's migrations define its schema, so the backup doesn't carry it: a restore migrates to the backup's migration and loads the rows. What the database creates at runtime is the exception, and the manifest carries it: dataset tables (rebuilt from the `datasets` rows by `huxley_dataset_apply`, ADR-029) and run partitions (recreated from their bounds). A table in the backup that doesn't exist after that fails the restore.
- **Files are read after the snapshot**, so every file the database refers to is in the backup (extras are harmless), as `docs/backup.md` already advised. **Include Stored Files** can be turned off when file storage is a bucket with its own versioning or replication.
- **Not included**, as before: the **key-encryption key** (`crypto.kek` or the key service), configuration and secrets (`huxley.toml`, the environment), PostgreSQL roles' passwords and logins outside the database (the datasets console and agent gateway logins), and the backups' own private keys. Without the key-encryption key, connection credentials, vault entries and other sealed fields restore but can't be read.

### Why not `pg_dump`

We considered three ways to get the database out:

1. **Bundle `pg_dump`** in the image. Standard and complete, but it changes the image's base, adds C libraries and their CVEs to every deployment, has to be at least the server's major version, and still needs a way to restore without a shell in the image.
2. **Leave the database to the operator** and back up only files. Doesn't answer the story.
3. **A logical export in Huxley**, as above. It only has to cover Huxley's own schema, which the migrations already describe; it needs nothing in the image; the archive streams; and `huxley backup restore` loads it with the same binary.

We chose 3. It's not a general PostgreSQL backup: no point-in-time recovery, no objects created by hand outside Huxley's schemas (they're reported, not copied). For those, managed PostgreSQL backups or `pg_dump` (still documented) remain the tools; built-in backups are the off-site, encrypted copy any instance can have from the UI.

### Encryption

- **age** (the `age` crate, MIT or Apache-2.0), to **public keys the owners paste**: `age1pq1…` (ML-KEM-768 with X25519, age 1.3's post-quantum recipients; the default `huxley backup keygen` makes, in line with ADR-120) or classic `age1…` X25519 keys for older tools. Several keys may be given (two people, or a primary and a break-glass key in a safe); any one restores. age won't mix post-quantum and classic keys in one file, so the settings refuse that.
- The **private key never reaches Huxley**: it's made offline with `huxley backup keygen` or `age-keygen -pq`, and needed only to restore. A pasted private key is refused with a message saying so. The instance's own data keys aren't used: a backup has to be readable when the instance and its key service are gone.
- age's payload is ChaCha20-Poly1305 in 64 KiB chunks (STREAM), so it's encrypted as it's written, a cut-off or altered file fails to decrypt, and the format is readable by `age`, `rage` and other implementations without Huxley.

### Upload and retention

- The destination is a **storage integration of the root organization and one of its own connections** (ADR-142), a bucket (default: the integration's) and a key prefix.
- The archive is made on a blocking thread (tar, gzip level 3, age) and its output uploaded as it comes: **S3 multipart uploads** in 32 MiB parts (up to 320 GiB; aborted on failure) or **Azure block blobs** (Put Block, Put Block List; uncommitted blocks expire on their own). Each request goes through the egress client and policy and is retried on network errors, 429 and 5xx. Smaller backups go in one request.
- An archive that fails sends its error to the upload, which stops without completing, so a partial file never looks like a backup.
- **Retention** after each successful backup: keep the newest **Keep Backups** (default 14), and with **Delete After (Days)**, none older; the newest is never deleted. Only files named `huxley-backup-<time>.tar.gz.age` directly under the prefix are considered.

### Schedule, runs and alerts

- **Settings → Backups** (`/settings/backups`, under Security) has the destination, public keys, files on or off, the schedule (Daily or Weekly at a time, or a five-field cron, in a time zone; default 02:00 UTC daily), retention, **Back Up Now**, the status and the history. It needs the new instance permission **`platform:backup:manage`**. Changes are audited (`backup.settings_changed`, with the public keys, not secret).
- `system_backups` records each backup (`queued`, `running`, `succeeded`, `failed`, with size, counts, the object key and the error). A partial unique index allows one queued or running backup at a time; Back Up Now while one is active answers 409.
- **The scheduler role runs them.** Every 20 seconds a scheduler process queues the scheduled backup when due (a missed time backs up once, then the schedule continues), claims the oldest queued one (`FOR UPDATE SKIP LOCKED`), and runs it with a heartbeat every 30 seconds. A running backup whose heartbeat is older than three minutes is marked failed (`interrupted`) by any scheduler.
- **When a backup fails**, the people holding `platform:backup:manage` get a notification (`system.backup_failed`, in the app and by email), the audit log gets `backup.failed`, and the event `backup.failed` (on the root organization) can start a workflow. Success is audited as `backup.succeeded` with the event `backup.succeeded`.
- **Metrics** for monitoring outside Huxley: `huxley.backup.last_success` (Unix time) and `huxley.backup.failures` (failures since the last success), reported while backups are on, with alert rules `HuxleyBackupFailing` and `HuxleyBackupStale` (no success for two days).

### Restore

`huxley backup restore <file | - | s3://… | az://…> --identity key.txt`, with Huxley's configuration pointing at the target database and file storage:

1. Decrypts and reads the archive as it downloads.
2. Checks the binary has every migration the backup had (restore with the same Huxley or a newer one), and that the database is empty (or, with `--replace`, not past the backup's migration).
3. Migrates to the backup's migration, then in **one transaction**: recreates the partitions, drops the foreign keys, turns user triggers off (so the audit chain, `updated_at` and other triggers don't rewrite restored rows), empties the tables, loads each with `COPY … FROM STDIN`, builds the dataset tables and loads them, sets the sequences, adds the foreign keys back (checking every row), turns triggers on, and **commits only once `end.json` has been read** and its counts match.
4. Writes the files to file storage as they come (unless `--no-files`).
5. Then `huxley migrate` (when the binary is newer) and `huxley admin verify-restore`, as for any restore.

A restore needs the same key-encryption key as the instance that made the backup. `huxley backup now` makes a backup from the command line with the saved settings.

## Consequences

- Any instance can have encrypted off-site backups from the UI, watched by notifications, audit, events and metrics, without changing the image.
- The export knows only Huxley's schemas. A new kind of runtime DDL (beyond dataset tables and run partitions) needs adding to the manifest; the restore fails loudly if it meets a table it can't place, and CI restores a filled database and compares every table.
- Restores need the Huxley CLI (or `age` and `tar` to look inside, and `psql \copy` by hand in an emergency). The format is versioned (`format: 1`).
- The archive is a full backup each time: no incrementals. Large file stores are better left to bucket versioning, with Include Stored Files off.
- Follow-ups: restoring from Settings into a new instance; a "test restore" that downloads and decrypts the newest backup on a schedule; incremental file backups; more than one destination.

## Amendment (sc-328): more than one destination, incremental files

- **Destinations** move to `system_backup_destinations` (up to five; the old single destination became the first). The archive is written once; [`upload::tee`] copies its encrypted output to one upload per destination, all at once, so a slow destination slows the backup but nothing is written twice. An upload that fails stops taking the stream and the others go on. Each upload's outcome is a row of `system_backup_uploads`. The backup **succeeds only if every destination got it**; otherwise it's `failed` (with the usual notification, audit and event) even though some destinations have it. Retention runs per destination after its upload.
- **Incremental files**, with **periodic fulls** rather than a chain of diffs against diffs: every `full_every`th backup (default 7, 1 = always) has every stored file; the ones between have only files whose size, last-modified time or entity tag changed since the backup before. The database is whole in every backup. Archives are **format 2**: the manifest carries the backup's `name` and `kind`, and after the files comes an index (`index/<n>.jsonl`) of **every** stored file with the backup (by file name, the same in every destination) holding its bytes. Restoring the newest backup reads its own files, then each earlier backup its index names (newest first), taking only the wanted files, back to the full one; the database commits only after the whole chain has been read, so a missing link restores nothing. Format 1 archives still restore.
- **What the next backup compares with** is `system_backup_files`, the index of the last backup that reached every destination, so every destination has each backup an index points into. It's emptied (the next backup is full) when the destinations, the public keys or Include Stored Files change, and by a restore.
- **Retention keeps chains**: a kept incremental keeps the backups before it back to its full one. With Keep Backups 14 and a full every 7th, a few more than 14 may stay.
- Huxley can't read its own backups (it has no private key), which is why the index is kept in the database rather than read back from the last archive.

## Amendment (sc-328): test restores

- **What's tested**: the newest backup encrypted to the test key (below), downloaded from the first current destination that has it, restored with the same code as `huxley backup restore` into a scratch database, files read and checked but not stored, an incremental backup's earlier backups read from the same folder. Then the scratch database is dropped, whatever happened. Runs are kept in `system_backup_tests`, one at a time (claimed by the same scheduler loop, after any queued backup), on `test_schedule` or Test Restore Now.
- **Never the live database**: the scratch database is created by the test, named `huxley_restore_test_<32 hex>`; the name is checked against `current_database()` before creating it and again after connecting, the restore runs without `replace` (so it refuses a database with Huxley's tables), and drop refuses any other name. It needs `CREATEDB` for the owner role.
- **The key**: Huxley has no private key for the owners' recipients, by design. Rather than ask owners to give it one, Huxley makes an age key pair of the owners' kind while test restores are on, seals the private half with the root organization's data key (ADR-018, bound to `system_backup_test_identity`), and adds the public half to each backup's recipients (`system_backups.test_key` marks the ones). Anyone who can unseal it already has the live database and the KEK, so it gives nobody more than they had, but it does mean a stolen database plus KEK also opens the backups. Turning test restores off forgets the key. Considered: storing an owner's private key (worse: it opens every backup, also off the instance), or decrypt-only checks without a key (impossible with age).
- **Alerts** reuse the backup paths: notification kind `system.backup_failed` ("A backup test restore failed"), audit `backup.test_failed` / `backup.test_succeeded`, events of the same names.

## Amendment (sc-328): including the encryption keys

- **Off by default**, a setting (`include_keys`) audited on its own when it changes (`backup.keys_inclusion_changed`) as well as in `backup.settings_changed`.
- **What's included is the data keys, not the KEK**: every `data_keys` row's key, unwrapped (`Crypto::export_keys`), as JSON in an entry `keys.age`, age-encrypted (the same `age` recipients, no new crypto) to the owners' public keys only. The test-restore key can open the archive but not this entry. Including the KEK itself wouldn't work for KEKs in Vault, Azure Key Vault or AWS KMS, which never leave the service; the data keys work whatever holds the KEK.
- **Restoring** with an owner's private key opens the entry and re-wraps each data key with the restoring instance's active KEK (`Crypto::adopt_keys`), in the restore's own transaction, so a failure leaves nothing. A restore without a configured KEK, or a test restore, leaves them as they were.
- **Gap** (closed by sc-428, below): the keys were read just before the database snapshot, so a data key made between the two (a new provider organization at that moment) wasn't in the backup; the restore reports how many restored data keys it had no key for.
- The trade-off, in the UI and docs: whoever holds one of the private keys can read every secret in the backups with nothing else.

## Amendment (sc-328): restoring from the setup wizard

- **Only in the wizard, never in Settings** (the user's decision): an instance in use is restored with `huxley backup restore`. The wizard's step after the passkey and account steps offers **Start New** or **Restore From Backup**.
- **The guard is setup's own**: the root owner, signed in with the one-time bootstrap password, with a passkey (the `Authed` extractor refuses sessions without one, ADR-124), their own password (`account_done_at`), and setup not complete (`instance_setup.completed_at`). A second check refuses to empty a database whose setup is complete. It also needs the backup's private key. Reaching the wizard first isn't enough.
- **Order**: a dry run into a scratch database (the test-restore path), then `DROP SCHEMA public, datasets CASCADE` and make `public` again, then the ordinary restore with the backup's keys adopted, then migrate to this version. It runs in the API process, in the background; `GET /setup/restore` shows the lines (owner only); `GET /setup/restore/state` (public) shows only whether it's running, since the session that started it is gone with the old database. Audited in the restored database (`setup.restored_from_backup`).
- **Source**: an `s3://` or `az://` URL with the bucket's credentials from the form (the server's environment fills in what's empty). Local paths and `file:` URLs are refused, so the form can't read the server's files. This reads through object storage directly, not the engine's egress policy: the root owner during setup is the operator.
- **Needs** the owner's database connection in the API process (`AppState::owner_db`, lazy); without it the wizard points at the CLI.

## Amendment (sc-428): restarting after the wizard's restore, keys in the snapshot, CREATEDB

- **Every process restarts after the wizard's restore**, instead of recovering in place. A running process had read the new instance's database: its pooled connections cached statements (and type OIDs) for the tables that were dropped, and much was read once at startup: the key cache, settings, the mailers, the runner gateway's certificate, the built-in dashboards and packs. Finding and resetting all of that, in the API process and in worker and scheduler processes elsewhere (Helm runs them apart), would be fragile; starting again reads it all afresh. So after a successful restore the API waits a few seconds (the wizard polls every three) and sends `NOTIFY huxley_database_replaced`. Every `huxley serve` process, and `huxley agent-gateway`, LISTENs on it (one connection of the LISTEN pool, now six), shuts down gracefully and exits with status **75** (`EX_TEMPFAIL`), for its supervisor to start it again: Docker's `restart: unless-stopped` in the compose file, Kubernetes, or systemd's `Restart=on-failure`. Anyone connected can `NOTIFY`, so a process acts on it only when the tables really are new: the OID of `public.instance_setup` differs from the one it saw at startup, which only the database owner can bring about. The wizard waits for a server that knows of no restore (`/setup/restore/state` says `idle`), then goes to sign-in; after two minutes it says to start Huxley if nothing restarts it. The audit record of the restore is written on a new connection of its own.
- **The keys are read in the backup's snapshot**: `dump::export` seals them (`SealKeys`) in its `REPEATABLE READ` transaction, right after the first query takes the snapshot, so a backup's keys are exactly the data keys its rows have. A provider organization made while a backup runs is in neither, and is in the next backup.
- **`CREATEDB` is checked up front**: test restores and the wizard's dry run restore into a scratch database, which needs `CREATEDB` (or superuser) on the owner's login. `test_restore::check_can_create_databases` reads `pg_roles` for the current user, and its error names the login and the `ALTER ROLE … CREATEDB` to run. Saving backup settings with test restores on, **Test Restore Now** and the wizard's **Restore From Backup** refuse with it where the API process has the owner's connection, and every scratch database is checked before `CREATE DATABASE`, so a scheduled test restore's alert says the same. No separate scratch-database URL setting: the requirement is documented.

## Amendment (sc-436): a durable restart marker, systemd units

- **A process that misses the `NOTIFY` still restarts.** A NOTIFY reaches only sessions listening at that moment: a process whose LISTEN connection was down when the restore finished never heard it, and kept serving the replaced database's old state. Now the owner first writes a row to `database_replacements` (migration `20270301000740`): the OID of the new `public.instance_setup` and when (`backup::replace::mark_replaced`, called by `announce_replaced`). Each process notes the database's clock when its watch starts, and checks for a row naming the current `instance_setup` OID written after that: when a NOTIFY comes (now only a prompt to look), when its LISTEN connection is back after being lost (`PgListener::try_recv` returning `None`, with eager reconnect), and every 30 seconds besides (`REPLACED_CHECK_EVERY`; one indexed query). The two loops run side by side, so the timer never cancels a `recv`.
- **The guard is the row, not the OID alone.** Only the owner can write it (`huxley_app` has `SELECT` only; the agent gateway's role too), so a stray NOTIFY does nothing. Comparing OIDs alone would also have fired mid-restore, when a timer could see the remade, half-loaded tables and restart the API that is doing the restore. A row brought along in a backup names an `instance_setup` that's gone, so it doesn't count; a process started after the restore sees the row as older than itself and isn't sent round again, even one started mid-restore that already saw the new OID.
- **systemd units** in `deploy/systemd` for a plain host (docs/systemd.md): `huxley.service` (`huxley migrate`, then `huxley serve --roles all`), `huxley-frontend@.service` for the web app and the portal, and `huxley-agent-gateway.service`. `Restart=on-failure` with `RestartSec=5s` and a start limit of 10 in 5 minutes, so exit 75 restarts them and `systemctl stop` doesn't. Secrets arrive as `LoadCredential=` files (`%d/…` into the `*_FILE` settings). Hardening: a dedicated user, no capabilities, `ProtectSystem=strict` with only `StateDirectory=huxley` writable, `PrivateTmp`, `PrivateDevices`, `@system-service` syscall filter, and `MemoryDenyWriteExecute` for the Huxley binary (it starts no programs and has no JIT) but not for Node, whose JIT needs it.
