-- Costs and margins get their own permission (decided 2026-12-05). Sales
-- works with margins; technicians and read-only users don't see costs.
-- Owners and admins have everything already.
UPDATE roles SET permissions = permissions || '{cost:read}'
 WHERE key = 'sales' AND is_system AND NOT ('cost:read' = ANY (permissions));
