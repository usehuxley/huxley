-- The audit log read per organization (decided 2026-12-05: audit:read is
-- granted per organization), newest first.
CREATE INDEX audit_events_org_seq ON audit_events (org_id, seq DESC) WHERE seq IS NOT NULL;
