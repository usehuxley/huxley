-- Announcements sent by workflows' `core.announce` step (sc-167, ADR-135):
-- which workflow and run sent one, for the sent history (they have no
-- sending person).

ALTER TABLE announcements
    ADD COLUMN workflow_id uuid REFERENCES workflows (id) ON DELETE SET NULL,
    ADD COLUMN run_id uuid REFERENCES runs (id) ON DELETE SET NULL;
