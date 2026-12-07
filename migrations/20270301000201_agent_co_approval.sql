-- Co-approval (design §6.10.8): a client can require its own contacts'
-- approvals, as well as the MSP's, for scripts on its devices. Its
-- approvers are portal contacts with a passkey and an ML-DSA-87 key, like
-- staff approvers, and listed in the provider's policy with their client.
ALTER TABLE agent_approvers
    ALTER COLUMN user_id DROP NOT NULL,
    ADD COLUMN portal_account_id uuid REFERENCES portal_accounts (id) ON DELETE CASCADE,
    ADD COLUMN client_org_id uuid REFERENCES organizations (id) ON DELETE CASCADE,
    -- A staff user, or a portal contact of a client: never both.
    ADD CONSTRAINT agent_approvers_who CHECK (
        (user_id IS NULL) <> (portal_account_id IS NULL)
        AND (portal_account_id IS NULL) = (client_org_id IS NULL));
CREATE UNIQUE INDEX agent_approvers_live_portal ON agent_approvers (org_id, portal_account_id)
    WHERE revoked_at IS NULL AND portal_account_id IS NOT NULL;

ALTER TABLE agent_approver_enrolments
    ALTER COLUMN user_id DROP NOT NULL,
    ADD COLUMN portal_account_id uuid REFERENCES portal_accounts (id) ON DELETE CASCADE;

-- Approvals the client's own approvers must add (0: none).
ALTER TABLE agent_client_controls
    ADD COLUMN co_approvals integer NOT NULL DEFAULT 0 CHECK (co_approvals BETWEEN 0 AND 5);
