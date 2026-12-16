-- One vendors directory (ADR-132): purchasing vendors become the directory,
-- owned by a provider organization; clients can be marked as using a
-- vendor; GRC vendors become each organization's risk assessment of a
-- directory vendor.

-- The provider organization at or above `org`. Reads the tree whatever the
-- caller's scope (the answer is only an id).
CREATE FUNCTION huxley_provider_of(org uuid) RETURNS uuid
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT a.id FROM organizations o
      JOIN organizations a ON a.path @> o.path AND a.kind = 'provider'
     WHERE o.id = org ORDER BY nlevel(a.path) DESC LIMIT 1
$$;
GRANT EXECUTE ON FUNCTION huxley_provider_of(uuid) TO huxley_app;

-- The directory: purchasing vendors keep their rows and ids.
ALTER TABLE procurement_vendors RENAME TO vendors;
ALTER INDEX procurement_vendors_pkey RENAME TO vendors_pkey;
DROP INDEX procurement_vendors_name;
DROP POLICY procurement_vendors_all ON vendors;

-- Clients that use a vendor.
CREATE TABLE vendor_clients (
    vendor_id   uuid NOT NULL REFERENCES vendors (id) ON DELETE CASCADE,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (vendor_id, org_id)
);
CREATE INDEX vendor_clients_org ON vendor_clients (org_id);

-- Vendors held below a provider move up to it, used by where they were.
INSERT INTO vendor_clients (vendor_id, org_id, created_at)
SELECT v.id, v.org_id, v.created_at
  FROM vendors v JOIN organizations o ON o.id = v.org_id
 WHERE o.kind <> 'provider';
UPDATE vendors v SET org_id = huxley_provider_of(v.org_id)
  FROM organizations o
 WHERE o.id = v.org_id AND o.kind <> 'provider';

-- Merge vendors with the same name under one provider into the oldest.
CREATE TEMP TABLE vendor_merge ON COMMIT DROP AS
SELECT v.id AS old_id, k.id AS keep_id
  FROM vendors v
  CROSS JOIN LATERAL (SELECT x.id FROM vendors x
                       WHERE x.org_id = v.org_id AND lower(x.name) = lower(v.name)
                       ORDER BY x.created_at, x.id LIMIT 1) k
 WHERE k.id <> v.id;
UPDATE procurement_orders o SET vendor_id = m.keep_id FROM vendor_merge m WHERE o.vendor_id = m.old_id;
INSERT INTO vendor_clients (vendor_id, org_id, created_at)
SELECT m.keep_id, c.org_id, c.created_at
  FROM vendor_clients c JOIN vendor_merge m ON m.old_id = c.vendor_id
ON CONFLICT DO NOTHING;
-- Details the kept one lacks come from the others, oldest first.
UPDATE vendors k SET
    account_number = coalesce(k.account_number, v.account_number),
    email = coalesce(k.email, v.email),
    phone = coalesce(k.phone, v.phone),
    website = coalesce(k.website, v.website),
    address = coalesce(k.address, v.address),
    payment_terms = coalesce(k.payment_terms, v.payment_terms),
    notes = coalesce(k.notes, v.notes),
    active = k.active OR v.active
  FROM (SELECT m.keep_id,
               (array_agg(x.account_number ORDER BY x.created_at) FILTER (WHERE x.account_number IS NOT NULL))[1] AS account_number,
               (array_agg(x.email ORDER BY x.created_at) FILTER (WHERE x.email IS NOT NULL))[1] AS email,
               (array_agg(x.phone ORDER BY x.created_at) FILTER (WHERE x.phone IS NOT NULL))[1] AS phone,
               (array_agg(x.website ORDER BY x.created_at) FILTER (WHERE x.website IS NOT NULL))[1] AS website,
               (array_agg(x.address ORDER BY x.created_at) FILTER (WHERE x.address IS NOT NULL))[1] AS address,
               (array_agg(x.payment_terms ORDER BY x.created_at) FILTER (WHERE x.payment_terms IS NOT NULL))[1] AS payment_terms,
               (array_agg(x.notes ORDER BY x.created_at) FILTER (WHERE x.notes IS NOT NULL))[1] AS notes,
               bool_or(x.active) AS active
          FROM vendor_merge m JOIN vendors x ON x.id = m.old_id
         GROUP BY m.keep_id) v
 WHERE k.id = v.keep_id;
DELETE FROM vendors v USING vendor_merge m WHERE v.id = m.old_id;
CREATE UNIQUE INDEX vendors_name ON vendors (org_id, lower(name));

-- GRC vendors become assessments of a directory vendor, matched by name
-- within the provider (or added to the directory).
ALTER TABLE grc_vendors ADD COLUMN vendor_id uuid REFERENCES vendors (id) ON DELETE RESTRICT;
INSERT INTO vendors (id, org_id, name, website, created_at)
SELECT DISTINCT ON (g.provider, lower(g.name)) gen_random_uuid(), g.provider, g.name, g.website, g.created_at
  FROM (SELECT huxley_provider_of(org_id) AS provider, btrim(name) AS name, website, created_at
          FROM grc_vendors) g
 WHERE NOT EXISTS (SELECT 1 FROM vendors v WHERE v.org_id = g.provider AND lower(v.name) = lower(g.name))
 ORDER BY g.provider, lower(g.name), g.created_at;
UPDATE grc_vendors g SET vendor_id = v.id
  FROM vendors v
 WHERE v.org_id = huxley_provider_of(g.org_id) AND lower(v.name) = lower(btrim(g.name));
UPDATE vendors v SET website = g.website
  FROM grc_vendors g
 WHERE g.vendor_id = v.id AND v.website IS NULL AND g.website IS NOT NULL;
INSERT INTO vendor_clients (vendor_id, org_id, created_at)
SELECT g.vendor_id, g.org_id, min(g.created_at)
  FROM grc_vendors g JOIN vendors v ON v.id = g.vendor_id
 WHERE g.org_id <> v.org_id
 GROUP BY g.vendor_id, g.org_id
ON CONFLICT DO NOTHING;

-- One assessment per organization and vendor: merge into the oldest.
CREATE TEMP TABLE grc_vendor_merge ON COMMIT DROP AS
SELECT g.id AS old_id, k.id AS keep_id
  FROM grc_vendors g
  CROSS JOIN LATERAL (SELECT x.id FROM grc_vendors x
                       WHERE x.org_id = g.org_id AND x.vendor_id = g.vendor_id
                       ORDER BY x.created_at, x.id LIMIT 1) k
 WHERE k.id <> g.id;
UPDATE grc_vendor_documents d SET vendor_id = m.keep_id FROM grc_vendor_merge m WHERE d.vendor_id = m.old_id;
UPDATE grc_risks r SET vendor_id = m.keep_id FROM grc_vendor_merge m WHERE r.vendor_id = m.old_id;
DELETE FROM grc_vendors g USING grc_vendor_merge m WHERE g.id = m.old_id;

ALTER TABLE grc_vendors ALTER COLUMN vendor_id SET NOT NULL;
ALTER TABLE grc_vendors DROP COLUMN name, DROP COLUMN website;
CREATE UNIQUE INDEX grc_vendors_vendor ON grc_vendors (org_id, vendor_id);
CREATE INDEX grc_vendors_directory ON grc_vendors (vendor_id);

-- A directory vendor is seen from its provider's scope, or from a client
-- that uses it; only the provider's scope changes it.
CREATE POLICY vendors_read ON vendors FOR SELECT TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[])
           OR EXISTS (SELECT 1 FROM vendor_clients c
                       WHERE c.vendor_id = vendors.id
                         AND c.org_id = ANY ((SELECT huxley_scope_ids())::uuid[])));
CREATE POLICY vendors_write ON vendors FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE vendor_clients ENABLE ROW LEVEL SECURITY;
CREATE POLICY vendor_clients_all ON vendor_clients FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- A client can only be linked to a vendor of its own provider, whatever
-- the caller's scope: a link is what makes the vendor readable from the
-- client (vendors_read), so a session scoped to one client mustn't be able
-- to link it to another provider's vendor. The check reads the vendor
-- outside row-level security (the caller may not see it yet).
CREATE FUNCTION huxley_vendor_clients_check() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM vendors v
                    WHERE v.id = NEW.vendor_id
                      AND v.org_id = huxley_provider_of(NEW.org_id)
                      AND v.org_id <> NEW.org_id) THEN
        RAISE EXCEPTION 'vendor % is not a vendor of the provider above organization %', NEW.vendor_id, NEW.org_id
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER vendor_clients_check BEFORE INSERT OR UPDATE ON vendor_clients
    FOR EACH ROW EXECUTE FUNCTION huxley_vendor_clients_check();

-- Whoever could see or keep vendors in purchasing or vendor risk keeps
-- that in the directory.
UPDATE roles SET permissions = permissions || '{vendor:read}'
 WHERE permissions && '{procurement:read,grc:read}' AND NOT permissions @> '{vendor:read}';
UPDATE roles SET permissions = permissions || '{vendor:manage}'
 WHERE permissions && '{procurement:write,risk:manage}' AND NOT permissions @> '{vendor:manage}';
