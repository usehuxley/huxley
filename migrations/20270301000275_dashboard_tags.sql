-- Tags on shared dashboards (entity type `dashboard`, ADR-134, sc-172), like
-- the other library items: dropped with the dashboard. Personal dashboards
-- take no tags (they're their owner's alone, like folders and projects).

CREATE TRIGGER dashboards_drop_tags AFTER DELETE ON dashboards
    FOR EACH ROW EXECUTE FUNCTION huxley_drop_entity_tags('dashboard');
