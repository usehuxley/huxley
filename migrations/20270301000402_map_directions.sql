-- Site maps follow-ups (sc-295): a directions link on each site. A URL
-- template with {lat} and {lon}; NULL shows no link.
ALTER TABLE crm_map_settings
    ADD COLUMN directions_url text
        DEFAULT 'https://www.openstreetmap.org/directions?to={lat}%2C{lon}'
        CHECK (length(directions_url) <= 500);
