-- A client's catalog product bought from one of its provider's vendors
-- marks the client as using the vendor (the app does this when a product
-- is saved), so the client's people see the vendor. Products saved before
-- that catch up here.
INSERT INTO vendor_clients (vendor_id, org_id, created_at)
SELECT p.vendor_id, p.org_id, min(p.created_at)
  FROM catalog_products p
  JOIN vendors v ON v.id = p.vendor_id
 WHERE p.org_id <> v.org_id
 GROUP BY p.vendor_id, p.org_id
ON CONFLICT DO NOTHING;
