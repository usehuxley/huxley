-- Test restores (sc-328, ADR-145 amended): on a schedule, or when asked,
-- the newest backup is downloaded, decrypted and restored into a scratch
-- database next to the live one, which is then dropped. A failure alerts
-- as a failed backup does.

ALTER TABLE system_backup_settings
    ADD COLUMN test_enabled      boolean NOT NULL DEFAULT false,
    -- Five-field cron, in the backups' time zone (default Sunday 04:00).
    ADD COLUMN test_schedule     text NOT NULL DEFAULT '0 4 * * 0',
    ADD COLUMN test_next_run_at  timestamptz,
    -- An age key pair Huxley makes for test restores: the public key is
    -- added to each backup's recipients while test restores are on; the
    -- private key is sealed with the root organization's data key.
    ADD COLUMN test_recipient    text,
    ADD COLUMN test_identity     bytea;

-- A backup encrypted to the test-restore key too, so it can be tested.
ALTER TABLE system_backups ADD COLUMN test_key boolean NOT NULL DEFAULT false;

CREATE TABLE system_backup_tests (
    id              uuid PRIMARY KEY,
    trigger         text NOT NULL CHECK (trigger IN ('schedule', 'manual')),
    requested_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    status          text NOT NULL DEFAULT 'queued'
                    CHECK (status IN ('queued', 'running', 'succeeded', 'failed')),
    scheduled_for   timestamptz,
    queued_at       timestamptz NOT NULL DEFAULT now(),
    started_at      timestamptz,
    heartbeat_at    timestamptz,
    finished_at     timestamptz,
    -- The backup restored, and the destination it was read from.
    backup_id       uuid REFERENCES system_backups (id) ON DELETE SET NULL,
    file_name       text,
    destination     text,
    tables          integer,
    rows            bigint,
    files           integer,
    -- Earlier backups an incremental one's files were read from.
    earlier         integer,
    error           text
);

-- One test restore at a time.
CREATE UNIQUE INDEX system_backup_tests_one_active ON system_backup_tests ((true))
    WHERE status IN ('queued', 'running');
CREATE UNIQUE INDEX system_backup_tests_slot ON system_backup_tests (scheduled_for)
    WHERE scheduled_for IS NOT NULL;
CREATE INDEX system_backup_tests_recent ON system_backup_tests (queued_at DESC);

ALTER TABLE system_backup_tests ENABLE ROW LEVEL SECURITY;
CREATE POLICY system_backup_tests_system ON system_backup_tests FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');
