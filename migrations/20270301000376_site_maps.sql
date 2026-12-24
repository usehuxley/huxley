-- Site maps (sc-259): where each site is, and the instance's map settings.
--
-- A site's location is found from its address by a geocoder (OpenStreetMap's
-- Nominatim unless the operator points elsewhere), or set by hand. Geocoding
-- happens in the background after a save, at most one request a second for
-- the whole instance (crm_map_settings.last_geocode_at).

ALTER TABLE crm_sites
    ADD COLUMN latitude         double precision CHECK (latitude BETWEEN -90 AND 90),
    ADD COLUMN longitude        double precision CHECK (longitude BETWEEN -180 AND 180),
    -- 'address': found from the address (when geocoding is on); 'manual':
    -- typed in or picked on the map, kept when the address changes.
    ADD COLUMN location_source  text NOT NULL DEFAULT 'address'
                                CHECK (location_source IN ('address', 'manual')),
    -- For 'address' sites: NULL (nothing to look up, or geocoding off),
    -- 'pending', 'found', 'not_found' or 'failed' (gave up after retries).
    ADD COLUMN geocode_status   text CHECK (geocode_status IN ('pending', 'found', 'not_found', 'failed')),
    ADD COLUMN geocode_attempts integer NOT NULL DEFAULT 0,
    -- A pending lookup waits until then (backoff after an error).
    ADD COLUMN geocode_after    timestamptz,
    ADD COLUMN geocoded_at      timestamptz,
    ADD CONSTRAINT crm_sites_location_pair CHECK ((latitude IS NULL) = (longitude IS NULL));

CREATE INDEX crm_sites_geocode_pending ON crm_sites (geocode_after NULLS FIRST)
    WHERE geocode_status = 'pending' AND archived_at IS NULL;

-- One row: how maps are drawn and addresses looked up. Read by everyone who
-- sees a map (the tile server and attribution); changed in system scope by
-- people with crm:configure.
CREATE TABLE crm_map_settings (
    id                  boolean PRIMARY KEY DEFAULT true CHECK (id),
    -- Off: no maps anywhere, and nothing is looked up.
    enabled             boolean NOT NULL DEFAULT true,
    -- An XYZ raster tile URL with {z}, {x} and {y} (and optionally {s}).
    tile_url            text NOT NULL DEFAULT 'https://tile.openstreetmap.org/{z}/{x}/{y}.png'
                        CHECK (length(tile_url) <= 500),
    tile_subdomains     text NOT NULL DEFAULT 'abc' CHECK (tile_subdomains ~ '^[a-z0-9]{0,10}$'),
    attribution         text NOT NULL DEFAULT '© OpenStreetMap contributors'
                        CHECK (length(attribution) <= 200),
    attribution_url     text DEFAULT 'https://www.openstreetmap.org/copyright'
                        CHECK (length(attribution_url) <= 500),
    -- Off: locations are only set by hand, and no address leaves Huxley.
    geocoding_enabled   boolean NOT NULL DEFAULT true,
    -- A Nominatim-compatible /search endpoint. May carry a query string
    -- (an API key for a commercial one).
    geocoder_url        text NOT NULL DEFAULT 'https://nominatim.openstreetmap.org/search'
                        CHECK (length(geocoder_url) <= 500),
    -- When the instance last sent a geocoding request (the rate limit).
    last_geocode_at     timestamptz,
    updated_by          uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at          timestamptz NOT NULL DEFAULT now()
);
INSERT INTO crm_map_settings DEFAULT VALUES;

ALTER TABLE crm_map_settings ENABLE ROW LEVEL SECURITY;
CREATE POLICY crm_map_settings_read ON crm_map_settings FOR SELECT TO huxley_app USING (true);
CREATE POLICY crm_map_settings_system ON crm_map_settings FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()))
    WITH CHECK ((SELECT huxley_scope_all()));

-- Sites that already have an address are looked up once (geocoding is on
-- by default).
UPDATE crm_sites SET geocode_status = 'pending'
 WHERE archived_at IS NULL
   AND (address_line1 IS NOT NULL OR city IS NOT NULL OR postal_code IS NOT NULL);
