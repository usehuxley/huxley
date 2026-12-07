-- The Huxley Agent in workflows (design §6.10.5.5).
--
-- A `core.agent.run_script` step's tasks remember the step attempt that
-- made them, so the step finds them again instead of running twice.
ALTER TABLE agent_tasks
    ADD COLUMN run_id uuid,
    ADD COLUMN step_key text,
    ADD COLUMN attempt integer;
CREATE INDEX agent_tasks_step ON agent_tasks (run_id, step_key, attempt) WHERE run_id IS NOT NULL;

-- The gateway announces what devices do (agent.device_enrolled,
-- agent.inventory_changed, agent.task_finished, agent.task_rejected) for
-- workflow triggers: it may add events for its devices' organizations,
-- nothing else.
GRANT INSERT ON events_outbox TO huxley_agent_gateway;
CREATE POLICY events_outbox_agent_gateway ON events_outbox FOR INSERT TO huxley_agent_gateway
    WITH CHECK (event_type LIKE 'agent.%' AND org_id IS NOT NULL
                AND ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[])));
