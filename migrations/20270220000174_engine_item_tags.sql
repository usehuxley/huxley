-- Tags on the workflow engine's items (workflows, forms, scripts, snippets,
-- datasets): rows in entity_tags with those entity types. entity_tags has no
-- foreign key to the item, so deleting an item removes its tags here.

CREATE FUNCTION huxley_drop_entity_tags() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM entity_tags WHERE entity_type = TG_ARGV[0] AND entity_id = OLD.id;
    RETURN OLD;
END
$$;

CREATE TRIGGER workflows_drop_tags AFTER DELETE ON workflows
    FOR EACH ROW EXECUTE FUNCTION huxley_drop_entity_tags('workflow');
CREATE TRIGGER forms_drop_tags AFTER DELETE ON forms
    FOR EACH ROW EXECUTE FUNCTION huxley_drop_entity_tags('form');
CREATE TRIGGER scripts_drop_tags AFTER DELETE ON scripts
    FOR EACH ROW EXECUTE FUNCTION huxley_drop_entity_tags('script');
CREATE TRIGGER snippets_drop_tags AFTER DELETE ON snippets
    FOR EACH ROW EXECUTE FUNCTION huxley_drop_entity_tags('snippet');
CREATE TRIGGER datasets_drop_tags AFTER DELETE ON datasets
    FOR EACH ROW EXECUTE FUNCTION huxley_drop_entity_tags('dataset');
