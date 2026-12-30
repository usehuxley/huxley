-- Include Encryption Keys (sc-328, ADR-145 amended): each backup carries
-- every data key, encrypted to the backups' public keys, so it restores
-- with another key-encryption key. Off by default: whoever holds one of
-- the private keys can read every secret in the backups.
ALTER TABLE system_backup_settings
    ADD COLUMN include_keys boolean NOT NULL DEFAULT false;
