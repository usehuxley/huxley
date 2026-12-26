//! Azure Cosmos DB for `NoSQL` through its REST API (ADR-143).
//!
//! The database is the URL's path (`https://acme.documents.azure.com/crm`)
//! and a step's `collection` is a container. Requests are signed with the
//! account key (`type=master`) or carry an Entra token (`type=aad`).
//!
//! - **Finds** are SQL queries whose values are all parameters (`@p0`…);
//!   field names are quoted property paths (`c["a"]["b"]`) of characters
//!   checked to need no escaping. A filter that fixes the partition key
//!   runs in one partition and may sort; other finds run across
//!   partitions, which the gateway serves without sorting.
//! - **Items** are addressed by `id` and the partition key, read from the
//!   container (and kept five minutes): `key` holds both, `id` alone is
//!   enough when the partition key is `/id`.
//! - **Updates** are partial document updates (`set`, `remove`, `incr`; at
//!   most ten changes), so other fields are untouched.

use std::time::Duration;

use huxley_integrations::database::Credential;
use reqwest::StatusCode;
use serde_json::{Map, Value as Json, json};

use super::azure;
use super::nosql::{
    self, Cmp, Ctx, Operation, at_path, changes, conditions, found, keep, projection_of, sort_of,
};
use crate::walk::error;

/// The REST API version used.
const VERSION: &str = "2020-07-15";
/// Changes one partial update may make.
const MAX_PATCH: usize = 10;
/// System properties left out of documents.
const SYSTEM: &[&str] = &["_rid", "_self", "_attachments"];

/// Where the account is, and the database.
struct Account {
    origin: String,
    host: String,
    database: String,
}

fn account(ctx: &Ctx<'_>) -> Result<Account, Json> {
    let url = reqwest::Url::parse(&ctx.target.url)
        .map_err(|_| error("connection", "the database's URL isn't a URL"))?;
    let host = url.host_str().unwrap_or_default().to_owned();
    let origin = match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    };
    let database = ctx
        .target
        .at
        .database
        .clone()
        .ok_or_else(|| error("connection", "the URL doesn't name the database"))?;
    Ok(Account {
        origin,
        host,
        database,
    })
}

/// A request signed for `resource_type` and `link` (the resource's path
/// without encoding).
async fn request(
    ctx: &Ctx<'_>,
    a: &Account,
    method: reqwest::Method,
    resource_type: &str,
    link: &str,
    path: &str,
) -> Result<reqwest::RequestBuilder, Json> {
    let date = azure::http_date();
    let auth = if azure::credential(ctx)? == Credential::Entra {
        let token = azure::entra_token(
            ctx.engine,
            ctx.target,
            &format!("https://{}/.default", a.host),
        )
        .await?
        .0;
        format!("type=aad&ver=1.0&sig={}", token.as_str())
    } else {
        let key = azure::account_key(ctx)?;
        let text = format!(
            "{}\n{resource_type}\n{link}\n{}\n\n",
            method.as_str().to_ascii_lowercase(),
            date.to_ascii_lowercase()
        );
        format!("type=master&ver=1.0&sig={}", azure::sign(&key, &text))
    };
    Ok(ctx
        .http
        .request(method, format!("{}/{path}", a.origin))
        .header("x-ms-date", date)
        .header("x-ms-version", VERSION)
        .header("authorization", nosql::segment(&auth))
        .header("accept", "application/json"))
}

/// The container's partition key paths (`/tenant`), as field paths.
async fn partition_paths(
    ctx: &Ctx<'_>,
    a: &Account,
    container: &str,
) -> Result<Vec<Vec<String>>, Json> {
    let key = ctx.target.pool_key();
    let name = format!("cosmos:{}/{container}", a.database);
    let link = format!("dbs/{}/colls/{container}", a.database);
    let meta = if let Some(meta) = ctx.engine.databases.schemas.get(&key, &name) {
        meta
    } else {
        {
            let path = format!(
                "dbs/{}/colls/{}",
                nosql::segment(&a.database),
                nosql::segment(container)
            );
            let req = request(ctx, a, reqwest::Method::GET, "colls", &link, &path).await?;
            let (status, _, body) = ctx.send(req).await?;
            if !status.is_success() {
                return Err(ctx.failure(status, &body));
            }
            let meta = nosql::json_body(&body)?["partitionKey"].clone();
            ctx.engine
                .databases
                .schemas
                .put(&key, &name, meta.clone(), Duration::from_secs(300));
            meta
        }
    };
    let paths: Vec<Vec<String>> = meta["paths"].as_array().map_or_default(|list| {
        list.iter()
            .filter_map(Json::as_str)
            .map(|p| {
                p.trim_start_matches('/')
                    .split('/')
                    .map(str::to_owned)
                    .collect()
            })
            .collect()
    });
    if paths.is_empty() {
        return Err(error(
            "database",
            format!("can't read container {container:?}'s partition key"),
        ));
    }
    Ok(paths)
}

/// The partition key header's value.
fn partition_header(values: &[Json]) -> String {
    Json::Array(values.to_vec()).to_string()
}

/// A document's partition key values, if it has them.
fn partition_values(document: &Json, paths: &[Vec<String>]) -> Option<Vec<Json>> {
    paths
        .iter()
        .map(|p| at_path(document, p).cloned())
        .collect()
}

fn path_text(path: &[String]) -> String {
    path.join(".")
}

/// The item a step's `key` (or `id`) names: its id and partition key.
fn item_of(
    with: &Map<String, Json>,
    paths: &[Vec<String>],
) -> Result<Option<(String, Vec<Json>)>, Json> {
    let mut key = match with.get("key") {
        None | Some(Json::Null) => Map::new(),
        Some(Json::Object(k)) => k.clone(),
        Some(_) => {
            return Err(error(
                "definition",
                "with.key is an object of the item's key fields",
            ));
        }
    };
    if let Some(id) = with.get("id").filter(|v| !v.is_null()) {
        key.insert("id".into(), id.clone());
    }
    if key.is_empty() {
        return Ok(None);
    }
    let key = Json::Object(key);
    let id = match &key["id"] {
        Json::String(id) if !id.is_empty() => id.clone(),
        _ => {
            return Err(error(
                "definition",
                "the item's id (with.id or with.key.id) is text",
            ));
        }
    };
    let values = partition_values(&key, paths).ok_or_else(|| {
        error(
            "definition",
            format!(
                "with.key needs the partition key {} as well as the id",
                paths
                    .iter()
                    .map(|p| path_text(p))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
    })?;
    Ok(Some((id, values)))
}

/// A quoted property path: `c["a"]["b"]` (names never hold `"` or `\`).
fn property(path: &[String]) -> String {
    let mut out = String::from("c");
    for part in path {
        out.push_str("[\"");
        out.push_str(part);
        out.push_str("\"]");
    }
    out
}

/// The query for a find: SQL with every value a parameter, and the
/// partition its filter fixes, if it does.
fn query(
    with: &Map<String, Json>,
    paths: &[Vec<String>],
    top: Option<u64>,
) -> Result<(Json, Option<Vec<Json>>), Json> {
    let conds = conditions(with.get("filter"))?;
    let mut parameters = Vec::new();
    let mut clauses = Vec::new();
    for cond in &conds {
        let name = format!("@p{}", parameters.len());
        let field = property(&cond.path);
        let clause = match cond.cmp {
            Cmp::Exists if cond.value == Json::Bool(true) => format!("IS_DEFINED({field})"),
            Cmp::Exists => format!("NOT IS_DEFINED({field})"),
            Cmp::In => {
                parameters.push(json!({ "name": name, "value": cond.value }));
                format!("ARRAY_CONTAINS({name}, {field})")
            }
            cmp => {
                parameters.push(json!({ "name": name, "value": cond.value }));
                format!("{field} {} {name}", cmp.infix().unwrap_or("="))
            }
        };
        clauses.push(clause);
    }
    let partition: Option<Vec<Json>> = paths
        .iter()
        .map(|p| {
            conds
                .iter()
                .find(|c| c.cmp == Cmp::Eq && &c.path == p)
                .map(|c| c.value.clone())
        })
        .collect();
    let fields = projection_of(with)?;
    let select = if fields.is_empty() {
        "*".to_owned()
    } else {
        let parts: Vec<String> = fields
            .iter()
            .map(|f| format!("\"{f}\": {}", property(std::slice::from_ref(f))))
            .collect();
        format!("VALUE {{{}}}", parts.join(", "))
    };
    let top = match (top, &partition) {
        (Some(n), Some(_)) => format!("TOP {n} "),
        _ => String::new(),
    };
    let mut sql = format!("SELECT {top}{select} FROM c");
    if !clauses.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&clauses.join(" AND "));
    }
    let sort = sort_of(with)?;
    if !sort.is_empty() {
        if partition.is_none() {
            return Err(error(
                "definition",
                format!(
                    "Cosmos DB sorts within one partition: put the partition key ({}) in with.filter",
                    paths
                        .iter()
                        .map(|p| path_text(p))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }
        let parts: Vec<String> = sort
            .iter()
            .map(|(p, asc)| format!("{} {}", property(p), if *asc { "ASC" } else { "DESC" }))
            .collect();
        sql.push_str(" ORDER BY ");
        sql.push_str(&parts.join(", "));
    }
    Ok((json!({ "query": sql, "parameters": parameters }), partition))
}

/// A document without the system properties no one needs.
fn clean(mut document: Json) -> Json {
    if let Some(o) = document.as_object_mut() {
        for name in SYSTEM {
            o.remove(*name);
        }
    }
    document
}

/// Runs a query: at most `limit` documents (and whether there were more).
async fn search(
    ctx: &Ctx<'_>,
    a: &Account,
    container: &str,
    paths: &[Vec<String>],
    with: &Map<String, Json>,
    limit: u64,
) -> Result<(Vec<Json>, bool), Json> {
    let (body, partition) = query(with, paths, Some(limit + 1))?;
    let link = format!("dbs/{}/colls/{container}", a.database);
    let path = format!(
        "dbs/{}/colls/{}/docs",
        nosql::segment(&a.database),
        nosql::segment(container)
    );
    let mut documents = Vec::new();
    let mut bytes = 0;
    let mut continuation: Option<String> = None;
    for _ in 0..nosql::MAX_PAGES {
        let mut req = request(ctx, a, reqwest::Method::POST, "docs", &link, &path)
            .await?
            .header("content-type", "application/query+json")
            .header("x-ms-documentdb-isquery", "True")
            .header("x-ms-max-item-count", (limit + 1).min(1000).to_string())
            .body(body.to_string());
        req = match &partition {
            Some(values) => req.header("x-ms-documentdb-partitionkey", partition_header(values)),
            None => req.header("x-ms-documentdb-query-enablecrosspartition", "True"),
        };
        if let Some(c) = &continuation {
            req = req.header("x-ms-continuation", c);
        }
        let (status, headers, answer) = ctx.send(req).await?;
        if !status.is_success() {
            return Err(ctx.failure(status, &answer));
        }
        let answer = nosql::json_body(&answer)?;
        for document in answer["Documents"].as_array().cloned().unwrap_or_default() {
            if keep(
                &mut documents,
                &mut bytes,
                clean(document),
                limit,
                ctx.max_bytes,
            ) {
                return Ok((documents, true));
            }
        }
        continuation = headers
            .get("x-ms-continuation")
            .and_then(|v| v.to_str().ok())
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        if continuation.is_none() {
            break;
        }
    }
    Ok((documents, continuation.is_some()))
}

/// The items an update or delete works on: the one `key` names, or those
/// its filter finds (one, or up to the limit with `many`).
async fn targets(
    ctx: &Ctx<'_>,
    a: &Account,
    container: &str,
    paths: &[Vec<String>],
) -> Result<(Vec<(String, Vec<Json>)>, bool), Json> {
    let keyed = item_of(&ctx.with, paths)?;
    let has_filter = ctx.with.get("filter").is_some_and(|f| !f.is_null());
    match keyed {
        Some(_) if has_filter => Err(error(
            "definition",
            "give the item's key (with.key or with.id) or with.filter, not both",
        )),
        Some(item) => Ok((vec![item], true)),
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
            with.remove("projection");
            with.remove("sort");
            let (documents, _) = search(ctx, a, container, paths, &with, limit).await?;
            let items = documents
                .iter()
                .filter_map(|d| Some((d["id"].as_str()?.to_owned(), partition_values(d, paths)?)))
                .collect();
            Ok((items, false))
        }
    }
}

/// A JSON pointer for a field path.
fn pointer(path: &[String]) -> String {
    path.iter().fold(String::new(), |mut out, p| {
        out.push('/');
        out.push_str(&p.replace('~', "~0").replace('/', "~1"));
        out
    })
}

/// Checks the account and database answer (Test Connection).
pub(crate) async fn ping(ctx: &Ctx<'_>) -> Result<String, Json> {
    let a = account(ctx)?;
    let link = format!("dbs/{}", a.database);
    let req = request(
        ctx,
        &a,
        reqwest::Method::GET,
        "dbs",
        &link,
        &format!("dbs/{}", nosql::segment(&a.database)),
    )
    .await?;
    let (status, _, body) = ctx.send(req).await?;
    if !status.is_success() {
        return Err(ctx.failure(status, &body));
    }
    Ok(format!("Cosmos DB, database {}", a.database))
}

/// Runs a step's operation.
#[allow(clippy::too_many_lines)] // one arm per operation
pub(crate) async fn run(ctx: &Ctx<'_>) -> Result<Json, Json> {
    let a = account(ctx)?;
    let container = nosql::collection(
        ctx,
        |c| !matches!(c, '/' | '\\' | '?' | '#' | '"') && !c.is_control(),
        "no / \\ ? # or quotes",
    )?;
    ctx.refuse(&["skip"], "use a filter instead")?;
    let paths = partition_paths(ctx, &a, &container).await?;
    let doc_link = |id: &str| format!("dbs/{}/colls/{container}/docs/{id}", a.database);
    let doc_path = |id: &str| {
        format!(
            "dbs/{}/colls/{}/docs/{}",
            nosql::segment(&a.database),
            nosql::segment(&container),
            nosql::segment(id)
        )
    };
    match ctx.operation {
        Operation::Find => {
            if ctx.with.get("id").is_some() || ctx.with.get("key").is_some() {
                return Err(error(
                    "definition",
                    "a find takes a filter; nosql.get takes a key",
                ));
            }
            let (documents, truncated) =
                search(ctx, &a, &container, &paths, &ctx.with, ctx.limit()).await?;
            Ok(found(&documents, truncated))
        }
        Operation::Get => {
            let document = if let Some((id, values)) = item_of(&ctx.with, &paths)? {
                {
                    let req = request(
                        ctx,
                        &a,
                        reqwest::Method::GET,
                        "docs",
                        &doc_link(&id),
                        &doc_path(&id),
                    )
                    .await?
                    .header("x-ms-documentdb-partitionkey", partition_header(&values));
                    let (status, _, body) = ctx.send(req).await?;
                    match status {
                        StatusCode::NOT_FOUND => Json::Null,
                        s if s.is_success() => {
                            let document = clean(nosql::json_body(&body)?);
                            let fields = projection_of(&ctx.with)?;
                            if fields.is_empty() {
                                document
                            } else {
                                Json::Object(
                                    fields
                                        .iter()
                                        .filter_map(|f| Some((f.clone(), document.get(f)?.clone())))
                                        .collect(),
                                )
                            }
                        }
                        s => return Err(ctx.failure(s, &body)),
                    }
                }
            } else {
                let (documents, _) = search(ctx, &a, &container, &paths, &ctx.with, 1).await?;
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
            for (i, mut document) in list.into_iter().enumerate() {
                let Some(o) = document.as_object_mut() else {
                    return Err(error("definition", format!("document {i} isn't an object")));
                };
                if o.get("id").is_none_or(Json::is_null) {
                    o.insert("id".into(), json!(uuid::Uuid::now_v7().to_string()));
                }
                let id = o["id"]
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| error("definition", format!("document {i}'s id is text")))?;
                let values = partition_values(&document, &paths).ok_or_else(|| {
                    error(
                        "definition",
                        format!(
                            "document {i} needs its partition key {}",
                            paths
                                .iter()
                                .map(|p| path_text(p))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    )
                })?;
                let link = format!("dbs/{}/colls/{container}", a.database);
                let path = format!(
                    "dbs/{}/colls/{}/docs",
                    nosql::segment(&a.database),
                    nosql::segment(&container)
                );
                let req = request(ctx, &a, reqwest::Method::POST, "docs", &link, &path)
                    .await?
                    .header("content-type", "application/json")
                    .header("x-ms-documentdb-partitionkey", partition_header(&values))
                    .body(document.to_string());
                let (status, _, body) = ctx.send(req).await?;
                if !status.is_success() {
                    let mut failure = ctx.failure(status, &body);
                    if i > 0 {
                        failure["inserted_ids"] = json!(ids);
                    }
                    return Err(failure);
                }
                ids.push(json!(id));
            }
            Ok(nosql::inserted(ids, many))
        }
        Operation::Update => {
            let changes = changes(ctx.with.get("update"))?;
            if changes.len() > MAX_PATCH {
                return Err(error(
                    "definition",
                    format!("Cosmos DB changes at most {MAX_PATCH} fields in one update"),
                ));
            }
            let mut operations = Vec::new();
            for (path, value) in &changes.set {
                operations.push(json!({ "op": "set", "path": pointer(path), "value": value }));
            }
            for path in &changes.unset {
                operations.push(json!({ "op": "remove", "path": pointer(path) }));
            }
            for (path, value) in &changes.inc {
                operations.push(json!({ "op": "incr", "path": pointer(path), "value": value }));
            }
            let body = json!({ "operations": operations }).to_string();
            let (items, keyed) = targets(ctx, &a, &container, &paths).await?;
            let mut matched = 0u64;
            let mut upserted = Json::Null;
            for (id, values) in &items {
                let req = request(
                    ctx,
                    &a,
                    reqwest::Method::PATCH,
                    "docs",
                    &doc_link(id),
                    &doc_path(id),
                )
                .await?
                .header("content-type", "application/json_patch+json")
                .header("x-ms-documentdb-partitionkey", partition_header(values))
                .body(body.clone());
                let (status, _, answer) = ctx.send(req).await?;
                match status {
                    StatusCode::NOT_FOUND if keyed && ctx.upsert() => {
                        // No such item: make one from the key and the changes.
                        let mut document = json!({ "id": id });
                        for (path, value) in paths.iter().zip(values) {
                            set_path(&mut document, path, value.clone());
                        }
                        for (path, value) in changes.set.iter().chain(&changes.inc) {
                            set_path(&mut document, path, value.clone());
                        }
                        let link = format!("dbs/{}/colls/{container}", a.database);
                        let path = format!(
                            "dbs/{}/colls/{}/docs",
                            nosql::segment(&a.database),
                            nosql::segment(&container)
                        );
                        let req = request(ctx, &a, reqwest::Method::POST, "docs", &link, &path)
                            .await?
                            .header("content-type", "application/json")
                            .header("x-ms-documentdb-partitionkey", partition_header(values))
                            .body(document.to_string());
                        let (status, _, answer) = ctx.send(req).await?;
                        if !status.is_success() {
                            return Err(ctx.failure(status, &answer));
                        }
                        upserted = json!(id);
                    }
                    StatusCode::NOT_FOUND => {}
                    s if s.is_success() => matched += 1,
                    s => return Err(ctx.failure(s, &answer)),
                }
            }
            Ok(json!({ "matched": matched, "modified": matched, "upserted_id": upserted }))
        }
        Operation::Delete => {
            let (items, _) = targets(ctx, &a, &container, &paths).await?;
            let mut deleted = 0u64;
            for (id, values) in &items {
                let req = request(
                    ctx,
                    &a,
                    reqwest::Method::DELETE,
                    "docs",
                    &doc_link(id),
                    &doc_path(id),
                )
                .await?
                .header("x-ms-documentdb-partitionkey", partition_header(values));
                let (status, _, answer) = ctx.send(req).await?;
                match status {
                    StatusCode::NOT_FOUND => {}
                    s if s.is_success() => deleted += 1,
                    s => return Err(ctx.failure(s, &answer)),
                }
            }
            Ok(json!({ "deleted": deleted }))
        }
    }
}

/// Sets `path` in a document, making objects on the way.
fn set_path(document: &mut Json, path: &[String], value: Json) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut at = document;
    for p in parents {
        if !at[p.as_str()].is_object() {
            at[p.as_str()] = json!({});
        }
        at = &mut at[p.as_str()];
    }
    at[last.as_str()] = value;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<Vec<String>> {
        list.iter()
            .map(|p| p.split('.').map(str::to_owned).collect())
            .collect()
    }

    #[test]
    fn finds_are_parameterized_queries() {
        let with = json!({
            "filter": { "tenant": "acme", "n": { "$gte": 2 }, "tags": { "$in": ["a"] },
                        "gone": { "$exists": false }, "a.b": "x\"y" },
            "sort": { "n": -1 }, "projection": { "name": 1 } });
        let (body, partition) =
            query(with.as_object().unwrap(), &paths(&["tenant"]), Some(6)).unwrap();
        assert_eq!(partition, Some(vec![json!("acme")]));
        let sql = body["query"].as_str().unwrap();
        assert!(
            sql.starts_with("SELECT TOP 6 VALUE {\"name\": c[\"name\"]} FROM c WHERE "),
            "{sql}"
        );
        assert!(sql.contains("c[\"n\"] >= @p"), "{sql}");
        assert!(sql.contains("ARRAY_CONTAINS(@p"), "{sql}");
        assert!(sql.contains("NOT IS_DEFINED(c[\"gone\"])"), "{sql}");
        assert!(sql.ends_with("ORDER BY c[\"n\"] DESC"), "{sql}");
        // Values are never in the text.
        assert!(
            !sql.contains("acme") && !sql.contains("x\\\"y") && !sql.contains("x\"y"),
            "{sql}"
        );
        assert_eq!(body["parameters"].as_array().unwrap().len(), 4);
        // Across partitions: no TOP, and no sorting.
        let with = json!({ "filter": { "n": 1 } });
        let (body, partition) =
            query(with.as_object().unwrap(), &paths(&["tenant"]), Some(6)).unwrap();
        assert_eq!(partition, None);
        assert_eq!(body["query"], "SELECT * FROM c WHERE c[\"n\"] = @p0");
        let with = json!({ "filter": { "n": 1 }, "sort": { "n": 1 } });
        assert!(query(with.as_object().unwrap(), &paths(&["tenant"]), None).is_err());
    }

    #[test]
    fn items_are_named_by_id_and_partition_key() {
        let p = paths(&["tenant"]);
        let with = json!({ "key": { "id": "1", "tenant": "acme" } });
        assert_eq!(
            item_of(with.as_object().unwrap(), &p).unwrap(),
            Some(("1".into(), vec![json!("acme")]))
        );
        let with = json!({ "id": "1" });
        assert!(item_of(with.as_object().unwrap(), &p).is_err());
        assert_eq!(
            item_of(with.as_object().unwrap(), &paths(&["id"])).unwrap(),
            Some(("1".into(), vec![json!("1")]))
        );
        assert_eq!(pointer(&["a/b".into(), "c~".into()]), "/a~1b/c~0");
    }
}
