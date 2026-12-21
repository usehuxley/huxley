-- sc-204: knowledge visibility "public" behaved exactly like "clients"
-- (the portal shows both to the organization's contacts), so it is merged
-- into "clients".
UPDATE kb_articles SET visibility = 'clients' WHERE visibility = 'public';
UPDATE kb_templates SET visibility = 'clients' WHERE visibility = 'public';

ALTER TABLE kb_articles DROP CONSTRAINT kb_articles_visibility_check;
ALTER TABLE kb_articles ADD CONSTRAINT kb_articles_visibility_check
    CHECK (visibility IN ('internal', 'clients'));
ALTER TABLE kb_templates DROP CONSTRAINT kb_templates_visibility_check;
ALTER TABLE kb_templates ADD CONSTRAINT kb_templates_visibility_check
    CHECK (visibility IN ('internal', 'clients'));
