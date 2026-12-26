-- System backups (sc-311, ADR-145): a scheduled, encrypted copy of the
-- database and file storage, uploaded to a storage integration's bucket.

-- The one row of settings.
CREATE TABLE system_backup_settings (
    id              boolean PRIMARY KEY DEFAULT true CHECK (id),
    enabled         boolean NOT NULL DEFAULT false,
    -- Where backups go: a storage integration and connection (ADR-142) at
    -- the root organization, a bucket (none: the integration's default)
    -- and a key prefix.
    integration_id  uuid REFERENCES integrations (id) ON DELETE SET NULL,
    connection_id   uuid REFERENCES connections (id) ON DELETE SET NULL,
    bucket          text,
    prefix          text NOT NULL DEFAULT 'huxley-backups/',
    -- age public keys (`age1…` or `age1pq1…`) backups are encrypted to.
    recipients      text[] NOT NULL DEFAULT '{}',
    include_files   boolean NOT NULL DEFAULT true,
    -- Five-field cron, in `timezone`.
    schedule        text NOT NULL DEFAULT '0 2 * * *',
    timezone        text NOT NULL DEFAULT 'UTC',
    next_run_at     timestamptz,
    -- Keep this many backups, and (when set) none older than this.
    keep_count      integer NOT NULL DEFAULT 14 CHECK (keep_count BETWEEN 1 AND 1000),
    keep_days       integer CHECK (keep_days BETWEEN 1 AND 3650),
    updated_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at      timestamptz NOT NULL DEFAULT now()
);

INSERT INTO system_backup_settings DEFAULT VALUES;

ALTER TABLE system_backup_settings ENABLE ROW LEVEL SECURITY;
CREATE POLICY system_backup_settings_system ON system_backup_settings FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');

-- Each backup, queued, running or finished.
CREATE TABLE system_backups (
    id             uuid PRIMARY KEY,
    trigger        text NOT NULL CHECK (trigger IN ('schedule', 'manual')),
    requested_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    status         text NOT NULL DEFAULT 'queued'
                   CHECK (status IN ('queued', 'running', 'succeeded', 'failed')),
    -- The schedule's time this backup is for (scheduled backups).
    scheduled_for  timestamptz,
    queued_at      timestamptz NOT NULL DEFAULT now(),
    started_at     timestamptz,
    heartbeat_at   timestamptz,
    finished_at    timestamptz,
    bucket         text,
    object_key     text,
    -- Bytes uploaded (encrypted).
    size_bytes     bigint,
    tables         integer,
    rows           bigint,
    files          integer,
    file_bytes     bigint,
    pruned         integer,
    error          text
);

-- One backup at a time.
CREATE UNIQUE INDEX system_backups_one_active ON system_backups ((true))
    WHERE status IN ('queued', 'running');
CREATE UNIQUE INDEX system_backups_slot ON system_backups (scheduled_for)
    WHERE scheduled_for IS NOT NULL;
CREATE INDEX system_backups_recent ON system_backups (queued_at DESC);

ALTER TABLE system_backups ENABLE ROW LEVEL SECURITY;
CREATE POLICY system_backups_system ON system_backups FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');
