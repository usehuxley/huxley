-- Links a controller's API reported (UniFi, Meraki: sc-408), told apart
-- from ones a collector saw over LLDP, CDP or a forwarding table.
ALTER TABLE network_links DROP CONSTRAINT network_links_via_check;
ALTER TABLE network_links ADD CONSTRAINT network_links_via_check
    CHECK (via IN ('lldp', 'cdp', 'fdb', 'api'));
