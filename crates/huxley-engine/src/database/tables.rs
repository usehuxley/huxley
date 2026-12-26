//! Azure Table Storage (and Cosmos DB for Table) through its REST API
//! (ADR-143).
//!
//! The URL is the table endpoint (`https://acme.table.core.windows.net`,
//! or an emulator's `http://127.0.0.1:10002/devstoreaccount1`) and a
//! step's `collection` a table. Requests are signed with the account key
//! (`SharedKeyLite`), carry a SAS token, or an Entra token.
//!
//! - **Entities** are flat: `PartitionKey`, `RowKey` and properties that
//!   are text, numbers, true/false, dates (`{"$date": …}`) or binary
//!   (`{"base64": …}`). `key` is `{PartitionKey, RowKey}`.
//! - **Finds** are `$filter` expressions whose values are typed literals
//!   Huxley writes and escapes itself (never text from the step), on
//!   top-level properties only; results come in key order (no sorting).
//! - **Updates** merge `$set` properties into the entity. With `$unset`
//!   or `$inc`, the entity is read, changed in Huxley and written back
//!   with `If-Match` on the `ETag` read, again from the read if another
//!   writer got there first (up to [`ATTEMPTS`] times).

use huxley_integrations::database::Credential;
use reqwest::StatusCode;
use serde_json::{Map, Value as Json, json};

use super::azure;
use super::nosql::{
    self, Cmp, Cond, Ctx, Operation, changes, conditions, found, keep, projection_of,
};
use crate::walk::error;

/// The REST API version used.
const VERSION: &str = "2019-02-02";
const KEYS: [&str; 2] = ["PartitionKey", "RowKey"];
/// How many times a read-modify-write is tried, when other writers keep
/// changing the entity in between (with a short random wait before each
/// try again).
const ATTEMPTS: u32 = 10;

/// Where the table service is.
struct Service {
    /// Up to and including the account's path on an emulator.
    base: String,
    /// The path before a table, for signing (`/devstoreaccount1`).
    prefix: String,
    account: String,
}

fn service(ctx: &Ctx<'_>) -> Result<Service, Json> {
    let url = reqwest::Url::parse(&ctx.target.url)
        .map_err(|_| error("connection", "the database's URL isn't a URL"))?;
    let host = url.host_str().unwrap_or_default().to_owned();
    let origin = match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    };
    let prefix = match &ctx.target.at.database {
        Some(path) => format!("/{}", nosql::segment(path)),
        None => String::new(),
    };
    let account = if ctx.target.username.trim().is_empty() {
        ctx.target
            .at
            .database
            .clone()
            .unwrap_or_else(|| host.split('.').next().unwrap_or_default().to_owned())
    } else {
        ctx.target.username.trim().to_owned()
    };
    Ok(Service {
        base: format!("{origin}{prefix}"),
        prefix,
        account,
    })
}

/// A request to `path` (after the account's), with `query` already
/// encoded.
async fn request(
    ctx: &Ctx<'_>,
    s: &Service,
    method: reqwest::Method,
    path: &str,
    query: &str,
) -> Result<reqwest::RequestBuilder, Json> {
    let date = azure::http_date();
    let mut query = query.to_owned();
    let auth = match azure::credential(ctx)? {
        Credential::Sas => {
            let token = ctx.target.password.trim().trim_start_matches('?');
            if !query.is_empty() {
                query.push('&');
            }
            query.push_str(token);
            None
        }
        Credential::Entra => {
            let token =
                azure::entra_token(ctx.engine, ctx.target, "https://storage.azure.com/.default")
                    .await?
                    .0;
            Some(format!("Bearer {}", token.as_str()))
        }
        Credential::Iam => {
            return Err(error(
                "connection",
                "Table Storage signs in with auth key, sas or entra",
            ));
        }
        Credential::Key => {
            let key = azure::account_key(ctx)?;
            let canonical = format!("/{}{}/{path}", s.account, s.prefix);
            let signature = azure::sign(&key, &format!("{date}\n{canonical}"));
            Some(format!("SharedKeyLite {}:{signature}", s.account))
        }
    };
    let url = if query.is_empty() {
        format!("{}/{path}", s.base)
    } else {
        format!("{}/{path}?{query}", s.base)
    };
    let mut req = ctx
        .http
        .request(method, url)
        .header("x-ms-date", date)
        .header("x-ms-version", VERSION)
        .header("accept", "application/json;odata=minimalmetadata")
        .header("dataserviceversion", "3.0;NetFx")
        .header("maxdataserviceversion", "3.0;NetFx");
    if let Some(auth) = auth {
        req = req.header("authorization", auth);
    }
    Ok(req)
}

/// A property name Table Storage takes.
fn property(name: &str, at: &str) -> Result<(), Json> {
    let mut chars = name.chars();
    let good = name.len() <= 255
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if good {
        Ok(())
    } else {
        Err(error(
            "definition",
            format!("{at}: {name:?} isn't a property name (letters, digits and _)"),
        ))
    }
}

/// A date's text, checked to be only what dates are written with.
fn date_text(value: &Json) -> Option<&str> {
    let text = value
        .as_object()
        .filter(|o| o.len() == 1)?
        .get("$date")?
        .as_str()?;
    (!text.is_empty()
        && text.len() <= 40
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, 'T' | 'Z' | ':' | '.' | '-' | '+')))
    .then_some(text)
}

/// A filter value as an `OData` literal, typed and escaped.
fn literal(value: &Json, at: &str) -> Result<String, Json> {
    Ok(match value {
        Json::String(s) => format!("'{}'", s.replace('\'', "''")),
        Json::Bool(b) => b.to_string(),
        Json::Number(n) => match n.as_i64() {
            Some(i) if i32::try_from(i).is_ok() => i.to_string(),
            Some(i) => format!("{i}L"),
            None => {
                let text = n.to_string();
                if text.contains(['.', 'e', 'E']) {
                    text
                } else {
                    format!("{text}.0")
                }
            }
        },
        v if date_text(v).is_some() => format!("datetime'{}'", date_text(v).unwrap_or_default()),
        _ => {
            return Err(error(
                "definition",
                format!(
                    "{at}: Table Storage compares text, numbers, true/false and dates ({{\"$date\": …}})"
                ),
            ));
        }
    })
}

/// A portable filter as an `OData` `$filter`.
fn filter_of(conds: &[Cond]) -> Result<String, Json> {
    let mut parts = Vec::new();
    for c in conds {
        let at = format!("with.filter.{}", c.path.join("."));
        if c.path.len() != 1 {
            return Err(error(
                "definition",
                format!("{at}: entities are flat (no nested fields)"),
            ));
        }
        let field = &c.path[0];
        property(field, "with.filter")?;
        let op = |cmp: Cmp| match cmp {
            Cmp::Ne => "ne",
            Cmp::Gt => "gt",
            Cmp::Gte => "ge",
            Cmp::Lt => "lt",
            Cmp::Lte => "le",
            _ => "eq",
        };
        parts.push(match c.cmp {
            Cmp::Exists => {
                return Err(error(
                    "definition",
                    format!("{at}: Table Storage has no $exists"),
                ));
            }
            Cmp::In => {
                let list = c.value.as_array().cloned().unwrap_or_default();
                let each: Result<Vec<String>, Json> = list
                    .iter()
                    .map(|v| Ok(format!("{field} eq {}", literal(v, &at)?)))
                    .collect();
                format!("({})", each?.join(" or "))
            }
            cmp => format!("{field} {} {}", op(cmp), literal(&c.value, &at)?),
        });
    }
    Ok(parts.join(" and "))
}

/// A document as an entity: flat, with types for what JSON can't say.
fn entity(document: &Json, at: &str) -> Result<Map<String, Json>, Json> {
    let Some(fields) = document.as_object() else {
        return Err(error("definition", format!("{at} isn't an object")));
    };
    let mut out = Map::new();
    for (name, value) in fields {
        property(name, at)?;
        match value {
            Json::Null => {}
            Json::String(_) | Json::Bool(_) => {
                out.insert(name.clone(), value.clone());
            }
            Json::Number(n) => match n.as_i64() {
                Some(i) if i32::try_from(i).is_err() => {
                    out.insert(name.clone(), json!(i.to_string()));
                    out.insert(format!("{name}@odata.type"), json!("Edm.Int64"));
                }
                _ => {
                    out.insert(name.clone(), value.clone());
                }
            },
            v if date_text(v).is_some() => {
                out.insert(name.clone(), json!(date_text(v)));
                out.insert(format!("{name}@odata.type"), json!("Edm.DateTime"));
            }
            Json::Object(o) if o.len() == 1 && o.get("base64").is_some_and(Json::is_string) => {
                out.insert(name.clone(), o["base64"].clone());
                out.insert(format!("{name}@odata.type"), json!("Edm.Binary"));
            }
            _ => {
                return Err(error(
                    "definition",
                    format!(
                        "{at}.{name}: entities hold text, numbers, true/false, dates and binary, not objects or lists"
                    ),
                ));
            }
        }
    }
    Ok(out)
}

/// An entity as a document: typed values back to JSON.
fn document(entity: &Json) -> Json {
    let Some(fields) = entity.as_object() else {
        return Json::Null;
    };
    let mut out = Map::new();
    for (name, value) in fields {
        if name.starts_with("odata.") || name.contains('@') {
            continue;
        }
        let kind = fields
            .get(&format!("{name}@odata.type"))
            .and_then(Json::as_str)
            .or((name == "Timestamp").then_some("Edm.DateTime"));
        let v = match (kind, value) {
            (Some("Edm.Int64"), Json::String(s)) => {
                s.parse::<i64>().map_or_else(|_| json!(s), |n| json!(n))
            }
            (Some("Edm.DateTime"), Json::String(s)) => json!({ "$date": s }),
            (Some("Edm.Binary"), Json::String(s)) => json!({ "base64": s }),
            _ => value.clone(),
        };
        out.insert(name.clone(), v);
    }
    Json::Object(out)
}

/// The path of one entity.
fn entity_path(table: &str, pk: &str, rk: &str) -> String {
    let quote = |v: &str| nosql::segment(&v.replace('\'', "''"));
    format!(
        "{}(PartitionKey='{}',RowKey='{}')",
        nosql::segment(table),
        quote(pk),
        quote(rk)
    )
}

/// The entity a step's `key` names (`id` is the `RowKey`).
fn key_of(with: &Map<String, Json>) -> Result<Option<(String, String)>, Json> {
    let mut key = match with.get("key") {
        None | Some(Json::Null) => Map::new(),
        Some(Json::Object(k)) => k.clone(),
        Some(_) => return Err(error("definition", "with.key is {PartitionKey, RowKey}")),
    };
    if let Some(id) = with.get("id").filter(|v| !v.is_null()) {
        key.insert("RowKey".into(), id.clone());
    }
    if key.is_empty() {
        return Ok(None);
    }
    match (key.get("PartitionKey"), key.get("RowKey"), key.len()) {
        (Some(Json::String(pk)), Some(Json::String(rk)), 2) => Ok(Some((pk.clone(), rk.clone()))),
        _ => Err(error(
            "definition",
            "with.key is {\"PartitionKey\": …, \"RowKey\": …}, both text",
        )),
    }
}

/// Runs a `$filter` query: at most `limit` entities, and whether there
/// were more.
async fn search(
    ctx: &Ctx<'_>,
    s: &Service,
    table: &str,
    with: &Map<String, Json>,
    limit: u64,
) -> Result<(Vec<Json>, bool), Json> {
    let filter = filter_of(&conditions(with.get("filter"))?)?;
    let fields = projection_of(with)?;
    for f in &fields {
        property(f, "with.projection")?;
    }
    let mut params: Vec<(String, String)> =
        vec![("$top".into(), (limit + 1).min(1000).to_string())];
    if !filter.is_empty() {
        params.push(("$filter".into(), filter));
    }
    if !fields.is_empty() {
        params.push(("$select".into(), fields.join(",")));
    }
    let path = format!("{}()", nosql::segment(table));
    let mut documents = Vec::new();
    let mut bytes = 0;
    let mut next: Option<(String, Option<String>)> = None;
    for _ in 0..nosql::MAX_PAGES {
        let mut all = params.clone();
        if let Some((pk, rk)) = &next {
            all.push(("NextPartitionKey".into(), pk.clone()));
            if let Some(rk) = rk {
                all.push(("NextRowKey".into(), rk.clone()));
            }
        }
        let query = all
            .iter()
            .map(|(k, v)| format!("{}={}", nosql::segment(k), nosql::segment(v)))
            .collect::<Vec<_>>()
            .join("&");
        let req = request(ctx, s, reqwest::Method::GET, &path, &query).await?;
        let (status, headers, body) = ctx.send(req).await?;
        if !status.is_success() {
            return Err(ctx.failure(status, &body));
        }
        let answer = nosql::json_body(&body)?;
        for e in answer["value"].as_array().cloned().unwrap_or_default() {
            if keep(
                &mut documents,
                &mut bytes,
                document(&e),
                limit,
                ctx.max_bytes,
            ) {
                return Ok((documents, true));
            }
        }
        let header = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        match header("x-ms-continuation-NextPartitionKey") {
            Some(pk) => next = Some((pk, header("x-ms-continuation-NextRowKey"))),
            None => return Ok((documents, false)),
        }
    }
    Ok((documents, true))
}

/// The entities an update or delete works on.
async fn targets(
    ctx: &Ctx<'_>,
    s: &Service,
    table: &str,
) -> Result<(Vec<(String, String)>, bool), Json> {
    let keyed = key_of(&ctx.with)?;
    let has_filter = ctx.with.get("filter").is_some_and(|f| !f.is_null());
    match keyed {
        Some(_) if has_filter => Err(error(
            "definition",
            "give the entity's key (with.key) or with.filter, not both",
        )),
        Some(key) => Ok((vec![key], true)),
        None => {
            if ctx.operation == Operation::Delete
                && ctx.many()
                && ctx
                    .with
                    .get("filter")
                    .and_then(Json::as_object)
                    .is_none_or(Map::is_empty)
            {
                return Err(error(
                    "definition",
                    "deleting many needs a filter (an empty one would delete everything)",
                ));
            }
            let limit = if ctx.many() { ctx.max_rows } else { 1 };
            let mut with = ctx.with.clone();
            with.insert(
                "projection".into(),
                json!({ "PartitionKey": 1, "RowKey": 1 }),
            );
            let (entities, _) = search(ctx, s, table, &with, limit).await?;
            Ok((
                entities
                    .iter()
                    .filter_map(|e| {
                        Some((
                            e["PartitionKey"].as_str()?.to_owned(),
                            e["RowKey"].as_str()?.to_owned(),
                        ))
                    })
                    .collect(),
                false,
            ))
        }
    }
}

/// Merges properties into an entity: one that's there (`exists`), or
/// whether it's there or not (inserting it).
async fn merge(
    ctx: &Ctx<'_>,
    s: &Service,
    path: &str,
    body: &str,
    exists: bool,
) -> Result<(StatusCode, reqwest::header::HeaderMap, Vec<u8>), Json> {
    let mut req = request(ctx, s, nosql::method("MERGE"), path, "")
        .await?
        .header("content-type", "application/json")
        .body(body.to_owned());
    if exists {
        req = req.header("if-match", "*");
    }
    ctx.send(req).await
}

/// What a read-modify-write did to one entity.
enum Written {
    Changed,
    Inserted,
    Missing,
}

/// A number in an entity, as its type says.
enum Num {
    Int32(i64),
    Int64(i64),
    Double(f64),
}

/// The number property `name` holds (0 if it holds nothing).
fn number_in(raw: &Map<String, Json>, name: &str, at: &str) -> Result<Num, Json> {
    let kind = raw
        .get(&format!("{name}@odata.type"))
        .and_then(Json::as_str);
    let not_a_number = || {
        error(
            "definition",
            format!("{at}.{name}: $inc adds to a number, and the entity's {name} isn't one"),
        )
    };
    Ok(match (kind, raw.get(name)) {
        (_, None | Some(Json::Null)) => Num::Int32(0),
        (Some("Edm.Int64"), Some(Json::String(t))) => {
            Num::Int64(t.parse().map_err(|_| not_a_number())?)
        }
        (Some("Edm.Int64"), Some(Json::Number(n))) => {
            Num::Int64(n.as_i64().ok_or_else(not_a_number)?)
        }
        (Some("Edm.Int32"), Some(Json::Number(n))) => {
            Num::Int32(n.as_i64().ok_or_else(not_a_number)?)
        }
        (Some("Edm.Double"), Some(Json::Number(n))) => {
            Num::Double(n.as_f64().ok_or_else(not_a_number)?)
        }
        (None, Some(Json::Number(n))) => match n.as_i64() {
            Some(i) => Num::Int32(i),
            None => Num::Double(n.as_f64().ok_or_else(not_a_number)?),
        },
        _ => return Err(not_a_number()),
    })
}

/// Applies `$set` (already as entity properties), `$unset` and `$inc` to
/// an entity as Table Storage gave it, keeping each property's type.
fn changed(
    raw: &Map<String, Json>,
    set: &Map<String, Json>,
    changes: &nosql::Changes,
) -> Result<Map<String, Json>, Json> {
    let mut out: Map<String, Json> = raw
        .iter()
        .filter(|(name, _)| {
            !name.starts_with("odata.")
                && name.as_str() != "Timestamp"
                && name.as_str() != "Timestamp@odata.type"
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let forget = |out: &mut Map<String, Json>, name: &str| {
        out.remove(name);
        out.remove(&format!("{name}@odata.type"));
    };
    for (name, _) in set.iter().filter(|(n, _)| !n.contains('@')) {
        forget(&mut out, name);
    }
    for (name, value) in set {
        out.insert(name.clone(), value.clone());
    }
    for path in &changes.unset {
        forget(&mut out, &path[0]);
    }
    for (path, by) in &changes.inc {
        let name = &path[0];
        let now = number_in(&out, name, "with.update.$inc")?;
        let overflow = || {
            error(
                "definition",
                format!("with.update.$inc.{name}: the sum is too large"),
            )
        };
        #[allow(clippy::cast_precision_loss)] // as Table Storage would add them
        let (value, kind) = match (now, by.as_i64()) {
            (Num::Int32(a), Some(b)) => {
                let sum = a.checked_add(b).ok_or_else(overflow)?;
                if i32::try_from(sum).is_ok() {
                    (json!(sum), None)
                } else {
                    (json!(sum.to_string()), Some("Edm.Int64"))
                }
            }
            (Num::Int64(a), Some(b)) => (
                json!(a.checked_add(b).ok_or_else(overflow)?.to_string()),
                Some("Edm.Int64"),
            ),
            (now, _) => {
                let a = match now {
                    Num::Int32(a) | Num::Int64(a) => a as f64,
                    Num::Double(a) => a,
                };
                let sum = a + by.as_f64().unwrap_or_default();
                if !sum.is_finite() {
                    return Err(overflow());
                }
                (json!(sum), Some("Edm.Double"))
            }
        };
        forget(&mut out, name);
        out.insert(name.clone(), value);
        if let Some(kind) = kind {
            out.insert(format!("{name}@odata.type"), json!(kind));
        }
    }
    Ok(out)
}

/// Changes one entity by reading it, changing it in Huxley and writing it
/// back only if nobody changed it since (`If-Match` on its `ETag`), trying
/// again from a fresh read if somebody did. Inserts it if it isn't there
/// and the step upserts by key.
#[allow(clippy::too_many_arguments)]
async fn read_modify_write(
    ctx: &Ctx<'_>,
    s: &Service,
    table: &str,
    pk: &str,
    rk: &str,
    set: &Map<String, Json>,
    changes: &nosql::Changes,
    keyed: bool,
) -> Result<Written, Json> {
    let path = entity_path(table, pk, rk);
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            let mut jitter = [0u8; 1];
            getrandom::fill(&mut jitter).expect("the OS random source works");
            let wait = 10 * u64::from(attempt) + u64::from(jitter[0]) % 40;
            tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        }
        let req = request(ctx, s, reqwest::Method::GET, &path, "").await?;
        let (status, headers, body) = ctx.send(req).await?;
        let (raw, etag) = match status {
            StatusCode::NOT_FOUND if keyed && ctx.upsert() => {
                let mut raw = Map::new();
                raw.insert("PartitionKey".into(), json!(pk));
                raw.insert("RowKey".into(), json!(rk));
                (raw, None)
            }
            StatusCode::NOT_FOUND => return Ok(Written::Missing),
            st if st.is_success() => {
                let Json::Object(raw) = nosql::json_body(&body)? else {
                    return Err(error("database", "Table Storage's entity isn't an object"));
                };
                let etag = headers
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
                    .or_else(|| {
                        raw.get("odata.etag")
                            .and_then(Json::as_str)
                            .map(str::to_owned)
                    })
                    .ok_or_else(|| error("database", "Table Storage gave the entity no ETag"))?;
                (raw, Some(etag))
            }
            st => return Err(ctx.failure(st, &body)),
        };
        let entity = Json::Object(changed(&raw, set, changes)?).to_string();
        let req = match &etag {
            // Update Entity: replaces it, if it's still the one read.
            Some(etag) => request(ctx, s, reqwest::Method::PUT, &path, "")
                .await?
                .header("if-match", etag),
            // Insert Entity: fails if somebody inserted it meanwhile.
            None => request(ctx, s, reqwest::Method::POST, &nosql::segment(table), "")
                .await?
                .header("prefer", "return-no-content"),
        };
        let req = req.header("content-type", "application/json").body(entity);
        let (status, _, answer) = ctx.send(req).await?;
        match status {
            // Changed or inserted by another writer since the read.
            StatusCode::PRECONDITION_FAILED | StatusCode::CONFLICT => {}
            // Deleted since the read: read again (it's missing, or upserted).
            StatusCode::NOT_FOUND if etag.is_some() => {}
            st if st.is_success() => {
                return Ok(if etag.is_some() {
                    Written::Changed
                } else {
                    Written::Inserted
                });
            }
            st => return Err(ctx.failure(st, &answer)),
        }
    }
    Err(error(
        "conflict",
        format!(
            "the entity ({pk}, {rk}) kept changing while the update ran; tried {ATTEMPTS} times"
        ),
    ))
}

/// Checks the service answers and the credentials work (Test Connection).
pub(crate) async fn ping(ctx: &Ctx<'_>) -> Result<String, Json> {
    let s = service(ctx)?;
    let req = request(ctx, &s, reqwest::Method::GET, "Tables", "%24top=1").await?;
    let (status, _, body) = ctx.send(req).await?;
    if !status.is_success() {
        return Err(ctx.failure(status, &body));
    }
    Ok(format!("Table Storage, account {}", s.account))
}

/// Runs a step's operation.
#[allow(clippy::too_many_lines)] // one arm per operation
pub(crate) async fn run(ctx: &Ctx<'_>) -> Result<Json, Json> {
    let s = service(ctx)?;
    let table = nosql::collection(ctx, |c| c.is_ascii_alphanumeric(), "letters and digits")?;
    ctx.refuse(&["skip"], "use a filter instead")?;
    ctx.refuse(&["sort"], "entities come in PartitionKey and RowKey order")?;
    match ctx.operation {
        Operation::Find => {
            if ctx.with.get("id").is_some() || ctx.with.get("key").is_some() {
                return Err(error(
                    "definition",
                    "a find takes a filter; nosql.get takes a key",
                ));
            }
            let (documents, truncated) = search(ctx, &s, &table, &ctx.with, ctx.limit()).await?;
            Ok(found(&documents, truncated))
        }
        Operation::Get => {
            let document = if let Some((pk, rk)) = key_of(&ctx.with)? {
                let fields = projection_of(&ctx.with)?;
                for f in &fields {
                    property(f, "with.projection")?;
                }
                let query = if fields.is_empty() {
                    String::new()
                } else {
                    format!("%24select={}", nosql::segment(&fields.join(",")))
                };
                let req = request(
                    ctx,
                    &s,
                    reqwest::Method::GET,
                    &entity_path(&table, &pk, &rk),
                    &query,
                )
                .await?;
                let (status, _, body) = ctx.send(req).await?;
                match status {
                    StatusCode::NOT_FOUND => Json::Null,
                    st if st.is_success() => document(&nosql::json_body(&body)?),
                    st => return Err(ctx.failure(st, &body)),
                }
            } else {
                let (documents, _) = search(ctx, &s, &table, &ctx.with, 1).await?;
                documents.into_iter().next().unwrap_or(Json::Null)
            };
            Ok(json!({ "document": document }))
        }
        Operation::Insert => {
            let (list, many) = match (ctx.with.get("document"), ctx.with.get("documents")) {
                (Some(d), None) => (vec![d.clone()], false),
                (None, Some(Json::Array(list))) if !list.is_empty() => (list.clone(), true),
                _ => {
                    return Err(error(
                        "definition",
                        "give with.document, or with.documents (a list)",
                    ));
                }
            };
            if list.len() as u64 > ctx.max_rows {
                return Err(error(
                    "definition",
                    format!("at most {} documents at once", ctx.max_rows),
                ));
            }
            let mut ids = Vec::new();
            for (i, d) in list.iter().enumerate() {
                let e = entity(d, &format!("document {i}"))?;
                if !KEYS.iter().all(|k| e.get(*k).is_some_and(Json::is_string)) {
                    return Err(error(
                        "definition",
                        format!("document {i} needs PartitionKey and RowKey, as text"),
                    ));
                }
                let req = request(ctx, &s, reqwest::Method::POST, &nosql::segment(&table), "")
                    .await?
                    .header("content-type", "application/json")
                    .header("prefer", "return-no-content")
                    .body(Json::Object(e.clone()).to_string());
                let (status, _, body) = ctx.send(req).await?;
                if !status.is_success() {
                    let mut failure = ctx.failure(status, &body);
                    if i > 0 {
                        failure["inserted_ids"] = json!(ids);
                    }
                    return Err(failure);
                }
                ids.push(json!({ "PartitionKey": e["PartitionKey"], "RowKey": e["RowKey"] }));
            }
            Ok(nosql::inserted(ids, many))
        }
        Operation::Update => {
            let changes = changes(ctx.with.get("update"))?;
            for path in changes
                .set
                .iter()
                .map(|(p, _)| ("$set", p))
                .chain(changes.unset.iter().map(|p| ("$unset", p)))
                .chain(changes.inc.iter().map(|(p, _)| ("$inc", p)))
            {
                let (op, path) = path;
                if path.len() != 1 || KEYS.contains(&path[0].as_str()) {
                    return Err(error(
                        "definition",
                        format!(
                            "with.update.{op}.{}: a top-level property other than the keys",
                            path.join(".")
                        ),
                    ));
                }
                property(&path[0], &format!("with.update.{op}"))?;
            }
            let mut set = Map::new();
            for (path, value) in &changes.set {
                set.insert(path[0].clone(), value.clone());
            }
            let set = entity(&Json::Object(set), "with.update.$set")?;
            let (keys, keyed) = targets(ctx, &s, &table).await?;
            let mut matched = 0u64;
            let mut upserted = Json::Null;
            let merge_only = changes.unset.is_empty() && changes.inc.is_empty();
            let body = Json::Object(set.clone()).to_string();
            for (pk, rk) in keys {
                let path = entity_path(&table, &pk, &rk);
                if !merge_only {
                    match read_modify_write(ctx, &s, &table, &pk, &rk, &set, &changes, keyed)
                        .await?
                    {
                        Written::Changed => matched += 1,
                        Written::Inserted => {
                            upserted = json!({ "PartitionKey": pk, "RowKey": rk });
                        }
                        Written::Missing => {}
                    }
                    continue;
                }
                let (status, _, answer) = merge(ctx, &s, &path, &body, true).await?;
                match status {
                    StatusCode::NOT_FOUND if keyed && ctx.upsert() => {
                        let (status, _, answer) = merge(ctx, &s, &path, &body, false).await?;
                        if !status.is_success() {
                            return Err(ctx.failure(status, &answer));
                        }
                        upserted = json!({ "PartitionKey": pk, "RowKey": rk });
                    }
                    StatusCode::NOT_FOUND => {}
                    st if st.is_success() => matched += 1,
                    st => return Err(ctx.failure(st, &answer)),
                }
            }
            Ok(json!({ "matched": matched, "modified": matched, "upserted_id": upserted }))
        }
        Operation::Delete => {
            let (keys, _) = targets(ctx, &s, &table).await?;
            let mut deleted = 0u64;
            for (pk, rk) in keys {
                let req = request(
                    ctx,
                    &s,
                    reqwest::Method::DELETE,
                    &entity_path(&table, &pk, &rk),
                    "",
                )
                .await?
                .header("if-match", "*");
                let (status, _, answer) = ctx.send(req).await?;
                match status {
                    StatusCode::NOT_FOUND => {}
                    st if st.is_success() => deleted += 1,
                    st => return Err(ctx.failure(st, &answer)),
                }
            }
            Ok(json!({ "deleted": deleted }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_are_typed_escaped_literals() {
        let conds = conditions(Some(&json!({
            "Name": "O'Brien", "Big": { "$gt": 3_000_000_000_i64 }, "Ok": true,
            "Price": { "$lte": 2.5 }, "When": { "$gte": { "$date": "2026-01-02T03:04:05Z" } },
            "Kind": { "$in": ["a", "b"] },
        })))
        .unwrap();
        let f = filter_of(&conds).unwrap();
        assert!(f.contains("Name eq 'O''Brien'"), "{f}");
        assert!(f.contains("Big gt 3000000000L"), "{f}");
        assert!(f.contains("Price le 2.5"), "{f}");
        assert!(f.contains("When ge datetime'2026-01-02T03:04:05Z'"), "{f}");
        assert!(f.contains("(Kind eq 'a' or Kind eq 'b')"), "{f}");
        for bad in [
            json!({ "a.b": 1 }),
            json!({ "x y": 1 }),
            json!({ "a": { "$exists": true } }),
            json!({ "a": null }),
            json!({ "a": { "$date": "2026' or 1 eq 1" } }),
        ] {
            assert!(
                filter_of(&conditions(Some(&bad)).unwrap()).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn entities_are_flat_and_typed() {
        let e = entity(
            &json!({ "PartitionKey": "p", "RowKey": "r", "n": 1, "big": 5_000_000_000_i64,
                     "when": { "$date": "2026-01-02T03:04:05Z" }, "bin": { "base64": "AA==" }, "gone": null }),
            "document",
        )
        .unwrap();
        assert_eq!(e["big@odata.type"], "Edm.Int64");
        assert_eq!(e["big"], "5000000000");
        assert!(!e.contains_key("gone"));
        let back = document(&Json::Object(e));
        assert_eq!(back["big"], 5_000_000_000_i64);
        assert_eq!(back["when"], json!({ "$date": "2026-01-02T03:04:05Z" }));
        assert_eq!(back["bin"], json!({ "base64": "AA==" }));
        assert!(entity(&json!({ "a": { "b": 1 } }), "d").is_err());
        assert!(entity(&json!({ "a": [1] }), "d").is_err());
        assert_eq!(
            entity_path("t1", "a'b", "c/d"),
            "t1(PartitionKey='a%27%27b',RowKey='c%2Fd')"
        );
    }

    #[test]
    fn read_modify_write_keeps_types() {
        let raw = json!({
            "odata.metadata": "x", "odata.etag": "W/\"1\"", "PartitionKey": "p", "RowKey": "r",
            "Timestamp": "2026-01-01T00:00:00Z", "Seats": 3, "Big": "5000000000", "Big@odata.type": "Edm.Int64",
            "Score": 2.0, "Score@odata.type": "Edm.Double", "Old": "x", "When": "2026-01-02T03:04:05Z",
            "When@odata.type": "Edm.DateTime", "Name": "a",
        });
        let raw = raw.as_object().unwrap();
        let ch = changes(Some(&json!({
            "$inc": { "Seats": 2, "Big": 1, "Score": 1, "Fresh": 4, "Max": 1 },
            "$unset": { "Old": "", "When": "" },
            "$set": { "Name": "b" },
        })))
        .unwrap();
        let mut with_max = raw.clone();
        with_max.insert("Max".into(), json!(i32::MAX));
        let set = entity(&json!({ "Name": "b" }), "s").unwrap();
        let out = changed(&with_max, &set, &ch).unwrap();
        assert_eq!(out["Seats"], 5);
        assert_eq!(out["Big"], "5000000001");
        assert_eq!(out["Big@odata.type"], "Edm.Int64");
        assert_eq!(out["Score"], 3.0);
        assert_eq!(out["Score@odata.type"], "Edm.Double");
        assert_eq!(out["Fresh"], 4);
        assert_eq!(out["Max"], "2147483648");
        assert_eq!(out["Max@odata.type"], "Edm.Int64");
        assert_eq!(out["Name"], "b");
        for gone in [
            "Old",
            "When",
            "When@odata.type",
            "Timestamp",
            "odata.etag",
            "odata.metadata",
        ] {
            assert!(!out.contains_key(gone), "{gone}");
        }
        let ch = changes(Some(&json!({ "$inc": { "Name": 1 } }))).unwrap();
        assert!(changed(raw, &Map::new(), &ch).is_err());
        let ch = changes(Some(&json!({ "$inc": { "Seats": 0.5 } }))).unwrap();
        let out = changed(raw, &Map::new(), &ch).unwrap();
        assert_eq!(out["Seats"], 3.5);
        assert_eq!(out["Seats@odata.type"], "Edm.Double");
    }
}
