-- The audit log's impersonation filters (ADR-144, sc-343) read
-- details->'impersonation', which no index covered: each filter scanned the
-- log back from the newest event. Few events are done while impersonating,
-- so these partial indexes stay small. The list and the export repeat each
-- predicate (`details ? 'impersonation'`, `action LIKE 'impersonation.%'`)
-- in their queries, so the planner can prove the indexes apply.

-- "While impersonating": the newest such events first.
CREATE INDEX audit_events_impersonated_seq ON audit_events (seq DESC)
    WHERE details ? 'impersonation' AND seq IS NOT NULL;

-- One impersonation's events, and those done on behalf of one person.
CREATE INDEX audit_events_impersonation_id ON audit_events ((details->'impersonation'->>'id'))
    WHERE details ? 'impersonation';
CREATE INDEX audit_events_impersonation_for ON audit_events ((details->'impersonation'->'onBehalfOf'->>'id'))
    WHERE details ? 'impersonation';

-- The starts and ends of one impersonation (`impersonation.*` events name
-- it in details.impersonationId; their target is the person).
CREATE INDEX audit_events_impersonation_events ON audit_events ((details->>'impersonationId'))
    WHERE action LIKE 'impersonation.%';
