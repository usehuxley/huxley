-- The relay listener runs as its own process (sc-251): the network process
-- reports whether it's running and listening, so Huxley can tell a relay
-- that checks in but can't take connections.
ALTER TABLE agent_relays ADD COLUMN listening boolean NOT NULL DEFAULT true;
GRANT INSERT (listening), UPDATE (listening) ON agent_relays TO huxley_agent_gateway;
