-- Checking for new Huxley releases (ADR-125). One row: what the last check
-- found, or why it failed, and the version owners were last told about (so
-- each new version is announced once, however many schedulers run).

CREATE TABLE update_check (
    id                boolean PRIMARY KEY DEFAULT true CHECK (id),
    latest_version    text,
    release_url       text,
    release_name      text,
    published_at      timestamptz,
    checked_at        timestamptz,
    last_error        text,
    notified_version  text
);

ALTER TABLE update_check ENABLE ROW LEVEL SECURITY;
CREATE POLICY update_check_system ON update_check FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');
