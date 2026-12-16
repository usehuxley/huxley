-- Picklists (sc-127, sc-122): instance-wide lists of choices kept in
-- Settings and offered as dropdowns: lead and opportunity sources, and risk
-- categories. One table for every list, keyed by the list; the lists
-- themselves (and which columns use them) are in huxley_entity::picklists.
-- Records keep the chosen name as text; renaming an entry renames it there.

CREATE TABLE picklist_entries (
    id          uuid PRIMARY KEY,
    list        text NOT NULL CHECK (list ~ '^[a-z][a-z0-9-]{0,49}$'),
    name        text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    position    integer NOT NULL DEFAULT 0,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX picklist_entries_name ON picklist_entries (list, lower(name));

-- Starting choices, then every value already in use (so nothing typed
-- before the lists existed goes missing from them).
INSERT INTO picklist_entries (id, list, name, position) VALUES
    (gen_random_uuid(), 'sales-sources', 'Referral', 1),
    (gen_random_uuid(), 'sales-sources', 'Website', 2),
    (gen_random_uuid(), 'sales-sources', 'Event', 3),
    (gen_random_uuid(), 'sales-sources', 'Partner', 4),
    (gen_random_uuid(), 'sales-sources', 'Outbound', 5),
    (gen_random_uuid(), 'risk-categories', 'Security', 1),
    (gen_random_uuid(), 'risk-categories', 'Operational', 2),
    (gen_random_uuid(), 'risk-categories', 'Compliance', 3),
    (gen_random_uuid(), 'risk-categories', 'Financial', 4),
    (gen_random_uuid(), 'risk-categories', 'Third party', 5),
    (gen_random_uuid(), 'risk-categories', 'Strategic', 6);

INSERT INTO picklist_entries (id, list, name, position)
SELECT gen_random_uuid(), 'sales-sources', v.name, 5 + row_number() OVER (ORDER BY lower(v.name))
  FROM (SELECT DISTINCT ON (lower(btrim(source))) btrim(source) AS name
          FROM (SELECT source FROM sales_leads UNION ALL SELECT source FROM sales_opportunities) s
         WHERE source IS NOT NULL AND btrim(source) <> ''
         ORDER BY lower(btrim(source)), btrim(source)) v
ON CONFLICT DO NOTHING;

INSERT INTO picklist_entries (id, list, name, position)
SELECT gen_random_uuid(), 'risk-categories', v.name, 6 + row_number() OVER (ORDER BY lower(v.name))
  FROM (SELECT DISTINCT ON (lower(btrim(category))) btrim(category) AS name
          FROM grc_risks
         WHERE category IS NOT NULL AND btrim(category) <> ''
         ORDER BY lower(btrim(category)), btrim(category)) v
ON CONFLICT DO NOTHING;

-- Records take the list's spelling ("referral" becomes "Referral").
UPDATE sales_leads l SET source = p.name FROM picklist_entries p
 WHERE p.list = 'sales-sources' AND lower(btrim(l.source)) = lower(p.name) AND l.source <> p.name;
UPDATE sales_opportunities o SET source = p.name FROM picklist_entries p
 WHERE p.list = 'sales-sources' AND lower(btrim(o.source)) = lower(p.name) AND o.source <> p.name;
UPDATE grc_risks r SET category = p.name FROM picklist_entries p
 WHERE p.list = 'risk-categories' AND lower(btrim(r.category)) = lower(p.name) AND r.category <> p.name;
