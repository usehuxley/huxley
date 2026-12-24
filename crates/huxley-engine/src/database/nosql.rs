//! `NoSQL` databases (ADR-143): `nosql.find`, `nosql.get`, `nosql.insert`,
//! `nosql.update` and `nosql.delete` on `MongoDB` (and Amazon `DocumentDB`
//! and Azure Cosmos DB for `MongoDB`), through the official driver.
//!
//! - Filters, documents and updates are data (Extended JSON), never text;
//!   operators that run JavaScript on the server (`$where`, `$function`,
//!   `$accumulator`) are refused anywhere in them.
//! - **Egress:** the driver resolves and connects itself, so every seed
//!   host (after SRV) is checked before the client is made, and every
//!   server it discovers since (replica-set members) before each
//!   operation; a client that found one the policy refuses is dropped.
//! - Clients are pooled like other database connections (one per
//!   connection, organization, URL and credentials); each is itself a
//!   small pool.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::TryStreamExt as _;
use huxley_hwf::DatabaseFamily;
use huxley_integrations::database::{self as db, TlsMode};
use mongodb::bson::{Bson, Document, doc};
use mongodb::event::sdam::SdamEvent;
use mongodb::options::{ClientOptions, ServerAddress, Tls, TlsOptions};
use serde_json::{Map, Value as Json, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{Target, checked_addrs, scrub, statement_timeout};
use crate::walk::error;
use crate::{Engine, EngineResult};

/// Operators that run code on the server.
const CODE_OPERATORS: &[&str] = &["$where", "$function", "$accumulator"];

/// What a `NoSQL` step does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    Find,
    Get,
    Insert,
    Update,
    Delete,
}

impl Operation {
    pub(crate) fn of(step_type: &str) -> Option<Self> {
        Some(match step_type {
            "nosql.find" => Self::Find,
            "nosql.get" => Self::Get,
            "nosql.insert" => Self::Insert,
            "nosql.update" => Self::Update,
            "nosql.delete" => Self::Delete,
            _ => return None,
        })
    }

    const fn writes(self) -> bool {
        matches!(self, Self::Insert | Self::Update | Self::Delete)
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Find => "nosql.find",
            Self::Get => "nosql.get",
            Self::Insert => "nosql.insert",
            Self::Update => "nosql.update",
            Self::Delete => "nosql.delete",
        }
    }
}

/// A `MongoDB` client, with the servers its driver has found.
#[derive(Clone)]
pub(crate) struct MongoConn {
    client: mongodb::Client,
    database: String,
    /// Servers the driver opened, by `host:port`.
    seen: Arc<Mutex<BTreeSet<(String, u16)>>>,
    /// Those already checked against the egress policy.
    checked: Arc<Mutex<BTreeSet<(String, u16)>>>,
}

/// Where a CA bundle is kept for the driver, which reads it from a file.
fn ca_file(pem: &str) -> Result<PathBuf, Json> {
    let dir = std::env::temp_dir().join("huxley-database-ca");
    let fail =
        |e: std::io::Error| error("connection", format!("can't keep the CA certificate: {e}"));
    std::fs::create_dir_all(&dir).map_err(fail)?;
    let digest = Sha256::digest(pem.as_bytes());
    let name = digest.iter().fold(String::new(), |mut name, b| {
        let _ = write!(name, "{b:02x}");
        name
    });
    let path = dir.join(format!("{name}.pem"));
    if !path.exists() {
        let partial = dir.join(format!("{name}.{}.tmp", Uuid::now_v7()));
        std::fs::write(&partial, pem).map_err(fail)?;
        std::fs::rename(&partial, &path).map_err(fail)?;
    }
    Ok(path)
}

fn address(a: &ServerAddress) -> Option<(String, u16)> {
    match a {
        ServerAddress::Tcp { host, port } => Some((host.clone(), port.unwrap_or(27017))),
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

/// Checks every host against the egress policy.
async fn check_hosts(engine: &Engine, hosts: &[(String, u16)]) -> Result<(), Json> {
    for (host, port) in hosts {
        checked_addrs(
            engine,
            &db::Target {
                host: host.clone(),
                port: *port,
                database: None,
                options: Vec::new(),
            },
        )
        .await?;
    }
    Ok(())
}

fn driver_error(e: &mongodb::error::Error, target: &Target) -> Json {
    use mongodb::error::ErrorKind;
    let text = scrub(&e.to_string(), target);
    match e.kind.as_ref() {
        ErrorKind::Authentication { .. } => error("auth", text),
        ErrorKind::ServerSelection { .. } | ErrorKind::Io(_) | ErrorKind::DnsResolve { .. } => {
            error("connection", text)
        }
        ErrorKind::Command(c) => {
            let mut failure = error(
                if c.code == 50 { "timeout" } else { "database" },
                scrub(&c.message, target),
            );
            failure["code"] = json!(c.code);
            failure
        }
        ErrorKind::Write(mongodb::error::WriteFailure::WriteError(w)) => {
            let mut failure = error("database", scrub(&w.message, target));
            failure["code"] = json!(w.code);
            failure
        }
        ErrorKind::InvalidArgument { .. } => error("definition", text),
        _ => error("database", text),
    }
}

/// Connects (lazily, like the driver): checks the seed hosts, then makes
/// a client that records every server it opens.
pub(crate) async fn connect(engine: &Engine, target: &Target) -> Result<MongoConn, Json> {
    let (hosts, _) = db::mongodb_hosts(&target.url).map_err(|m| error("connection", m))?;
    let Some(database) = target.at.database.clone() else {
        return Err(error(
            "definition",
            "the database's URL names no database, e.g. mongodb://host:27017/crm",
        ));
    };
    if !target.url.starts_with("mongodb+srv:") {
        check_hosts(engine, &hosts).await?;
    }
    let mut options =
        tokio::time::timeout(super::CONNECT_TIMEOUT, ClientOptions::parse(&target.url))
            .await
            .map_err(|_| {
                error(
                    "timeout",
                    "reading the MongoDB URL (its DNS records) timed out",
                )
            })?
            .map_err(|e| driver_error(&e, target))?;
    // After SRV: the servers it named.
    let mut seeds = Vec::new();
    for a in &options.hosts {
        match address(a) {
            Some(hp) => seeds.push(hp),
            None => return Err(error("egress", "only TCP addresses can be used")),
        }
    }
    check_hosts(engine, &seeds).await?;
    if !target.password.is_empty() || !target.username.is_empty() {
        let mut credential = options.credential.take().unwrap_or_default();
        credential.username = Some(target.username.clone());
        credential.password = Some(target.password.to_string());
        options.credential = Some(credential);
    }
    let srv = target.url.starts_with("mongodb+srv:");
    options.tls = Some(match target.profile.tls {
        TlsMode::Disable if !srv => Tls::Disabled,
        TlsMode::Require => Tls::Enabled(
            TlsOptions::builder()
                .allow_invalid_certificates(true)
                .build(),
        ),
        _ => {
            let ca = target.profile.tls_ca.as_deref().map(ca_file).transpose()?;
            Tls::Enabled(TlsOptions::builder().ca_file_path(ca).build())
        }
    });
    options.app_name = Some("Huxley".into());
    options.connect_timeout = Some(super::CONNECT_TIMEOUT);
    options.server_selection_timeout = Some(super::CONNECT_TIMEOUT);
    options.max_pool_size = Some(4);
    let seen: Arc<Mutex<BTreeSet<(String, u16)>>> = Arc::default();
    let recorder = seen.clone();
    options.sdam_event_handler = Some(mongodb::event::EventHandler::callback(
        move |event: SdamEvent| {
            if let SdamEvent::ServerOpening(opening) = event
                && let Some(hp) = address(&opening.address)
                && let Ok(mut seen) = recorder.lock()
            {
                seen.insert(hp);
            }
        },
    ));
    let client = mongodb::Client::with_options(options).map_err(|e| driver_error(&e, target))?;
    Ok(MongoConn {
        client,
        database,
        seen,
        checked: Arc::new(Mutex::new(seeds.into_iter().collect())),
    })
}

impl MongoConn {
    /// Checks the servers the driver found since the last operation.
    async fn check_discovered(&self, engine: &Engine) -> Result<(), Json> {
        let new: Vec<(String, u16)> = {
            let seen = self.seen.lock().map(|s| s.clone()).unwrap_or_default();
            let checked = self.checked.lock().map(|c| c.clone()).unwrap_or_default();
            seen.difference(&checked).cloned().collect()
        };
        check_hosts(engine, &new).await?;
        if let Ok(mut checked) = self.checked.lock() {
            checked.extend(new);
        }
        Ok(())
    }
}

/// What Test Connection shows: the server's version.
pub(crate) async fn ping(engine: &Engine, target: &Target) -> Result<String, Json> {
    let conn = Box::pin(connect(engine, target)).await?;
    let db = conn.client.database(&conn.database);
    let info = tokio::time::timeout(
        super::CONNECT_TIMEOUT + Duration::from_secs(2),
        db.run_command(doc! { "buildInfo": 1 }),
    )
    .await
    .map_err(|_| error("timeout", "MongoDB didn't answer in time"))?
    .map_err(|e| driver_error(&e, target))?;
    conn.check_discovered(engine).await?;
    Ok(match info.get_str("version") {
        Ok(v) => format!("MongoDB {v}"),
        Err(_) => "MongoDB".into(),
    })
}

/// A JSON value as BSON (Extended JSON: `{"$oid": …}`, `{"$date": …}`),
/// refusing operators that run code.
fn to_bson(value: &Json, at: &str) -> Result<Bson, Json> {
    fn scan(value: &Json, at: &str) -> Result<(), Json> {
        match value {
            Json::Object(o) => {
                for (k, v) in o {
                    if CODE_OPERATORS.contains(&k.as_str()) {
                        return Err(error(
                            "definition",
                            format!("{at} can't use {k}: it runs code on the server"),
                        ));
                    }
                    scan(v, at)?;
                }
                Ok(())
            }
            Json::Array(items) => items.iter().try_for_each(|v| scan(v, at)),
            _ => Ok(()),
        }
    }
    scan(value, at)?;
    Bson::try_from(value.clone()).map_err(|e| error("definition", format!("{at}: {e}")))
}

fn to_document(value: &Json, at: &str) -> Result<Document, Json> {
    match value {
        Json::Null => Ok(Document::new()),
        Json::Object(_) => match to_bson(value, at)? {
            Bson::Document(d) => Ok(d),
            _ => Err(error("definition", format!("{at} must be an object"))),
        },
        _ => Err(error("definition", format!("{at} must be an object"))),
    }
}

/// `filter`, or `{_id: id}` from `id` (a string that looks like an
/// `ObjectId` is one).
fn filter_of(with: &Map<String, Json>) -> Result<Document, Json> {
    if let Some(id) = with.get("id").filter(|v| !v.is_null()) {
        let id = match id {
            Json::String(s) => mongodb::bson::oid::ObjectId::parse_str(s)
                .map_or_else(|_| Bson::String(s.clone()), Bson::ObjectId),
            other => to_bson(other, "with.id")?,
        };
        let mut filter = to_document(with.get("filter").unwrap_or(&Json::Null), "with.filter")?;
        filter.insert("_id", id);
        return Ok(filter);
    }
    to_document(with.get("filter").unwrap_or(&Json::Null), "with.filter")
}

fn out(d: Document) -> Json {
    Bson::Document(d).into_relaxed_extjson()
}

impl Engine {
    /// Runs a `nosql.*` step.
    #[allow(clippy::too_many_lines)] // one arm per operation
    pub(crate) async fn nosql_step(
        &self,
        run_id: Uuid,
        org_id: Uuid,
        operation: Operation,
        input: &Json,
    ) -> EngineResult<Result<Json, Json>> {
        let database = input["database"].as_str().unwrap_or_default();
        let collection = input["collection"].as_str().unwrap_or_default().to_owned();
        let with = match &input["with"] {
            Json::Null => Map::new(),
            Json::Object(o) => o.clone(),
            _ => return Ok(Err(error("definition", "with must be an object"))),
        };
        let target = match self
            .database_target(
                Some(run_id),
                org_id,
                DatabaseFamily::Nosql,
                database,
                input["connection"].as_str(),
            )
            .await?
        {
            Ok(target) => target,
            Err(failure) => return Ok(Err(failure)),
        };
        if operation.writes() && target.profile.read_only {
            return Ok(Err(error(
                "read_only",
                format!(
                    "{database:?} is read only: {} can't run on it",
                    operation.name()
                ),
            )));
        }
        let timeout = statement_timeout(&target.profile, input);
        let max_bytes = self.egress.max_response_bytes();
        let profile_rows = u64::from(target.profile.max_rows);
        let key = target.pool_key();
        let conn = match self.databases.mongo.take(&key) {
            Some(conn) => conn,
            None => match Box::pin(connect(self, &target)).await {
                Ok(conn) => conn,
                Err(failure) => return Ok(Err(failure)),
            },
        };
        let coll = conn
            .client
            .database(&conn.database)
            .collection::<Document>(&collection);
        let run = async {
            match operation {
                Operation::Find => {
                    let filter = filter_of(&with)?;
                    let limit = with
                        .get("limit")
                        .and_then(Json::as_u64)
                        .map_or(profile_rows, |n| n.clamp(1, profile_rows));
                    let mut find = coll
                        .find(filter)
                        .max_time(timeout)
                        .limit(i64::try_from(limit + 1).unwrap_or(i64::MAX));
                    if let Some(p) = with.get("projection").filter(|v| !v.is_null()) {
                        find = find.projection(to_document(p, "with.projection")?);
                    }
                    if let Some(s) = with.get("sort").filter(|v| !v.is_null()) {
                        find = find.sort(to_document(s, "with.sort")?);
                    }
                    if let Some(n) = with.get("skip").and_then(Json::as_u64) {
                        find = find.skip(n);
                    }
                    let mut cursor = find.await.map_err(|e| driver_error(&e, &target))?;
                    let mut documents = Vec::new();
                    let mut bytes = 0usize;
                    let mut truncated = false;
                    while let Some(d) = cursor
                        .try_next()
                        .await
                        .map_err(|e| driver_error(&e, &target))?
                    {
                        let value = out(d);
                        let size = value.to_string().len();
                        if documents.len() as u64 >= limit || bytes + size > max_bytes {
                            truncated = true;
                            break;
                        }
                        bytes += size;
                        documents.push(value);
                    }
                    Ok(
                        json!({ "documents": documents, "count": documents.len(), "truncated": truncated }),
                    )
                }
                Operation::Get => {
                    let mut find = coll.find_one(filter_of(&with)?).max_time(timeout);
                    if let Some(p) = with.get("projection").filter(|v| !v.is_null()) {
                        find = find.projection(to_document(p, "with.projection")?);
                    }
                    let found = find.await.map_err(|e| driver_error(&e, &target))?;
                    Ok(json!({ "document": found.map(out) }))
                }
                Operation::Insert => {
                    if let Some(list) = with.get("documents") {
                        let Json::Array(items) = list else {
                            return Err(error("definition", "with.documents must be a list"));
                        };
                        let docs = items
                            .iter()
                            .map(|d| to_document(d, "with.documents"))
                            .collect::<Result<Vec<_>, _>>()?;
                        let done = coll
                            .insert_many(docs)
                            .await
                            .map_err(|e| driver_error(&e, &target))?;
                        let mut ids: Vec<(usize, Bson)> = done.inserted_ids.into_iter().collect();
                        ids.sort_by_key(|(i, _)| *i);
                        let ids: Vec<Json> = ids
                            .into_iter()
                            .map(|(_, id)| id.into_relaxed_extjson())
                            .collect();
                        Ok(json!({ "inserted_ids": ids, "count": ids.len() }))
                    } else {
                        let document = to_document(
                            with.get("document").unwrap_or(&Json::Null),
                            "with.document",
                        )?;
                        let done = coll
                            .insert_one(document)
                            .await
                            .map_err(|e| driver_error(&e, &target))?;
                        Ok(json!({ "inserted_id": done.inserted_id.into_relaxed_extjson() }))
                    }
                }
                Operation::Update => {
                    let filter = filter_of(&with)?;
                    let update =
                        to_document(with.get("update").unwrap_or(&Json::Null), "with.update")?;
                    if update.is_empty() || !update.keys().all(|k| k.starts_with('$')) {
                        return Err(error(
                            "definition",
                            "with.update is update operators, e.g. {\"$set\": {\"status\": \"done\"}}",
                        ));
                    }
                    let upsert = with.get("upsert").and_then(Json::as_bool).unwrap_or(false);
                    let many = with.get("many").and_then(Json::as_bool).unwrap_or(false);
                    let done = if many {
                        coll.update_many(filter, update).upsert(upsert).await
                    } else {
                        coll.update_one(filter, update).upsert(upsert).await
                    }
                    .map_err(|e| driver_error(&e, &target))?;
                    Ok(json!({
                        "matched": done.matched_count,
                        "modified": done.modified_count,
                        "upserted_id": done.upserted_id.map(Bson::into_relaxed_extjson),
                    }))
                }
                Operation::Delete => {
                    let filter = filter_of(&with)?;
                    let many = with.get("many").and_then(Json::as_bool).unwrap_or(false);
                    if many && filter.is_empty() {
                        return Err(error(
                            "definition",
                            "deleting many documents needs a filter that says which",
                        ));
                    }
                    let done = if many {
                        coll.delete_many(filter).await
                    } else {
                        coll.delete_one(filter).await
                    }
                    .map_err(|e| driver_error(&e, &target))?;
                    Ok(json!({ "deleted": done.deleted_count }))
                }
            }
        };
        let outcome = tokio::time::timeout(timeout + Duration::from_secs(1), run).await;
        // The driver may have found other servers while it ran.
        if let Err(failure) = conn.check_discovered(self).await {
            return Ok(Err(failure));
        }
        Ok(match outcome {
            Ok(result) => {
                let reusable =
                    !matches!(&result, Err(f) if f["kind"] == "connection" || f["kind"] == "auth");
                if reusable {
                    self.databases.mongo.put(key, conn);
                }
                result
            }
            Err(_) => Err(error(
                "timeout",
                format!("MongoDB didn't answer within {}s", timeout.as_secs()),
            )),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_operators_are_refused_anywhere() {
        assert!(to_bson(&json!({ "a": { "$where": "sleep(1000)" } }), "with.filter").is_err());
        assert!(to_bson(&json!({ "$or": [{ "$function": {} }] }), "with.filter").is_err());
        let d = to_bson(
            &json!({ "_id": { "$oid": "65a1b2c3d4e5f60718293a4b" }, "n": 1 }),
            "f",
        )
        .unwrap();
        assert!(matches!(
            d.as_document().unwrap().get("_id"),
            Some(Bson::ObjectId(_))
        ));
    }

    #[test]
    fn ids_become_object_ids_when_they_look_like_one() {
        let with = json!({ "id": "65a1b2c3d4e5f60718293a4b" });
        let f = filter_of(with.as_object().unwrap()).unwrap();
        assert!(matches!(f.get("_id"), Some(Bson::ObjectId(_))));
        let with = json!({ "id": "customer-7", "filter": { "active": true } });
        let f = filter_of(with.as_object().unwrap()).unwrap();
        assert_eq!(f.get_str("_id").unwrap(), "customer-7");
        assert!(f.get_bool("active").unwrap());
    }
}
