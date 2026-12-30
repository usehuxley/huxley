-- Tunnels a device has open with one side closed, waiting for the other
-- (sc-430, ADR-151), as it last reported: so tunnels held half-closed can
-- be watched.
ALTER TABLE agent_tunnels
    ADD COLUMN half_closed_tunnels integer NOT NULL DEFAULT 0 CHECK (half_closed_tunnels >= 0);

GRANT INSERT (half_closed_tunnels), UPDATE (half_closed_tunnels)
    ON agent_tunnels TO huxley_agent_gateway;
