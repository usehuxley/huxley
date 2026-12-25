//! Sites: a company's locations, with their timezone and opening hours
//! (later the basis of SLA business hours).

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{CrmError, CrmResult, text};

pub const DAYS: &[&str] = &["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    pub id: Uuid,
    pub org_id: Uuid,
    pub name: String,
    pub address_line1: Option<String>,
    pub address_line2: Option<String>,
    pub city: Option<String>,
    pub region: Option<String>,
    pub postal_code: Option<String>,
    /// ISO 3166-1 alpha-2, e.g. `GB`.
    pub country: Option<String>,
    /// IANA timezone, e.g. `Europe/London`.
    pub timezone: String,
    /// Opening hours per weekday: `{"mon": [["09:00", "17:00"]], …}`. A
    /// missing day is closed.
    #[schema(value_type = std::collections::HashMap<String, Vec<Vec<String>>>)]
    pub hours: Json,
    pub phone: Option<String>,
    pub is_primary: bool,
    /// Where the site is on a map, once known.
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    /// `address`: found from the address (when address lookup is on);
    /// `manual`: typed in or picked on the map.
    #[schema(value_type = LocationSource)]
    pub location_source: String,
    /// For `address` sites: `pending`, `found`, `not_found` or `failed`;
    /// `null` when there's nothing to look up or lookup is off.
    pub geocode_status: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub geocoded_at: Option<OffsetDateTime>,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub custom_fields: Json,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub archived_at: Option<OffsetDateTime>,
}

/// How a site's location is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LocationSource {
    /// Found from the address, when address lookup is on (Settings → Maps).
    Address,
    /// `latitude` and `longitude` as given.
    Manual,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SiteInput {
    pub name: String,
    #[serde(default)]
    pub address_line1: Option<String>,
    #[serde(default)]
    pub address_line2: Option<String>,
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub postal_code: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    /// IANA timezone; defaults to UTC.
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, Vec<Vec<String>>>>)]
    pub hours: Option<Json>,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub is_primary: bool,
    /// How the location is set. Left out: as it was (from the address,
    /// for a new site).
    #[serde(default)]
    pub location_source: Option<LocationSource>,
    /// With `locationSource: manual`.
    #[serde(default)]
    pub latitude: Option<f64>,
    /// With `locationSource: manual`.
    #[serde(default)]
    pub longitude: Option<f64>,
    /// The version you read (updates only).
    #[serde(default)]
    pub version: Option<i32>,
}

const SELECT: &str = "SELECT id, org_id, name, address_line1, address_line2, city, region, postal_code, \
    country, timezone, hours, phone, is_primary, latitude, longitude, location_source, \
    geocode_status, geocoded_at, custom_fields, version, created_at, updated_at, archived_at \
    FROM crm_sites";

/// `HH:MM`, 00:00 to 24:00.
fn minutes(value: &Json) -> Option<u32> {
    let text = value.as_str()?;
    let (h, m) = text.split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (m < 60 && (h < 24 || (h == 24 && m == 0))).then_some(h * 60 + m)
}

/// Checks opening hours: known weekdays, each a list of `[open, close]`
/// ranges in order that don't overlap.
pub fn check_hours(hours: &Json) -> CrmResult<Json> {
    let bad = |message: String| CrmError::invalid("hours", message);
    let Json::Object(days) = hours else {
        return Err(bad("an object of weekdays".into()));
    };
    let mut out = Map::new();
    for (day, ranges) in days {
        if !DAYS.contains(&day.as_str()) {
            return Err(bad(format!(
                "{day:?} isn't a weekday ({})",
                DAYS.join(", ")
            )));
        }
        let Json::Array(ranges) = ranges else {
            return Err(bad(format!("{day}: a list of [open, close] times")));
        };
        let mut last = 0;
        for range in ranges {
            let (Some(open), Some(close)) = (
                range.get(0).and_then(minutes),
                range.get(1).and_then(minutes),
            ) else {
                return Err(bad(format!(
                    "{day}: times are HH:MM, as [\"09:00\", \"17:00\"]"
                )));
            };
            if open >= close || open < last || range.as_array().map_or(0, Vec::len) != 2 {
                return Err(bad(format!(
                    "{day}: each range opens before it closes, after the one before"
                )));
            }
            last = close;
        }
        if !ranges.is_empty() {
            out.insert(day.clone(), Json::Array(ranges.clone()));
        }
    }
    Ok(Json::Object(out))
}

struct Checked {
    name: String,
    line1: Option<String>,
    line2: Option<String>,
    city: Option<String>,
    region: Option<String>,
    postal_code: Option<String>,
    country: Option<String>,
    timezone: String,
    hours: Json,
    phone: Option<String>,
}

fn check(input: &SiteInput) -> CrmResult<Checked> {
    let name = text("name", Some(&input.name), 200)?
        .ok_or_else(|| CrmError::invalid("name", "a site needs a name"))?;
    let country = text("country", input.country.as_deref(), 2)?.map(|c| c.to_uppercase());
    if let Some(code) = &country
        && !(code.len() == 2 && code.chars().all(|c| c.is_ascii_uppercase()))
    {
        return Err(CrmError::invalid(
            "country",
            "a two-letter ISO country code, e.g. GB",
        ));
    }
    let timezone = text("timezone", input.timezone.as_deref(), 64)?.unwrap_or_else(|| "UTC".into());
    if jiff::tz::TimeZone::get(&timezone).is_err() {
        return Err(CrmError::invalid(
            "timezone",
            format!("{timezone:?} isn't a timezone; use a name like Europe/London"),
        ));
    }
    Ok(Checked {
        name,
        line1: text("addressLine1", input.address_line1.as_deref(), 200)?,
        line2: text("addressLine2", input.address_line2.as_deref(), 200)?,
        city: text("city", input.city.as_deref(), 100)?,
        region: text("region", input.region.as_deref(), 100)?,
        postal_code: text("postalCode", input.postal_code.as_deref(), 20)?,
        country,
        timezone,
        hours: check_hours(input.hours.as_ref().unwrap_or(&json!({})))?,
        phone: text("phone", input.phone.as_deref(), 50)?,
    })
}

/// A site's location after a save.
#[derive(Debug, Clone, PartialEq)]
struct Located {
    /// Leave the location as it is (an address site whose address didn't
    /// change).
    keep: bool,
    source: &'static str,
    latitude: Option<f64>,
    longitude: Option<f64>,
    status: Option<&'static str>,
}

fn coordinate(field: &str, value: Option<f64>, limit: f64) -> CrmResult<f64> {
    match value {
        Some(v) if v.is_finite() && (-limit..=limit).contains(&v) => Ok(v),
        Some(_) => Err(CrmError::invalid(
            field,
            format!("between -{limit} and {limit}"),
        )),
        None => Err(CrmError::invalid(
            field,
            "a location set by hand needs a latitude and a longitude",
        )),
    }
}

/// Works out the location: set by hand, or from the address. A changed
/// address (or a switch back from a hand-set location) forgets the old
/// location and, with address lookup on (`geocoding`), queues a lookup.
fn locate(
    input: &SiteInput,
    c: &Checked,
    before: Option<&Site>,
    geocoding: bool,
) -> CrmResult<Located> {
    let was_manual = before.is_some_and(|b| b.location_source == "manual");
    let source = input.location_source.unwrap_or(if was_manual {
        LocationSource::Manual
    } else {
        LocationSource::Address
    });
    if source == LocationSource::Manual {
        let (lat, lon) = match (input.latitude, input.longitude, before) {
            // Kept as it was.
            (None, None, Some(b)) if was_manual && input.location_source.is_none() => {
                (b.latitude, b.longitude)
            }
            (lat, lon, _) => (
                Some(coordinate("latitude", lat, 90.0)?),
                Some(coordinate("longitude", lon, 180.0)?),
            ),
        };
        return Ok(Located {
            keep: false,
            source: "manual",
            latitude: lat,
            longitude: lon,
            status: None,
        });
    }
    let changed = before.is_none_or(|b| {
        was_manual
            || b.address_line1 != c.line1
            || b.city != c.city
            || b.region != c.region
            || b.postal_code != c.postal_code
            || b.country != c.country
    });
    let has_address = c.line1.is_some() || c.city.is_some() || c.postal_code.is_some();
    // An address never looked up (saved while lookup was off) is looked up
    // on its next save.
    let never_looked_up =
        before.is_some_and(|b| b.geocode_status.is_none() && b.latitude.is_none());
    let changed = changed || (never_looked_up && has_address && geocoding);
    Ok(Located {
        keep: !changed,
        source: "address",
        latitude: None,
        longitude: None,
        status: (has_address && geocoding).then_some("pending"),
    })
}

/// A located site on the all-clients map (sc-295).
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MappedSite {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub name: String,
    pub address_line1: Option<String>,
    pub city: Option<String>,
    pub region: Option<String>,
    pub postal_code: Option<String>,
    pub country: Option<String>,
    pub is_primary: bool,
    pub latitude: f64,
    pub longitude: f64,
    /// The client's own directions link, if it has one (sc-308): use it
    /// instead of the one in Settings → Maps.
    pub directions_url: Option<String>,
}

/// The clients' sites with a place on the map, and how many have none yet.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SiteMap {
    pub sites: Vec<MappedSite>,
    /// Active sites with no location yet.
    pub unlocated: i64,
    /// More than [`MAP_LIMIT`] are located: the rest aren't listed.
    pub truncated: bool,
}

/// The most sites one map shows (pins are clustered, sc-308).
pub const MAP_LIMIT: i64 = 20_000;

/// The active sites of the active client organizations visible in the
/// caller's transaction (its scope), for one map: those with a location,
/// by client, primary first.
pub async fn client_map(conn: &mut PgConnection) -> CrmResult<SiteMap> {
    let mut sites: Vec<MappedSite> = sqlx::query_as(
        "SELECT s.id, s.org_id, o.name AS org_name, s.name, s.address_line1, s.city, s.region, \
                s.postal_code, s.country, s.is_primary, s.latitude, s.longitude, c.directions_url \
           FROM crm_sites s JOIN organizations o ON o.id = s.org_id \
           LEFT JOIN crm_companies c ON c.org_id = s.org_id \
          WHERE s.archived_at IS NULL AND o.status = 'active' AND o.kind = 'client' \
            AND s.latitude IS NOT NULL AND s.longitude IS NOT NULL \
          ORDER BY lower(o.name), s.is_primary DESC, lower(s.name) LIMIT $1",
    )
    .bind(MAP_LIMIT + 1)
    .fetch_all(&mut *conn)
    .await?;
    let truncated = sites.len() > usize::try_from(MAP_LIMIT).unwrap_or(usize::MAX);
    sites.truncate(usize::try_from(MAP_LIMIT).unwrap_or(usize::MAX));
    let unlocated: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM crm_sites s JOIN organizations o ON o.id = s.org_id \
          WHERE s.archived_at IS NULL AND o.status = 'active' AND o.kind = 'client' \
            AND s.latitude IS NULL",
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(SiteMap {
        sites,
        unlocated,
        truncated,
    })
}

/// The organization's sites, primary first, then by name.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    include_archived: bool,
) -> CrmResult<Vec<Site>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE org_id = $1 AND ($2 OR archived_at IS NULL) \
          ORDER BY is_primary DESC, lower(name)"
    )))
    .bind(org_id)
    .bind(include_archived)
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> CrmResult<Site> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(CrmError::NotFound)
}

/// Makes `id` the organization's only primary site.
async fn take_primary(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> CrmResult<()> {
    sqlx::query(
        "UPDATE crm_sites SET is_primary = false WHERE org_id = $1 AND id <> $2 AND is_primary",
    )
    .bind(org_id)
    .bind(id)
    .execute(conn)
    .await?;
    Ok(())
}

async fn record(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    site: &Site,
    action: &str,
) -> CrmResult<()> {
    audit::record(
        conn,
        ctx,
        AuditRecord::new(action)
            .org(site.org_id)
            .target("site", site.id)
            .details(json!({ "name": site.name })),
    )
    .await?;
    outbox::emit(
        conn,
        DomainEvent {
            event_type: action,
            org_id: Some(site.org_id),
            subject_type: "site",
            subject_id: site.id,
            payload: json!({ "name": site.name, "timezone": site.timezone }),
        },
    )
    .await?;
    Ok(())
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &SiteInput,
) -> CrmResult<Site> {
    let c = check(input)?;
    let geocoding = crate::maps::geocoding_on(conn).await?;
    let at = locate(input, &c, None, geocoding)?;
    let id = huxley_core::new_id();
    // The first site of an organization is its primary one.
    let first: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT 1 FROM crm_sites WHERE org_id = $1 AND archived_at IS NULL)",
    )
    .bind(org_id)
    .fetch_one(&mut *conn)
    .await?;
    let primary = input.is_primary || first;
    if primary {
        take_primary(conn, org_id, id).await?;
    }
    sqlx::query(
        "INSERT INTO crm_sites (id, org_id, name, address_line1, address_line2, city, region, \
                                postal_code, country, timezone, hours, phone, is_primary, \
                                location_source, latitude, longitude, geocode_status) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
    )
    .bind(id)
    .bind(org_id)
    .bind(&c.name)
    .bind(&c.line1)
    .bind(&c.line2)
    .bind(&c.city)
    .bind(&c.region)
    .bind(&c.postal_code)
    .bind(&c.country)
    .bind(&c.timezone)
    .bind(&c.hours)
    .bind(&c.phone)
    .bind(primary)
    .bind(at.source)
    .bind(at.latitude)
    .bind(at.longitude)
    .bind(at.status)
    .execute(&mut *conn)
    .await?;
    let site = get(conn, id).await?;
    record(conn, ctx, &site, "site.created").await?;
    Ok(site)
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &SiteInput,
) -> CrmResult<Site> {
    let c = check(input)?;
    let before = get(conn, id).await?;
    let geocoding = crate::maps::geocoding_on(conn).await?;
    let at = locate(input, &c, Some(&before), geocoding)?;
    let version = input.version.unwrap_or(-1);
    if before.version != version {
        return Err(CrmError::VersionConflict);
    }
    if input.is_primary {
        take_primary(conn, before.org_id, id).await?;
    }
    let changed = sqlx::query(
        "UPDATE crm_sites SET name = $3, address_line1 = $4, address_line2 = $5, city = $6, region = $7, \
                postal_code = $8, country = $9, timezone = $10, hours = $11, phone = $12, \
                is_primary = $13, version = version + 1, updated_at = now(), \
                location_source = CASE WHEN $14 THEN location_source ELSE $15 END, \
                latitude = CASE WHEN $14 THEN latitude ELSE $16 END, \
                longitude = CASE WHEN $14 THEN longitude ELSE $17 END, \
                geocode_status = CASE WHEN $14 THEN geocode_status ELSE $18 END, \
                geocode_attempts = CASE WHEN $14 THEN geocode_attempts ELSE 0 END, \
                geocode_after = CASE WHEN $14 THEN geocode_after END, \
                geocoded_at = CASE WHEN $14 THEN geocoded_at END \
          WHERE id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .bind(&c.name)
    .bind(&c.line1)
    .bind(&c.line2)
    .bind(&c.city)
    .bind(&c.region)
    .bind(&c.postal_code)
    .bind(&c.country)
    .bind(&c.timezone)
    .bind(&c.hours)
    .bind(&c.phone)
    .bind(input.is_primary || before.is_primary)
    .bind(at.keep)
    .bind(at.source)
    .bind(at.latitude)
    .bind(at.longitude)
    .bind(at.status)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if changed == 0 {
        return Err(CrmError::VersionConflict);
    }
    let site = get(conn, id).await?;
    record(conn, ctx, &site, "site.updated").await?;
    Ok(site)
}

/// Archives a site (it stays on contacts that were at it).
pub async fn archive(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> CrmResult<Site> {
    let changed = sqlx::query(
        "UPDATE crm_sites SET archived_at = now(), is_primary = false, version = version + 1 \
          WHERE id = $1 AND archived_at IS NULL",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if changed == 0 {
        return Err(CrmError::NotFound);
    }
    let site = get(conn, id).await?;
    record(conn, ctx, &site, "site.archived").await?;
    Ok(site)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_hours_are_checked() {
        let ok = json!({ "mon": [["09:00", "12:30"], ["13:30", "17:00"]], "sat": [["00:00", "24:00"]], "sun": [] });
        // An empty day is dropped (closed).
        assert_eq!(
            check_hours(&ok).unwrap(),
            json!({ "mon": [["09:00", "12:30"], ["13:30", "17:00"]], "sat": [["00:00", "24:00"]] })
        );
        for bad in [
            json!({ "monday": [["09:00", "17:00"]] }),
            json!({ "mon": [["17:00", "09:00"]] }),
            json!({ "mon": [["09:00", "13:00"], ["12:00", "17:00"]] }),
            json!({ "mon": [["9:00", "17:00"]] }),
            json!({ "mon": [["09:00", "24:30"]] }),
            json!({ "mon": [["09:00", "17:00", "18:00"]] }),
            json!({ "mon": "9-5" }),
            json!([]),
        ] {
            assert!(check_hours(&bad).is_err(), "{bad}");
        }
    }

    fn site(input: &SiteInput, source: &str, status: Option<&str>, at: Option<(f64, f64)>) -> Site {
        let c = check(input).unwrap();
        Site {
            id: Uuid::nil(),
            org_id: Uuid::nil(),
            name: c.name,
            address_line1: c.line1,
            address_line2: c.line2,
            city: c.city,
            region: c.region,
            postal_code: c.postal_code,
            country: c.country,
            timezone: c.timezone,
            hours: c.hours,
            phone: c.phone,
            is_primary: false,
            latitude: at.map(|a| a.0),
            longitude: at.map(|a| a.1),
            location_source: source.into(),
            geocode_status: status.map(str::to_owned),
            geocoded_at: None,
            custom_fields: json!({}),
            version: 1,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
            archived_at: None,
        }
    }

    #[test]
    fn locations_come_from_the_address_or_by_hand() {
        let hq = SiteInput {
            name: "HQ".into(),
            address_line1: Some("1 High Street".into()),
            city: Some("Leeds".into()),
            country: Some("GB".into()),
            ..SiteInput::default()
        };
        let locate_new =
            |input: &SiteInput, geocoding| locate(input, &check(input).unwrap(), None, geocoding);
        // A new site with an address is looked up, when lookup is on.
        assert_eq!(locate_new(&hq, true).unwrap().status, Some("pending"));
        assert_eq!(locate_new(&hq, false).unwrap().status, None);
        let no_address = SiteInput {
            name: "Van".into(),
            ..SiteInput::default()
        };
        assert_eq!(locate_new(&no_address, true).unwrap().status, None);

        // Found, and saved again unchanged: kept.
        let found = site(&hq, "address", Some("found"), Some((53.8, -1.5)));
        let again = locate(&hq, &check(&hq).unwrap(), Some(&found), true).unwrap();
        assert!(again.keep);
        // A changed address forgets the location and looks it up again.
        let moved = SiteInput {
            city: Some("York".into()),
            ..hq.clone()
        };
        let at = locate(&moved, &check(&moved).unwrap(), Some(&found), true).unwrap();
        assert!(!at.keep);
        assert_eq!((at.latitude, at.status), (None, Some("pending")));

        // Set by hand: needs both coordinates, in range.
        let manual = SiteInput {
            location_source: Some(LocationSource::Manual),
            latitude: Some(51.5),
            longitude: Some(-0.12),
            ..hq.clone()
        };
        let at = locate(&manual, &check(&manual).unwrap(), Some(&found), true).unwrap();
        assert_eq!(
            (at.source, at.latitude, at.status),
            ("manual", Some(51.5), None)
        );
        for bad in [
            SiteInput {
                latitude: None,
                ..manual.clone()
            },
            SiteInput {
                latitude: Some(91.0),
                ..manual.clone()
            },
            SiteInput {
                longitude: Some(f64::NAN),
                ..manual.clone()
            },
        ] {
            assert!(locate(&bad, &check(&bad).unwrap(), None, true).is_err());
        }
        // A hand-set location stays when the source is left out, even when
        // the address changes.
        let pinned = site(&hq, "manual", None, Some((51.5, -0.12)));
        let at = locate(&moved, &check(&moved).unwrap(), Some(&pinned), true).unwrap();
        assert_eq!((at.source, at.latitude), ("manual", Some(51.5)));
        // Back to the address: looked up again.
        let back = SiteInput {
            location_source: Some(LocationSource::Address),
            ..hq.clone()
        };
        let at = locate(&back, &check(&back).unwrap(), Some(&pinned), true).unwrap();
        assert_eq!(
            (at.source, at.latitude, at.status),
            ("address", None, Some("pending"))
        );
        // Saved while lookup was off, then saved with it on: looked up.
        let unlooked = site(&hq, "address", None, None);
        assert_eq!(
            locate(&hq, &check(&hq).unwrap(), Some(&unlooked), true)
                .unwrap()
                .status,
            Some("pending")
        );
    }

    #[test]
    fn sites_need_a_real_timezone_and_country_code() {
        let base = SiteInput {
            name: "HQ".into(),
            ..SiteInput::default()
        };
        assert_eq!(check(&base).unwrap().timezone, "UTC");
        let london = SiteInput {
            timezone: Some("Europe/London".into()),
            country: Some("gb".into()),
            ..base.clone()
        };
        let checked = check(&london).unwrap();
        assert_eq!(checked.country.as_deref(), Some("GB"));
        assert!(
            check(&SiteInput {
                timezone: Some("Mars/Base".into()),
                ..base.clone()
            })
            .is_err()
        );
        assert!(
            check(&SiteInput {
                country: Some("G1".into()),
                ..base.clone()
            })
            .is_err()
        );
        assert!(
            check(&SiteInput {
                name: "  ".into(),
                ..base
            })
            .is_err()
        );
    }
}
