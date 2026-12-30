-- Restores from the setup wizard that replaced this database (sc-436,
-- ADR-145): the OID of `public.instance_setup` the restore made, and when.
-- Every Huxley process looks for a row newer than itself to know it must
-- start again, also when it missed `NOTIFY huxley_database_replaced`. Only
-- the owner writes it; there's nothing of any organization's in it.

CREATE TABLE database_replacements (
    instance_setup_oid bigint PRIMARY KEY,
    replaced_at        timestamptz NOT NULL DEFAULT clock_timestamp()
);

REVOKE INSERT, UPDATE, DELETE ON database_replacements FROM huxley_app;
GRANT SELECT ON database_replacements TO huxley_app, huxley_agent_gateway;
