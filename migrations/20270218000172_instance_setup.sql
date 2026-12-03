-- First-run setup (ADR-119): the owner who signs in first is taken through
-- a wizard (their name and a new password, the company name, modules and
-- packs). One row for the instance.

CREATE TABLE instance_setup (
    id               boolean PRIMARY KEY DEFAULT true CHECK (id),
    -- The account step: the owner set their name and changed the password
    -- they were given.
    account_done_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    account_done_at  timestamptz,
    completed_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    completed_at     timestamptz
);

ALTER TABLE instance_setup ENABLE ROW LEVEL SECURITY;
CREATE POLICY instance_setup_system ON instance_setup FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');

-- Instances set up before the wizard existed don't get it.
INSERT INTO instance_setup (completed_at)
SELECT now() WHERE EXISTS (SELECT 1 FROM organizations WHERE parent_id IS NULL);
