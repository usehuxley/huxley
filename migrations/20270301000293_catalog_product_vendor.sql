-- A catalog product's vendor is a link to the vendors directory (ADR-132),
-- not free text: reordering and buying what a sales order is short follow
-- the link instead of matching names.

ALTER TABLE catalog_products ADD COLUMN vendor_id uuid REFERENCES vendors (id) ON DELETE SET NULL;
CREATE INDEX catalog_products_vendor ON catalog_products (vendor_id) WHERE vendor_id IS NOT NULL;

-- Existing text links to the vendor of that name (ignoring case and
-- surrounding spaces) of the product's provider. Names are unique per
-- provider (vendors_name), so there's at most one.
UPDATE catalog_products p SET vendor_id = v.id
  FROM vendors v
 WHERE p.vendor IS NOT NULL
   AND v.org_id = huxley_provider_of(p.org_id)
   AND lower(v.name) = lower(btrim(p.vendor));

-- Text that matched nothing stays, shown on the product until someone
-- picks a vendor (or dismisses it); matched text has done its job.
UPDATE catalog_products SET vendor = NULL WHERE vendor_id IS NOT NULL;
ALTER TABLE catalog_products RENAME COLUMN vendor TO vendor_unmatched;

-- A product's vendor is one of its own provider's, whatever the caller's
-- scope. Reads the vendor outside row-level security.
CREATE FUNCTION huxley_catalog_product_vendor_check() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF NEW.vendor_id IS NOT NULL
       AND (TG_OP = 'INSERT' OR NEW.vendor_id IS DISTINCT FROM OLD.vendor_id
            OR NEW.org_id IS DISTINCT FROM OLD.org_id)
       AND NOT EXISTS (SELECT 1 FROM vendors v
                        WHERE v.id = NEW.vendor_id AND v.org_id = huxley_provider_of(NEW.org_id)) THEN
        RAISE EXCEPTION 'vendor % is not a vendor of the provider of organization %', NEW.vendor_id, NEW.org_id
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER catalog_products_vendor_check BEFORE INSERT OR UPDATE ON catalog_products
    FOR EACH ROW EXECUTE FUNCTION huxley_catalog_product_vendor_check();
