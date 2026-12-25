-- Client map follow-ups (sc-308): a client's own directions link, for
-- clients that use a different maps app. A URL template with {lat} and
-- {lon}, like crm_map_settings.directions_url; NULL uses that one.
ALTER TABLE crm_companies
    ADD COLUMN directions_url text CHECK (length(directions_url) <= 500);
