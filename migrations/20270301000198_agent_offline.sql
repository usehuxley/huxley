-- Devices that stop checking in (design §6.10.5.5, agent.device_offline):
-- when one was found offline, so it's announced once, and again as back
-- online when it checks in.
ALTER TABLE agent_devices ADD COLUMN offline_since timestamptz;
CREATE INDEX agent_devices_seen ON agent_devices (last_seen_at) WHERE status = 'active' AND offline_since IS NULL;
-- The gateway clears it when the device checks in.
GRANT UPDATE (offline_since) ON agent_devices TO huxley_agent_gateway;
