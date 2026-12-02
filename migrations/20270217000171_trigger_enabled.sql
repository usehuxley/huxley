-- A trigger can be switched off without removing it from the workflow
-- (`disabled: true` in its document). Switched-off triggers stay here, so a
-- webhook keeps its address, but start no runs.

ALTER TABLE workflow_triggers ADD COLUMN enabled boolean NOT NULL DEFAULT true;
