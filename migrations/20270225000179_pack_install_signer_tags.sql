-- For safer pack upgrades: who signed the installed version (to warn when
-- an upgrade is signed by another key, or not at all), and the tags the
-- installed version gave each item, by "kind/key" (so an upgrade can take
-- off tags a newer version no longer gives).
ALTER TABLE pack_installs
    ADD COLUMN signer text,
    ADD COLUMN item_tags jsonb NOT NULL DEFAULT '{}';
