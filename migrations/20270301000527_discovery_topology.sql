-- Network discovery topology (ADR-158 slice D6): links are read and pruned
-- per organization, and discovery's own CMDB relationships are found per
-- organization when they're mirrored.
CREATE INDEX network_links_org_seen ON network_links (org_id, last_seen);
CREATE INDEX cmdb_relationships_source ON cmdb_relationships (org_id, source)
    WHERE source IS NOT NULL;
