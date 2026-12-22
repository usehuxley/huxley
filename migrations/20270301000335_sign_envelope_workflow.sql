-- The workflow that sent an envelope (core.sign.send), so how it ends can
-- reach the workflow's owner when no person made it.

ALTER TABLE sign_envelopes
    ADD COLUMN workflow_id uuid REFERENCES workflows (id) ON DELETE SET NULL;
CREATE INDEX sign_envelopes_workflow ON sign_envelopes (workflow_id) WHERE workflow_id IS NOT NULL;
