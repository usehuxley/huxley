-- System backups (sc-328, ADR-145 amended): more than one destination,
-- and incremental file backups.

-- Where backups go: each is a storage integration and connection
-- (ADR-142) at the root organization, a bucket (none: the integration's
-- default) and a key prefix. Every backup is uploaded to each.
CREATE TABLE system_backup_destinations (
    id              uuid PRIMARY KEY,
    position        integer NOT NULL,
    integration_id  uuid NOT NULL REFERENCES integrations (id) ON DELETE CASCADE,
    connection_id   uuid NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    bucket          text,
    prefix          text NOT NULL DEFAULT 'huxley-backups/',
    created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX system_backup_destinations_place
    ON system_backup_destinations (integration_id, connection_id, coalesce(bucket, ''), prefix);

INSERT INTO system_backup_destinations (id, position, integration_id, connection_id, bucket, prefix)
SELECT gen_random_uuid(), 0, integration_id, connection_id, bucket, prefix
  FROM system_backup_settings
 WHERE integration_id IS NOT NULL AND connection_id IS NOT NULL;

ALTER TABLE system_backup_destinations ENABLE ROW LEVEL SECURITY;
CREATE POLICY system_backup_destinations_system ON system_backup_destinations FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');

ALTER TABLE system_backup_settings
    DROP COLUMN integration_id,
    DROP COLUMN connection_id,
    DROP COLUMN bucket,
    DROP COLUMN prefix,
    -- Every this many backups has all the files; those between have only
    -- the files that changed (1: every backup has them all).
    ADD COLUMN full_every integer NOT NULL DEFAULT 7 CHECK (full_every BETWEEN 1 AND 100);

ALTER TABLE system_backups
    -- `full`: every stored file is in it; `incremental`: only files changed
    -- since the backup before (the rest are in earlier ones, back to a full).
    ADD COLUMN kind text CHECK (kind IN ('full', 'incremental')),
    -- The file name, the same in every destination.
    ADD COLUMN file_name text,
    -- The files the backup refers to but doesn't hold.
    ADD COLUMN files_unchanged integer;

-- Each backup's upload to each destination.
CREATE TABLE system_backup_uploads (
    backup_id       uuid NOT NULL REFERENCES system_backups (id) ON DELETE CASCADE,
    destination_id  uuid NOT NULL,
    -- For people, kept when the destination goes: `Name · Connection`.
    destination     text NOT NULL,
    bucket          text,
    object_key      text,
    status          text NOT NULL CHECK (status IN ('succeeded', 'failed')),
    size_bytes      bigint,
    pruned          integer,
    error           text,
    finished_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (backup_id, destination_id)
);

ALTER TABLE system_backup_uploads ENABLE ROW LEVEL SECURITY;
CREATE POLICY system_backup_uploads_system ON system_backup_uploads FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');

-- The stored files the last backup that reached every destination had,
-- and which backup (by file name) holds each one's bytes: what the next
-- incremental backup compares with. Emptied when the destinations, the
-- public keys or Include Stored Files change, and after a restore, so the
-- next backup is a full one.
CREATE TABLE system_backup_files (
    key       text PRIMARY KEY,
    size      bigint NOT NULL,
    modified  timestamptz,
    etag      text,
    held_in   text NOT NULL
);

ALTER TABLE system_backup_files ENABLE ROW LEVEL SECURITY;
CREATE POLICY system_backup_files_system ON system_backup_files FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');
