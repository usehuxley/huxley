-- sc-281: agreement lines keep the cost they were saved with, so a later
-- change to the catalog's cost doesn't change the margin shown. Lines that
-- exist take their product's cost now (what the agreement dialog showed).
ALTER TABLE contract_lines ADD COLUMN unit_cost numeric(18,4) CHECK (unit_cost >= 0);

UPDATE contract_lines l SET unit_cost = p.cost
  FROM catalog_products p
 WHERE p.id = l.product_id AND p.cost IS NOT NULL;
