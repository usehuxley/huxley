-- Per-person UI preferences (sc-184): small JSON values by key, such as how
-- someone lays out the ticket page. They follow the person to any browser.
--
-- Like notification_preferences, a row belongs to a user rather than an
-- organization, so the org-scope row security doesn't apply: the API only
-- ever reads and writes the signed-in person's own rows (by their user id,
-- never one from the request).
CREATE TABLE user_ui_preferences (
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    key        text NOT NULL CHECK (key ~ '^[a-z][a-z0-9_.-]{0,63}$'),
    value      jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, key)
);
