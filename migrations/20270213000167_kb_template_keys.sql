-- Knowledge templates get a key, unique at their organization, so packs
-- can ship them and workflows (core.kb.template, core.kb.draft) can name
-- them. Existing templates get one from their name. Templates also record
-- the pack they came from, and their version then, so an upgrade review
-- can tell whether they were changed here since.

ALTER TABLE kb_templates ADD COLUMN key text;

WITH slugs AS (
    SELECT id, org_id,
           left('t-' || nullif(btrim(regexp_replace(lower(name), '[^a-z0-9]+', '-', 'g'), '-'), ''), 60) AS raw
      FROM kb_templates
), cleaned AS (
    -- Drop the "t-" prefix when the slug already starts with a letter.
    SELECT id, org_id,
           CASE WHEN substr(raw, 3, 1) ~ '[a-z]' THEN substr(raw, 3) ELSE coalesce(raw, 't') END AS slug
      FROM slugs
), numbered AS (
    SELECT id, slug, row_number() OVER (PARTITION BY org_id, slug ORDER BY id) AS n FROM cleaned
)
UPDATE kb_templates t
   SET key = CASE WHEN n.n = 1 THEN n.slug ELSE n.slug || '-' || n.n END
  FROM numbered n
 WHERE n.id = t.id;

ALTER TABLE kb_templates
    ALTER COLUMN key SET NOT NULL,
    ADD CONSTRAINT kb_templates_key_format CHECK (key ~ '^[a-z][a-z0-9-]{0,63}$'),
    -- { "key", "name", "version" } of the pack that installed it.
    ADD COLUMN pack jsonb,
    -- The template's version when the pack last installed it.
    ADD COLUMN pack_version integer;
CREATE UNIQUE INDEX kb_templates_key ON kb_templates (org_id, key);
