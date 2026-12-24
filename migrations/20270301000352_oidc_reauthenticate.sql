-- A single sign-on started with "Sign In Again" (sc-242, ADR-124): the
-- provider was asked for a fresh sign-in, and the callback checks it did.
ALTER TABLE oidc_login_states
    ADD COLUMN reauthenticate boolean NOT NULL DEFAULT false;
