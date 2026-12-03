-- The runner CA rotates (ADR-120, PQ3): CAs last two years, a new one takes
-- over issuing after one, and the one it replaces stays trusted for a year
-- so runners pick up the new one when they renew.

ALTER TABLE runner_ca DROP CONSTRAINT runner_ca_pkey;
ALTER TABLE runner_ca DROP COLUMN singleton;
ALTER TABLE runner_ca ADD COLUMN id uuid NOT NULL DEFAULT gen_random_uuid();
ALTER TABLE runner_ca ALTER COLUMN id DROP DEFAULT;
ALTER TABLE runner_ca ADD PRIMARY KEY (id);
-- When the CA's certificate expires. CAs made before this were good for
-- ten years.
ALTER TABLE runner_ca ADD COLUMN not_after timestamptz;
UPDATE runner_ca SET not_after = created_at + interval '10 years';
ALTER TABLE runner_ca ALTER COLUMN not_after SET NOT NULL;
-- Set when a newer CA takes over: trusted until then (or not_after).
ALTER TABLE runner_ca ADD COLUMN retire_at timestamptz;
CREATE INDEX runner_ca_created ON runner_ca (created_at DESC);
