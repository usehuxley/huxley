-- Folders for forms, scripts and datasets too, not just workflows: one
-- table with a kind. Each kind has its own tree, its own System folder for
-- built-in packs' items (with a subfolder per pack), and its own
-- permissions (checked by the API).

ALTER TABLE workflow_folders RENAME TO folders;
ALTER TABLE folders ADD COLUMN kind text NOT NULL DEFAULT 'workflow'
    CHECK (kind IN ('workflow', 'form', 'script', 'dataset'));
ALTER TABLE folders ALTER COLUMN kind DROP DEFAULT;
ALTER TABLE folders RENAME CONSTRAINT workflow_folders_pkey TO folders_pkey;
ALTER TABLE folders RENAME CONSTRAINT workflow_folders_name_check TO folders_name_check;
ALTER TABLE folders RENAME CONSTRAINT workflow_folders_org_id_fkey TO folders_org_id_fkey;
ALTER TABLE folders RENAME CONSTRAINT workflow_folders_parent_id_fkey TO folders_parent_id_fkey;
ALTER TABLE folders RENAME CONSTRAINT workflow_folders_created_by_fkey TO folders_created_by_fkey;
ALTER POLICY workflow_folders_all ON folders RENAME TO folders_all;

-- Names are unique among siblings (any case), per kind; one System folder
-- per organization and kind.
DROP INDEX workflow_folders_name;
CREATE UNIQUE INDEX folders_name
    ON folders (org_id, kind, COALESCE(parent_id, '00000000-0000-0000-0000-000000000000'), lower(name));
DROP INDEX workflow_folders_system;
CREATE UNIQUE INDEX folders_system ON folders (org_id, kind) WHERE system AND parent_id IS NULL;
ALTER INDEX workflow_folders_parent RENAME TO folders_parent;

-- system: installed from a built-in pack (kept in its System folder).
ALTER TABLE forms
    ADD COLUMN folder_id uuid REFERENCES folders (id) ON DELETE SET NULL,
    ADD COLUMN system boolean NOT NULL DEFAULT false;
CREATE INDEX forms_folder ON forms (folder_id);
ALTER TABLE scripts
    ADD COLUMN folder_id uuid REFERENCES folders (id) ON DELETE SET NULL,
    ADD COLUMN system boolean NOT NULL DEFAULT false;
CREATE INDEX scripts_folder ON scripts (folder_id);
ALTER TABLE datasets
    ADD COLUMN folder_id uuid REFERENCES folders (id) ON DELETE SET NULL,
    ADD COLUMN system boolean NOT NULL DEFAULT false;
CREATE INDEX datasets_folder ON datasets (folder_id);

-- Forms, scripts and datasets already installed from built-in packs go into
-- System / <pack name> of their kind.
CREATE TEMP TABLE built_in_items ON COMMIT DROP AS
SELECT p.org_id, left(btrim(p.name), 100) AS pack, k.kind, e.id::uuid AS id
  FROM pack_installs p
  CROSS JOIN (VALUES ('form', 'forms'), ('script', 'scripts'), ('dataset', 'datasets')) AS k (kind, items)
  JOIN jsonb_each_text(COALESCE(p.items -> k.items, '{}')) AS e (key, id) ON true
 WHERE p.trust = 'built_in' AND btrim(p.name) <> '';

UPDATE forms i SET system = true FROM built_in_items b WHERE b.kind = 'form' AND i.id = b.id AND i.org_id = b.org_id;
UPDATE scripts i SET system = true FROM built_in_items b WHERE b.kind = 'script' AND i.id = b.id AND i.org_id = b.org_id;
UPDATE datasets i SET system = true FROM built_in_items b WHERE b.kind = 'dataset' AND i.id = b.id AND i.org_id = b.org_id;

INSERT INTO folders (id, org_id, kind, name, system)
SELECT gen_random_uuid(), org_id, kind, 'System', true
  FROM built_in_items GROUP BY org_id, kind
ON CONFLICT DO NOTHING;

INSERT INTO folders (id, org_id, kind, parent_id, name, system)
SELECT gen_random_uuid(), b.org_id, b.kind, s.id, b.pack, true
  FROM (SELECT DISTINCT org_id, kind, pack FROM built_in_items) b
  JOIN folders s ON s.org_id = b.org_id AND s.kind = b.kind AND s.system AND s.parent_id IS NULL
ON CONFLICT DO NOTHING;

CREATE TEMP TABLE built_in_filed ON COMMIT DROP AS
SELECT b.kind, b.id, f.id AS folder_id
  FROM built_in_items b
  JOIN folders s ON s.org_id = b.org_id AND s.kind = b.kind AND s.system AND s.parent_id IS NULL
  JOIN folders f ON f.parent_id = s.id AND lower(f.name) = lower(b.pack);

UPDATE forms i SET folder_id = f.folder_id FROM built_in_filed f WHERE f.kind = 'form' AND i.id = f.id;
UPDATE scripts i SET folder_id = f.folder_id FROM built_in_filed f WHERE f.kind = 'script' AND i.id = f.id;
UPDATE datasets i SET folder_id = f.folder_id FROM built_in_filed f WHERE f.kind = 'dataset' AND i.id = f.id;
