-- Other packs' items go into Packs / <pack name> in each kind's tree, not a
-- top-level folder named after the pack, so the top level isn't crowded by
-- what was installed. Folders already made for installed (not built-in)
-- packs move under a top-level Packs folder (made where needed, or an
-- existing one of that name).

CREATE TEMPORARY TABLE pack_folders_to_move ON COMMIT DROP AS
SELECT DISTINCT f.id, f.org_id, f.kind
  FROM folders f
  JOIN pack_installs p ON p.org_id = f.org_id AND p.trust <> 'built_in'
 WHERE f.parent_id IS NULL AND NOT f.system
   AND lower(f.name) = lower(left(btrim(p.name), 100))
   AND lower(f.name) <> 'packs';

INSERT INTO folders (id, org_id, kind, parent_id, name, system)
SELECT gen_random_uuid(), m.org_id, m.kind, NULL, 'Packs', false
  FROM (SELECT DISTINCT org_id, kind FROM pack_folders_to_move) m
 WHERE NOT EXISTS (
         SELECT 1 FROM folders f
          WHERE f.org_id = m.org_id AND f.kind = m.kind AND f.parent_id IS NULL
            AND lower(f.name) = 'packs')
ON CONFLICT DO NOTHING;

UPDATE folders f SET parent_id = packs.id
  FROM pack_folders_to_move m
  JOIN folders packs ON packs.org_id = m.org_id AND packs.kind = m.kind
   AND packs.parent_id IS NULL AND lower(packs.name) = 'packs'
 WHERE f.id = m.id
   -- A folder of that name already inside Packs: leave this one where it is.
   AND NOT EXISTS (
         SELECT 1 FROM folders taken
          WHERE taken.parent_id = packs.id AND lower(taken.name) = lower(f.name));
