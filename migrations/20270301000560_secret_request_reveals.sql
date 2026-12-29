-- Who revealed a secret request's answer (sc-380). Saving an answer to the
-- vault takes your own reveal first (sc-378); until now that was looked up
-- in the audit log, so audit retention pruning the reveal stopped the save.
-- Each reveal still goes in the audit log too; this row is written in the
-- same transaction and lives as long as the request.

CREATE TABLE secret_request_reveals (
    request_id        uuid NOT NULL REFERENCES secret_requests (id) ON DELETE CASCADE,
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    user_id           uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    first_revealed_at timestamptz NOT NULL DEFAULT now(),
    last_revealed_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (request_id, user_id)
);
CREATE INDEX secret_request_reveals_org ON secret_request_reveals (org_id);

ALTER TABLE secret_request_reveals ENABLE ROW LEVEL SECURITY;
CREATE POLICY secret_request_reveals_all ON secret_request_reveals FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The reveals the audit log still holds.
INSERT INTO secret_request_reveals (request_id, org_id, user_id, first_revealed_at, last_revealed_at)
SELECT r.id, r.org_id, a.actor_id, min(a.occurred_at), max(a.occurred_at)
  FROM audit_events a
  JOIN secret_requests r ON r.id = a.target_id
  JOIN users u ON u.id = a.actor_id
 WHERE a.target_type = 'secret_request' AND a.action = 'secret_request.revealed'
   AND a.actor_type = 'user'
 GROUP BY r.id, r.org_id, a.actor_id;
