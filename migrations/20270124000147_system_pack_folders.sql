-- Built-in packs' workflows go into a subfolder of the System folder named
-- after the pack (System / <pack name>). Those subfolders are system
-- folders too: fixed in place like the System folder itself.

-- Only Huxley makes system folders (the API refuses folders inside one), so
-- the old "system folders are top level" check goes; there's still one
-- top-level System folder per organization.
ALTER TABLE workflow_folders DROP CONSTRAINT workflow_folders_check;
DROP INDEX workflow_folders_system;
CREATE UNIQUE INDEX workflow_folders_system ON workflow_folders (org_id) WHERE system AND parent_id IS NULL;

-- Already-installed built-in packs get their subfolders, and their
-- workflows move into them.
INSERT INTO workflow_folders (id, org_id, parent_id, name, system)
SELECT gen_random_uuid(), p.org_id, s.id, left(btrim(p.name), 100), true
  FROM pack_installs p
  JOIN workflow_folders s ON s.org_id = p.org_id AND s.system AND s.parent_id IS NULL
 WHERE p.trust = 'built_in'
   AND btrim(p.name) <> ''
   AND EXISTS (SELECT 1 FROM jsonb_object_keys(COALESCE(p.items -> 'workflows', '{}')))
ON CONFLICT DO NOTHING;

UPDATE workflows w SET folder_id = f.id
  FROM pack_installs p
  JOIN jsonb_each_text(COALESCE(p.items -> 'workflows', '{}')) AS e (key, id) ON true
  JOIN workflow_folders s ON s.org_id = p.org_id AND s.system AND s.parent_id IS NULL
  JOIN workflow_folders f ON f.parent_id = s.id AND lower(f.name) = lower(left(btrim(p.name), 100))
 WHERE p.trust = 'built_in' AND w.id = e.id::uuid AND w.org_id = p.org_id AND w.system;
