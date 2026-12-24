-- "Sign In Again" (sc-292, ADR-124): the session that asked to sign in
-- again, revoked once the new session starts if it's the same user's.
ALTER TABLE oidc_login_states
    ADD COLUMN reauth_session_id uuid;
