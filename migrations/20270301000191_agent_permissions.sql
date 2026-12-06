-- The Huxley agent's permissions (ADR-123): technicians and read-only
-- users see devices; enrolling, approving and revoking stay with owners and
-- admins (who hold everything) and custom roles given agent:manage.
UPDATE roles SET permissions = permissions || '{agent:read}'
 WHERE key IN ('technician', 'read_only') AND is_system AND NOT ('agent:read' = ANY (permissions));
