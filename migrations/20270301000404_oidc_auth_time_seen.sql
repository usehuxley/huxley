-- Whether each identity provider sends auth_time (sc-299, ADR-124): "Sign In
-- Again" needs it, so Settings → Single Sign-On warns ahead of time when it
-- was missing. Kept for the latest ordinary sign-in and the latest "Sign In
-- Again" separately: some providers send it only when asked for a fresh
-- sign-in (max_age). Null until there's been one. A table of its own so
-- sign-ins don't touch the provider's updated_at.
CREATE TABLE oidc_provider_auth_time (
    provider_id                 uuid PRIMARY KEY REFERENCES oidc_providers (id) ON DELETE CASCADE,
    sign_in_auth_time           boolean,
    sign_in_auth_time_at        timestamptz,
    sign_in_again_auth_time     boolean,
    sign_in_again_auth_time_at  timestamptz
);
