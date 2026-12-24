//! Site maps (sc-259): the instance's map settings and the bookkeeping of
//! looking site addresses up (geocoding).
//!
//! Maps are drawn in the browser from an XYZ raster tile server
//! (OpenStreetMap's by default). Addresses are turned into coordinates by a
//! Nominatim-compatible geocoder (OpenStreetMap's Nominatim by default) in
//! the background after a site is saved, at most one request a second for
//! the whole instance, and the result is kept on the site. Geocoding can be
//! turned off: locations are then only set by hand, and no address leaves
//! Huxley. The HTTP call itself is the engine's (huxley-engine `geocode`),
//! which applies the egress policy.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{CrmError, CrmResult, text};

/// OpenStreetMap's tile server.
pub const DEFAULT_TILE_URL: &str = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";
pub const DEFAULT_ATTRIBUTION: &str = "© OpenStreetMap contributors";
pub const DEFAULT_ATTRIBUTION_URL: &str = "https://www.openstreetmap.org/copyright";
/// OpenStreetMap's Nominatim.
pub const DEFAULT_GEOCODER_URL: &str = "https://nominatim.openstreetmap.org/search";
/// OpenStreetMap's directions, to the site.
pub const DEFAULT_DIRECTIONS_URL: &str =
    "https://www.openstreetmap.org/directions?to={lat}%2C{lon}";

/// The instance's map settings, as people who set them up see them.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MapSettings {
    /// Off: no maps anywhere, and nothing is looked up.
    pub enabled: bool,
    /// An XYZ raster tile URL with `{z}`, `{x}` and `{y}`, and optionally
    /// `{s}` (a subdomain) and `{r}` (`@2x` on high-density screens).
    pub tile_url: String,
    /// The letters `{s}` takes, e.g. `abc`.
    pub tile_subdomains: String,
    /// Shown in the map's corner, as the tile provider requires.
    pub attribution: String,
    /// Where the attribution links to.
    pub attribution_url: Option<String>,
    /// Off: locations are only set by hand.
    pub geocoding_enabled: bool,
    /// A Nominatim-compatible search endpoint. It may carry a query
    /// string, such as a commercial geocoder's key.
    pub geocoder_url: String,
    /// A site's directions link: a URL with `{lat}` and `{lon}`, e.g.
    /// `https://www.google.com/maps/dir/?api=1&destination={lat},{lon}`.
    /// `null`: no link.
    pub directions_url: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// What a page needs to draw a map (no geocoder details).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MapView {
    pub enabled: bool,
    pub tile_url: String,
    pub tile_subdomains: String,
    pub attribution: String,
    pub attribution_url: Option<String>,
    /// Whether saved addresses are looked up.
    pub geocoding: bool,
    /// A site's directions link, with `{lat}` and `{lon}` to fill in
    /// (`null`: none).
    pub directions_url: Option<String>,
}

impl From<MapSettings> for MapView {
    fn from(s: MapSettings) -> Self {
        Self {
            enabled: s.enabled,
            geocoding: s.enabled && s.geocoding_enabled,
            tile_url: s.tile_url,
            tile_subdomains: s.tile_subdomains,
            attribution: s.attribution,
            attribution_url: s.attribution_url,
            directions_url: s.directions_url,
        }
    }
}

/// New map settings.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MapSettingsInput {
    pub enabled: bool,
    pub tile_url: String,
    #[serde(default)]
    pub tile_subdomains: Option<String>,
    pub attribution: String,
    #[serde(default)]
    pub attribution_url: Option<String>,
    pub geocoding_enabled: bool,
    pub geocoder_url: String,
    /// Left out or empty: no directions link.
    #[serde(default)]
    pub directions_url: Option<String>,
}

/// How many sites are where in geocoding.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GeocodeCounts {
    pub pending: i64,
    pub found: i64,
    pub not_found: i64,
    pub failed: i64,
    pub manual: i64,
}

const SELECT: &str = "SELECT enabled, tile_url, tile_subdomains, attribution, attribution_url, \
    geocoding_enabled, geocoder_url, directions_url, updated_at FROM crm_map_settings";

pub async fn settings(conn: &mut PgConnection) -> CrmResult<MapSettings> {
    let found: Option<MapSettings> = sqlx::query_as(SELECT).fetch_optional(&mut *conn).await?;
    Ok(match found {
        Some(s) => s,
        None => MapSettings {
            enabled: true,
            tile_url: DEFAULT_TILE_URL.into(),
            tile_subdomains: "abc".into(),
            attribution: DEFAULT_ATTRIBUTION.into(),
            attribution_url: Some(DEFAULT_ATTRIBUTION_URL.into()),
            geocoding_enabled: true,
            geocoder_url: DEFAULT_GEOCODER_URL.into(),
            directions_url: Some(DEFAULT_DIRECTIONS_URL.into()),
            updated_at: OffsetDateTime::now_utc(),
        },
    })
}

/// Whether saved addresses should be looked up now.
pub(crate) async fn geocoding_on(conn: &mut PgConnection) -> CrmResult<bool> {
    let s = settings(conn).await?;
    Ok(s.enabled && s.geocoding_enabled)
}

/// Checks an http(s) URL of at most 500 characters, with no spaces, quotes
/// or semicolons (it ends up in a Content Security Policy).
fn check_http_url(field: &str, value: &str) -> CrmResult<url::Url> {
    let bad = |m: &str| CrmError::invalid(field, m);
    if value.chars().count() > 500 {
        return Err(bad("at most 500 characters"));
    }
    if value
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\'' | '"' | ';' | ',' | '\\'))
    {
        return Err(bad("a URL without spaces, quotes, commas or semicolons"));
    }
    let parsed = url::Url::parse(value).map_err(|_| bad("a full URL, starting https://"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(bad("an http or https URL"));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(bad("a URL without a user name or password"));
    }
    Ok(parsed)
}

/// The placeholders a tile URL may use.
const TILE_PLACEHOLDERS: &[&str] = &["{z}", "{x}", "{y}", "{s}", "{r}"];

/// Checks a tile URL template.
pub fn check_tile_url(value: &str) -> CrmResult<()> {
    let field = "tileUrl";
    for needed in ["{z}", "{x}", "{y}"] {
        if !value.contains(needed) {
            return Err(CrmError::invalid(
                field,
                "a tile URL with {z}, {x} and {y}, e.g. https://tile.openstreetmap.org/{z}/{x}/{y}.png",
            ));
        }
    }
    // Only the known placeholders, so the URL is a real one once they're
    // filled in.
    let mut filled = value.to_owned();
    for p in TILE_PLACEHOLDERS {
        filled = filled.replace(p, "a");
    }
    if filled.contains('{') || filled.contains('}') {
        return Err(CrmError::invalid(
            field,
            "only {z}, {x}, {y}, {s} and {r} can be used in a tile URL",
        ));
    }
    check_http_url(field, &filled)?;
    Ok(())
}

/// The origin tiles are loaded from, for the Content Security Policy's
/// `img-src`: `https://tile.openstreetmap.org`, or
/// `https://*.tile.example.com` when the host has `{s}` in it. `None` when
/// maps are off or the URL can't be used.
pub fn tile_origin(settings: &MapSettings) -> Option<String> {
    if !settings.enabled || check_tile_url(&settings.tile_url).is_err() {
        return None;
    }
    let (scheme, rest) = settings.tile_url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    // {s} may only be the host's first label: `{s}.tile.example.com`.
    // Any other placeholder in the host would allow any host.
    let (wildcard, bare) = match authority.strip_prefix("{s}.") {
        Some(bare) => (true, bare),
        None => (false, authority),
    };
    if bare.contains('{') {
        return None;
    }
    let parsed = url::Url::parse(&format!("{scheme}://{bare}/")).ok()?;
    let host = parsed.host_str()?;
    if wildcard && !host.contains('.') {
        return None;
    }
    let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
    let star = if wildcard { "*." } else { "" };
    Some(format!("{}://{star}{host}{port}", parsed.scheme()))
}

/// Checks a directions URL template: an http(s) URL with `{lat}` and
/// `{lon}` and no other placeholders.
pub fn check_directions_url(value: &str) -> CrmResult<()> {
    let field = "directionsUrl";
    let bad = |m: &str| CrmError::invalid(field, m);
    if value.chars().count() > 500 {
        return Err(bad("at most 500 characters"));
    }
    if !value.contains("{lat}") || !value.contains("{lon}") {
        return Err(bad(
            "a URL with {lat} and {lon}, e.g. https://www.openstreetmap.org/directions?to={lat}%2C{lon}",
        ));
    }
    let filled = value.replace("{lat}", "51.5").replace("{lon}", "-0.12");
    if filled.contains('{') || filled.contains('}') {
        return Err(bad("only {lat} and {lon} can be used in a directions URL"));
    }
    if filled
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\'' | '"' | '<' | '>' | '\\'))
    {
        return Err(bad("a URL without spaces or quotes"));
    }
    let parsed = url::Url::parse(&filled).map_err(|_| bad("a full URL, starting https://"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(bad("an http or https URL"));
    }
    Ok(())
}

fn check_input(input: &MapSettingsInput) -> CrmResult<MapSettingsInput> {
    let tile_url = input.tile_url.trim().to_owned();
    check_tile_url(&tile_url)?;
    let subdomains = input
        .tile_subdomains
        .as_deref()
        .map_or("abc", str::trim)
        .to_ascii_lowercase();
    if subdomains.len() > 10 || !subdomains.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(CrmError::invalid(
            "tileSubdomains",
            "up to 10 letters or digits, e.g. abc",
        ));
    }
    if tile_url.contains("{s}") && subdomains.is_empty() {
        return Err(CrmError::invalid(
            "tileSubdomains",
            "the tile URL uses {s}: give the subdomains it takes, e.g. abc",
        ));
    }
    let attribution = text("attribution", Some(&input.attribution), 200)?.ok_or_else(|| {
        CrmError::invalid(
            "attribution",
            "the tile provider's attribution, e.g. © OpenStreetMap contributors",
        )
    })?;
    if attribution.contains('\n') || attribution.contains('\r') {
        return Err(CrmError::invalid("attribution", "one line"));
    }
    let attribution_url = text("attributionUrl", input.attribution_url.as_deref(), 500)?;
    if let Some(u) = &attribution_url {
        check_http_url("attributionUrl", u)?;
    }
    let geocoder_url = input.geocoder_url.trim().to_owned();
    check_http_url("geocoderUrl", &geocoder_url)?;
    let directions_url = text("directionsUrl", input.directions_url.as_deref(), 500)?;
    if let Some(u) = &directions_url {
        check_directions_url(u)?;
    }
    Ok(MapSettingsInput {
        enabled: input.enabled,
        tile_url,
        tile_subdomains: Some(subdomains),
        attribution,
        attribution_url,
        geocoding_enabled: input.geocoding_enabled,
        geocoder_url,
        directions_url,
    })
}

/// Saves the map settings (system scope). Turning geocoding on, or
/// pointing it at another geocoder, looks up the sites that have an
/// address but no location found yet.
pub async fn update_settings(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &MapSettingsInput,
) -> CrmResult<MapSettings> {
    let c = check_input(input)?;
    let before = settings(conn).await?;
    sqlx::query(
        "INSERT INTO crm_map_settings (id, enabled, tile_url, tile_subdomains, attribution, \
                attribution_url, geocoding_enabled, geocoder_url, directions_url, updated_by, \
                updated_at) \
         VALUES (true, $1, $2, $3, $4, $5, $6, $7, $9, $8, now()) \
         ON CONFLICT (id) DO UPDATE SET enabled = $1, tile_url = $2, tile_subdomains = $3, \
                attribution = $4, attribution_url = $5, geocoding_enabled = $6, geocoder_url = $7, \
                directions_url = $9, updated_by = $8, updated_at = now()",
    )
    .bind(c.enabled)
    .bind(&c.tile_url)
    .bind(c.tile_subdomains.as_deref().unwrap_or("abc"))
    .bind(&c.attribution)
    .bind(&c.attribution_url)
    .bind(c.geocoding_enabled)
    .bind(&c.geocoder_url)
    .bind(ctx.actor.id())
    .bind(&c.directions_url)
    .execute(&mut *conn)
    .await?;
    let after = settings(conn).await?;
    let was_on = before.enabled && before.geocoding_enabled;
    let now_on = after.enabled && after.geocoding_enabled;
    if now_on && (!was_on || before.geocoder_url != after.geocoder_url) {
        queue_unlocated(conn, !was_on).await?;
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("map_settings.updated").details(json!({
            "enabled": after.enabled,
            "tileUrl": after.tile_url,
            "geocodingEnabled": after.geocoding_enabled,
            // The host only: the URL may carry a key.
            "geocoderHost": url::Url::parse(&after.geocoder_url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned)),
        })),
    )
    .await?;
    Ok(after)
}

/// Queues for lookup the address sites without a location found: those
/// never looked up (`all_unlooked`, after geocoding was off) and those
/// not found or given up on.
async fn queue_unlocated(conn: &mut PgConnection, all_unlooked: bool) -> CrmResult<u64> {
    Ok(sqlx::query(
        "UPDATE crm_sites SET geocode_status = 'pending', geocode_attempts = 0, geocode_after = NULL \
          WHERE archived_at IS NULL AND location_source = 'address' \
            AND (address_line1 IS NOT NULL OR city IS NOT NULL OR postal_code IS NOT NULL) \
            AND (geocode_status IN ('not_found', 'failed') \
                 OR ($1 AND geocode_status IS NULL AND latitude IS NULL))",
    )
    .bind(all_unlooked)
    .execute(conn)
    .await?
    .rows_affected())
}

/// Looks up again the sites whose address wasn't found or whose lookup
/// failed (system scope). Returns how many were queued.
pub async fn retry_unlocated(conn: &mut PgConnection, ctx: &RequestContext) -> CrmResult<u64> {
    if !geocoding_on(conn).await? {
        return Err(CrmError::invalid(
            "geocodingEnabled",
            "turn address lookup on first",
        ));
    }
    let queued = queue_unlocated(conn, true).await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("map_settings.relocated").details(json!({ "queued": queued })),
    )
    .await?;
    Ok(queued)
}

pub async fn counts(conn: &mut PgConnection) -> CrmResult<GeocodeCounts> {
    let row: (i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE geocode_status = 'pending'), \
                count(*) FILTER (WHERE geocode_status = 'found'), \
                count(*) FILTER (WHERE geocode_status = 'not_found'), \
                count(*) FILTER (WHERE geocode_status = 'failed'), \
                count(*) FILTER (WHERE location_source = 'manual') \
           FROM crm_sites WHERE archived_at IS NULL",
    )
    .fetch_one(conn)
    .await?;
    Ok(GeocodeCounts {
        pending: row.0,
        found: row.1,
        not_found: row.2,
        failed: row.3,
        manual: row.4,
    })
}

// --- The geocoder's bookkeeping (system scope, called by the engine). ---

/// A site waiting to be looked up.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PendingSite {
    pub id: Uuid,
    pub address_line1: Option<String>,
    pub city: Option<String>,
    pub region: Option<String>,
    pub postal_code: Option<String>,
    pub country: Option<String>,
    pub geocode_attempts: i32,
    /// What it's checked against when the answer is saved: the address
    /// mustn't have changed in between.
    pub version: i32,
}

impl PendingSite {
    /// The query parameters for a Nominatim `/search`: a free-form `q` of
    /// the first address line, city, region and postal code, limited to
    /// the site's country.
    pub fn nominatim_params(&self) -> Vec<(&'static str, String)> {
        let q = [
            self.address_line1.as_deref(),
            self.city.as_deref(),
            self.region.as_deref(),
            self.postal_code.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
        let mut params = vec![
            ("q", q),
            ("format", "jsonv2".to_owned()),
            ("limit", "1".to_owned()),
            ("addressdetails", "0".to_owned()),
        ];
        if let Some(country) = &self.country {
            params.push(("countrycodes", country.to_ascii_lowercase()));
        }
        params
    }

    /// A structured Nominatim `/search` (`street`, `city`, `state`,
    /// `postalcode`), tried when the free-form one finds nothing: a
    /// geocoder sometimes matches the parts where it can't match the whole
    /// line. `None` when there's no street, city or postal code.
    pub fn nominatim_structured_params(&self) -> Option<Vec<(&'static str, String)>> {
        let mut params: Vec<(&'static str, String)> = [
            ("street", self.address_line1.as_deref()),
            ("city", self.city.as_deref()),
            ("state", self.region.as_deref()),
            ("postalcode", self.postal_code.as_deref()),
        ]
        .into_iter()
        .filter_map(|(k, v)| {
            v.map(str::trim)
                .filter(|v| !v.is_empty())
                .map(|v| (k, v.to_owned()))
        })
        .collect();
        if !params
            .iter()
            .any(|(k, _)| matches!(*k, "street" | "city" | "postalcode"))
        {
            return None;
        }
        params.extend([
            ("format", "jsonv2".to_owned()),
            ("limit", "1".to_owned()),
            ("addressdetails", "0".to_owned()),
        ]);
        if let Some(country) = &self.country {
            params.push(("countrycodes", country.to_ascii_lowercase()));
        }
        Some(params)
    }
}

/// The first result's coordinates in a Nominatim answer (`[{"lat": "51.5",
/// "lon": "-0.12", …}]`), `None` when nothing was found. An answer of
/// another shape is an error.
pub fn parse_nominatim(body: &Json) -> Result<Option<(f64, f64)>, String> {
    let Json::Array(results) = body else {
        return Err("the geocoder didn't answer with a list of places".into());
    };
    let Some(first) = results.first() else {
        return Ok(None);
    };
    let number = |key: &str| -> Option<f64> {
        match first.get(key)? {
            Json::String(s) => s.parse().ok(),
            Json::Number(n) => n.as_f64(),
            _ => None,
        }
    };
    match (number("lat"), number("lon")) {
        (Some(lat), Some(lon))
            if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) =>
        {
            Ok(Some((lat, lon)))
        }
        _ => Err("the geocoder's answer has no usable lat and lon".into()),
    }
}

/// The geocoder to use, when geocoding is on.
pub async fn geocoder_url(conn: &mut PgConnection) -> CrmResult<Option<String>> {
    let s = settings(conn).await?;
    Ok((s.enabled && s.geocoding_enabled).then_some(s.geocoder_url))
}

/// The next site to look up, if any is due.
pub async fn next_pending(conn: &mut PgConnection) -> CrmResult<Option<PendingSite>> {
    Ok(sqlx::query_as(
        "SELECT id, address_line1, city, region, postal_code, country, geocode_attempts, version \
           FROM crm_sites \
          WHERE geocode_status = 'pending' AND archived_at IS NULL \
            AND (geocode_after IS NULL OR geocode_after <= now()) \
          ORDER BY geocode_after NULLS FIRST, updated_at \
          LIMIT 1 FOR UPDATE SKIP LOCKED",
    )
    .fetch_optional(conn)
    .await?)
}

/// Takes the instance's one-request-a-second slot: `false` when a request
/// went out less than `min_gap_ms` ago (by any process).
pub async fn take_slot(conn: &mut PgConnection, min_gap_ms: i64) -> CrmResult<bool> {
    Ok(sqlx::query(
        "UPDATE crm_map_settings SET last_geocode_at = clock_timestamp() \
          WHERE last_geocode_at IS NULL \
             OR last_geocode_at <= clock_timestamp() - make_interval(secs => $1::float8 / 1000)",
    )
    .bind(min_gap_ms)
    .execute(conn)
    .await?
    .rows_affected()
        > 0)
}

/// The lookup's outcome.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outcome {
    Found(f64, f64),
    NotFound,
    /// Try again later (a network error, a 429 or a 5xx).
    Error,
}

/// The most attempts before a site's lookup is given up on.
pub const MAX_ATTEMPTS: i32 = 6;

/// Saves a lookup's outcome, unless the site changed since it was read.
pub async fn record_outcome(
    conn: &mut PgConnection,
    site: &PendingSite,
    outcome: Outcome,
) -> CrmResult<()> {
    let guard = "WHERE id = $1 AND version = $2 AND geocode_status = 'pending'";
    match outcome {
        Outcome::Found(lat, lon) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE crm_sites SET latitude = $3, longitude = $4, geocode_status = 'found', \
                        geocoded_at = now(), geocode_after = NULL {guard}"
            )))
            .bind(site.id)
            .bind(site.version)
            .bind(lat)
            .bind(lon)
            .execute(conn)
            .await?;
        }
        Outcome::NotFound => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE crm_sites SET geocode_status = 'not_found', geocoded_at = now(), \
                        geocode_after = NULL {guard}"
            )))
            .bind(site.id)
            .bind(site.version)
            .execute(conn)
            .await?;
        }
        Outcome::Error => {
            let attempts = site.geocode_attempts + 1;
            // 2, 4, 8 … minutes.
            let wait_minutes = 2_i64.pow(attempts.clamp(1, 8).cast_unsigned());
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE crm_sites SET geocode_attempts = $3, \
                        geocode_status = CASE WHEN $3 >= $5 THEN 'failed' ELSE 'pending' END, \
                        geocode_after = now() + make_interval(mins => $4::int) {guard}"
            )))
            .bind(site.id)
            .bind(site.version)
            .bind(attempts)
            .bind(wait_minutes)
            .bind(MAX_ATTEMPTS)
            .execute(conn)
            .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_tiles(url: &str) -> MapSettings {
        MapSettings {
            enabled: true,
            tile_url: url.into(),
            tile_subdomains: "abc".into(),
            attribution: DEFAULT_ATTRIBUTION.into(),
            attribution_url: None,
            geocoding_enabled: true,
            geocoder_url: DEFAULT_GEOCODER_URL.into(),
            directions_url: None,
            updated_at: OffsetDateTime::now_utc(),
        }
    }

    #[test]
    fn tile_origins_for_the_content_security_policy() {
        let origin = |u: &str| tile_origin(&with_tiles(u));
        assert_eq!(
            origin(DEFAULT_TILE_URL).as_deref(),
            Some("https://tile.openstreetmap.org")
        );
        assert_eq!(
            origin("https://{s}.tile.example.com/{z}/{x}/{y}{r}.png").as_deref(),
            Some("https://*.tile.example.com")
        );
        assert_eq!(
            origin("http://tiles.lan:8080/styles/basic/{z}/{x}/{y}.png?key=abc").as_deref(),
            Some("http://tiles.lan:8080")
        );
        // A placeholder anywhere else in the host would allow any host.
        assert_eq!(origin("https://{z}.example.com/{x}/{y}.png"), None);
        assert_eq!(origin("https://a{s}.example.com/{z}/{x}/{y}.png"), None);
        assert_eq!(origin("https://{s}/{z}/{x}/{y}.png"), None);
        // No CSP injection.
        assert_eq!(
            origin("https://example.com;script-src *;/{z}/{x}/{y}.png"),
            None
        );
        assert_eq!(origin("https://exa mple.com/{z}/{x}/{y}.png"), None);
        let mut off = with_tiles(DEFAULT_TILE_URL);
        off.enabled = false;
        assert_eq!(tile_origin(&off), None);
    }

    #[test]
    fn directions_urls_are_checked() {
        assert!(check_directions_url(DEFAULT_DIRECTIONS_URL).is_ok());
        assert!(
            check_directions_url("https://www.google.com/maps/dir/?api=1&destination={lat},{lon}")
                .is_ok()
        );
        assert!(check_directions_url("https://maps.example.com/?q={lat}").is_err());
        assert!(check_directions_url("https://maps.example.com/{lat}/{lon}/{z}").is_err());
        assert!(check_directions_url("javascript:alert({lat},{lon})").is_err());
        assert!(check_directions_url("https://maps.example.com/\"{lat},{lon}").is_err());
    }

    #[test]
    fn tile_urls_are_checked() {
        assert!(check_tile_url(DEFAULT_TILE_URL).is_ok());
        assert!(check_tile_url("https://tile.example.com/{z}/{x}.png").is_err());
        assert!(check_tile_url("https://tile.example.com/{z}/{x}/{y}/{q}.png").is_err());
        assert!(check_tile_url("ftp://tile.example.com/{z}/{x}/{y}.png").is_err());
        assert!(check_tile_url("javascript:alert(1)//{z}/{x}/{y}").is_err());
        assert!(check_tile_url("https://user:pw@tile.example.com/{z}/{x}/{y}.png").is_err());
    }

    #[test]
    fn nominatim_queries_and_answers() {
        let site = PendingSite {
            id: Uuid::nil(),
            address_line1: Some("10 Downing Street".into()),
            city: Some("London".into()),
            region: None,
            postal_code: Some("SW1A 2AA".into()),
            country: Some("GB".into()),
            geocode_attempts: 0,
            version: 1,
        };
        let params = site.nominatim_params();
        assert_eq!(
            params[0],
            ("q", "10 Downing Street, London, SW1A 2AA".into())
        );
        assert!(params.contains(&("countrycodes", "gb".into())));
        assert!(params.contains(&("limit", "1".into())));
        // The fallback asks by parts.
        let parts = site.nominatim_structured_params().unwrap();
        assert!(parts.contains(&("street", "10 Downing Street".into())));
        assert!(parts.contains(&("city", "London".into())));
        assert!(parts.contains(&("postalcode", "SW1A 2AA".into())));
        assert!(parts.contains(&("countrycodes", "gb".into())));
        assert!(!parts.iter().any(|(k, _)| *k == "q" || *k == "state"));
        let region_only = PendingSite {
            address_line1: None,
            city: None,
            postal_code: None,
            region: Some("Kent".into()),
            ..site.clone()
        };
        assert_eq!(region_only.nominatim_structured_params(), None);

        assert_eq!(
            parse_nominatim(&json!([{ "lat": "51.5033", "lon": "-0.1276", "name": "x" }])).unwrap(),
            Some((51.5033, -0.1276))
        );
        assert_eq!(parse_nominatim(&json!([])).unwrap(), None);
        assert!(parse_nominatim(&json!({ "error": "nope" })).is_err());
        assert!(parse_nominatim(&json!([{ "lat": "200", "lon": "0" }])).is_err());
    }
}
