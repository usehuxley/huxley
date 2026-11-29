-- Advisory budgets and the asset lifecycle forecast (design doc §8.17,
-- ADR-110): when each kind of hardware is due for replacement and what it
-- costs, and budget lines the roadmap and agreements don't cover.

-- How long each asset type lasts, and what replaces it.
CREATE TABLE adv_lifecycle_rules (
    asset_type_id           uuid PRIMARY KEY REFERENCES cmdb_asset_types (id) ON DELETE CASCADE,
    -- Replace this many years after purchase; none: only at warranty end.
    replace_after_years     integer CHECK (replace_after_years BETWEEN 1 AND 20),
    -- Also when the warranty ends.
    at_warranty_end         boolean NOT NULL DEFAULT true,
    replacement_product_id  uuid REFERENCES catalog_products (id) ON DELETE SET NULL,
    -- Used without a product (or a product without a price).
    replacement_cost        numeric(14, 2) CHECK (replacement_cost >= 0),
    updated_at              timestamptz NOT NULL DEFAULT now()
);

INSERT INTO adv_lifecycle_rules (asset_type_id, replace_after_years)
SELECT id, CASE key WHEN 'workstation' THEN 5 WHEN 'server' THEN 6 WHEN 'network_device' THEN 7
                    WHEN 'printer' THEN 6 WHEN 'mobile_device' THEN 3 END
  FROM cmdb_asset_types WHERE key IN ('workstation', 'server', 'network_device', 'printer', 'mobile_device');

-- Budget lines kept by hand (a licence increase, a planned hire's laptop).
CREATE TABLE adv_budget_items (
    id             uuid PRIMARY KEY,
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    category       text NOT NULL CHECK (length(btrim(category)) BETWEEN 1 AND 100),
    title          text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 200),
    quarter        text NOT NULL CHECK (quarter ~ '^[0-9]{4}-Q[1-4]$'),
    one_time_cost  numeric(14, 2) NOT NULL DEFAULT 0 CHECK (one_time_cost >= 0),
    -- Per month, from the quarter on.
    recurring_cost numeric(14, 2) NOT NULL DEFAULT 0 CHECK (recurring_cost >= 0),
    -- In the minimum scenario too, or only the recommended one.
    scenario       text NOT NULL DEFAULT 'minimum' CHECK (scenario IN ('minimum', 'recommended')),
    notes          text CHECK (length(notes) <= 2000),
    created_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX adv_budget_items_org ON adv_budget_items (org_id, quarter);

ALTER TABLE adv_budget_items ENABLE ROW LEVEL SECURITY;
CREATE POLICY adv_budget_items_all ON adv_budget_items FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
