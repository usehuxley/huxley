-- Secret slots a script declares (sc-207): named secrets a Huxley Agent run
-- fills from vault items. A version's slots are part of its approval
-- statement; the values are never stored here, only sealed per device in
-- the task.
ALTER TABLE scripts ADD COLUMN draft_secrets jsonb NOT NULL DEFAULT '[]';
ALTER TABLE script_versions ADD COLUMN secrets jsonb NOT NULL DEFAULT '[]';
