-- sc-344. A vault item may hold one file, sealed like its secret (purpose
-- vault_item_file, record id): a file a client sent with a secret request
-- is saved there, instead of being downloaded and uploaded again by hand.
-- Its name, type and size aren't secret; its bytes are never listed.
ALTER TABLE vault_items
    ADD COLUMN file_sealed       bytea,
    ADD COLUMN file_name         text CHECK (length(btrim(file_name)) BETWEEN 1 AND 255),
    ADD COLUMN file_content_type text CHECK (length(file_content_type) BETWEEN 1 AND 255),
    ADD COLUMN file_size         integer CHECK (file_size >= 0),
    ADD COLUMN file_changed_at   timestamptz,
    ADD CONSTRAINT vault_items_file_whole CHECK (
        (file_sealed IS NULL) = (file_name IS NULL)
        AND (file_sealed IS NULL) = (file_content_type IS NULL)
        AND (file_sealed IS NULL) = (file_size IS NULL));

-- What was revealed: the secret, or the file (downloaded).
ALTER TABLE vault_reveals
    ADD COLUMN what text NOT NULL DEFAULT 'secret' CHECK (what IN ('secret', 'file'));

-- How long an answered secret request keeps what the client sent, unless
-- it's saved to the vault or the request is closed first (was 30 days,
-- fixed). Settings → Secret Links.
ALTER TABLE secret_link_settings
    ADD COLUMN keep_received_days integer NOT NULL DEFAULT 30 CHECK (keep_received_days BETWEEN 1 AND 90);
