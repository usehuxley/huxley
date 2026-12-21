-- The tenant a connection works in (sc-196), for APIs where one sign-in
-- reaches several (a Xero sign-in reaches every organisation the person
-- can use). The integration's spec says how to list them
-- (`x-huxley-tenant`) and which parameter carries the choice; action
-- calls through the connection fill that parameter in.
ALTER TABLE connections
    ADD COLUMN tenant_id   text CHECK (length(tenant_id) BETWEEN 1 AND 200),
    ADD COLUMN tenant_name text CHECK (length(tenant_name) <= 200);

-- Xero connections take the tenant their organization's xero_tenant_id
-- variable held, which the Xero pack's workflows used before.
UPDATE connections c SET tenant_id = v.value #>> '{}'
  FROM integrations i, org_variables v
 WHERE i.id = c.integration_id AND i.key = 'xero'
   AND v.org_id = c.org_id AND v.key = 'xero_tenant_id'
   AND jsonb_typeof(v.value) = 'string' AND length(v.value #>> '{}') BETWEEN 1 AND 200
   AND c.tenant_id IS NULL;
