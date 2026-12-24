//! Amazon `DynamoDB` through its JSON API (ADR-143), signed with an IAM
//! access key (`SigV4`, by the `aws-sigv4` crate).
//!
//! A step's `collection` is a table. Its key schema is read with
//! `DescribeTable` (and kept five minutes), so that:
//!
//! - a find whose filter fixes the partition key is a `Query` (which may
//!   sort by the sort key), and any other find a `Scan`;
//! - `key` is the item's key attributes, and `id` the partition key's
//!   value for a table without a sort key.
//!
//! Every name in an expression is a placeholder (`#n0`) and every value an
//! attribute value (`:v0`): nothing from a step is pasted into one.
//! Values are plain JSON both ways: numbers stay numbers when that's
//! exact (and are text otherwise), binary is `{"base64": …}`.

use std::time::{Duration, SystemTime};

use aws_credential_types::Credentials;
use aws_sigv4::http_request::{SignableBody, SignableRequest, SigningSettings, sign as sigv4};
use aws_sigv4::sign::v4;
use aws_smithy_runtime_api::client::identity::Identity;
use huxley_integrations::database::{self as db, Credential};
use serde_json::{Map, Value as Json, json};

use super::nosql::{
    self, Cmp, Cond, Ctx, Operation, changes, conditions, found, keep, projection_of, sort_of,
};
use crate::walk::error;

/// The API's target prefix.
const API: &str = "DynamoDB_20120810";

/// A table's key: the partition key's name, and the sort key's.
#[derive(Debug, Clone, PartialEq, Eq)]
struct KeySchema {
    hash: String,
    range: Option<String>,
}

impl KeySchema {
    fn names(&self) -> Vec<&str> {
        std::iter::once(self.hash.as_str())
            .chain(self.range.as_deref())
            .collect()
    }
}

/// Signs and sends one API call.
async fn call(ctx: &Ctx<'_>, action: &str, body: &Json) -> Result<Json, Json> {
    if let Ok(chosen) = super::azure::credential(ctx)
        && chosen != Credential::Key
    {
        return Err(error("connection", "DynamoDB signs in with an access key"));
    }
    if ctx.target.username.trim().is_empty() || ctx.target.password.is_empty() {
        return Err(error(
            "connection",
            "the connection needs an access key ID and a secret access key",
        ));
    }
    let mut url = reqwest::Url::parse(&ctx.target.url)
        .map_err(|_| error("connection", "the database's URL isn't a URL"))?;
    let region = db::region_of(&ctx.target.url)
        .ok_or_else(|| error("connection", "the URL doesn't name the region"))?;
    url.set_query(None);
    url.set_path("/");
    let bytes = body.to_string().into_bytes();
    let target = format!("{API}.{action}");
    let headers = [
        ("content-type", "application/x-amz-json-1.0"),
        ("x-amz-target", target.as_str()),
    ];
    let identity: Identity = Credentials::new(
        ctx.target.username.trim(),
        ctx.target.password.trim(),
        None,
        None,
        "huxley-connection",
    )
    .into();
    let fail = |e: &dyn std::fmt::Display| error("connection", format!("signing for AWS: {e}"));
    let params = v4::SigningParams::builder()
        .identity(&identity)
        .region(&region)
        .name("dynamodb")
        .time(SystemTime::now())
        .settings(SigningSettings::default())
        .build()
        .map_err(|e| fail(&e))?
        .into();
    let signable = SignableRequest::new(
        "POST",
        url.as_str(),
        headers.iter().copied(),
        SignableBody::Bytes(&bytes),
    )
    .map_err(|e| fail(&e))?;
    let (instructions, _) = sigv4(signable, &params).map_err(|e| fail(&e))?.into_parts();
    let (signed, _) = instructions.into_parts();
    let mut req = ctx.http.post(url.as_str());
    for (name, value) in headers {
        req = req.header(name, value);
    }
    for h in signed {
        req = req.header(h.name(), h.value());
    }
    let (status, _, answer) = ctx.send(req.body(bytes)).await?;
    if !status.is_success() {
        return Err(ctx.failure(status, &answer));
    }
    nosql::json_body(&answer)
}

/// A table's key schema, from `DescribeTable`.
async fn key_schema(ctx: &Ctx<'_>, table: &str) -> Result<KeySchema, Json> {
    let key = ctx.target.pool_key();
    let name = format!("dynamodb:{table}");
    let schema = if let Some(schema) = ctx.engine.databases.schemas.get(&key, &name) {
        schema
    } else {
        {
            let answer = call(ctx, "DescribeTable", &json!({ "TableName": table })).await?;
            let schema = answer["Table"]["KeySchema"].clone();
            ctx.engine
                .databases
                .schemas
                .put(&key, &name, schema.clone(), Duration::from_secs(300));
            schema
        }
    };
    let of = |kind: &str| {
        schema
            .as_array()?
            .iter()
            .find(|k| k["KeyType"] == kind)
            .and_then(|k| k["AttributeName"].as_str())
            .map(str::to_owned)
    };
    let hash = of("HASH").ok_or_else(|| {
        error(
            "database",
            format!("can't read table {table:?}'s key schema"),
        )
    })?;
    Ok(KeySchema {
        hash,
        range: of("RANGE"),
    })
}

/// A JSON value as a `DynamoDB` attribute value.
fn to_av(value: &Json) -> Json {
    match value {
        Json::Null => json!({ "NULL": true }),
        Json::Bool(b) => json!({ "BOOL": b }),
        Json::Number(n) => json!({ "N": n.to_string() }),
        Json::String(s) => json!({ "S": s }),
        Json::Array(list) => json!({ "L": list.iter().map(to_av).collect::<Vec<_>>() }),
        Json::Object(o) => {
            if o.len() == 1
                && let Some(Json::String(b)) = o.get("base64")
            {
                return json!({ "B": b });
            }
            if o.len() == 1
                && let Some(Json::String(d)) = o.get("$date")
            {
                return json!({ "S": d });
            }
            json!({ "M": o.iter().map(|(k, v)| (k.clone(), to_av(v))).collect::<Map<_, _>>() })
        }
    }
}

/// A `DynamoDB` number as JSON: a number when exact, text otherwise.
fn number(text: &str) -> Json {
    if let Ok(n) = text.parse::<i64>() {
        return json!(n);
    }
    if let Ok(n) = text.parse::<u64>() {
        return json!(n);
    }
    if let Ok(f) = text.parse::<f64>()
        && f.is_finite()
        && f.to_string() == text
    {
        return json!(f);
    }
    json!(text)
}

/// An attribute value as JSON.
fn from_av(av: &Json) -> Json {
    let Some((kind, v)) = av.as_object().and_then(|o| o.iter().next()) else {
        return Json::Null;
    };
    match kind.as_str() {
        "S" | "BOOL" | "SS" => v.clone(),
        "N" => number(v.as_str().unwrap_or_default()),
        "B" => json!({ "base64": v }),
        "M" => Json::Object(
            v.as_object()
                .map(|m| m.iter().map(|(k, v)| (k.clone(), from_av(v))).collect())
                .unwrap_or_default(),
        ),
        "L" => Json::Array(
            v.as_array()
                .map(|l| l.iter().map(from_av).collect())
                .unwrap_or_default(),
        ),
        "NS" => Json::Array(
            v.as_array()
                .map(|l| {
                    l.iter()
                        .map(|n| number(n.as_str().unwrap_or_default()))
                        .collect()
                })
                .unwrap_or_default(),
        ),
        "BS" => Json::Array(
            v.as_array()
                .map(|l| l.iter().map(|b| json!({ "base64": b })).collect())
                .unwrap_or_default(),
        ),
        _ => Json::Null,
    }
}

fn item_out(item: &Json) -> Json {
    Json::Object(
        item.as_object()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), from_av(v))).collect())
            .unwrap_or_default(),
    )
}

/// Names and values for an expression: everything a placeholder.
#[derive(Default)]
struct Expr {
    names: Map<String, Json>,
    values: Map<String, Json>,
}

impl Expr {
    fn name(&mut self, path: &[String]) -> String {
        path.iter()
            .map(|part| {
                if let Some((k, _)) = self.names.iter().find(|(_, v)| v.as_str() == Some(part)) {
                    return k.clone();
                }
                let k = format!("#n{}", self.names.len());
                self.names.insert(k.clone(), json!(part));
                k
            })
            .collect::<Vec<_>>()
            .join(".")
    }

    fn value(&mut self, value: &Json) -> String {
        let k = format!(":v{}", self.values.len());
        self.values.insert(k.clone(), to_av(value));
        k
    }

    fn condition(&mut self, cond: &Cond) -> String {
        let field = self.name(&cond.path);
        match cond.cmp {
            Cmp::Exists if cond.value == Json::Bool(true) => format!("attribute_exists({field})"),
            Cmp::Exists => format!("attribute_not_exists({field})"),
            Cmp::In => {
                let list = cond.value.as_array().cloned().unwrap_or_default();
                let values: Vec<String> = list.iter().map(|v| self.value(v)).collect();
                format!("{field} IN ({})", values.join(", "))
            }
            cmp => {
                let v = self.value(&cond.value);
                format!("{field} {} {v}", cmp.infix().unwrap_or("="))
            }
        }
    }

    /// Adds the names and values to a request.
    fn into(self, body: &mut Json) {
        if !self.names.is_empty() {
            body["ExpressionAttributeNames"] = Json::Object(self.names);
        }
        if !self.values.is_empty() {
            body["ExpressionAttributeValues"] = Json::Object(self.values);
        }
    }
}

/// A `Query` or `Scan` for a find: at most `limit` items, and whether
/// there were more.
#[allow(clippy::too_many_lines)] // query planning, then paging
async fn search(
    ctx: &Ctx<'_>,
    table: &str,
    schema: &KeySchema,
    with: &Map<String, Json>,
    limit: u64,
) -> Result<(Vec<Json>, bool), Json> {
    let conds = conditions(with.get("filter"))?;
    let is_key = |c: &Cond, name: &str| c.path.len() == 1 && c.path[0] == name;
    let hash_eq = conds
        .iter()
        .position(|c| c.cmp == Cmp::Eq && is_key(c, &schema.hash));
    let mut expr = Expr::default();
    let mut body = json!({ "TableName": table, "Limit": (limit + 1).min(1000) });
    let action = if let Some(at) = hash_eq {
        let mut key_parts = vec![expr.condition(&conds[at])];
        let mut rest: Vec<&Cond> = Vec::new();
        let mut range_conds: Vec<&Cond> = Vec::new();
        for (i, c) in conds.iter().enumerate() {
            if i == at {
                continue;
            }
            match &schema.range {
                Some(r) if is_key(c, r) => range_conds.push(c),
                _ if is_key(c, &schema.hash) => {
                    return Err(error(
                        "definition",
                        format!("with.filter: {} is fixed once", schema.hash),
                    ));
                }
                _ => rest.push(c),
            }
        }
        match range_conds.as_slice() {
            [] => {}
            [c] if c.cmp.infix().is_some() && c.cmp != Cmp::Ne => {
                key_parts.push(expr.condition(c));
            }
            [a, b] if matches!((a.cmp, b.cmp), (Cmp::Gte, Cmp::Lte) | (Cmp::Lte, Cmp::Gte)) => {
                let (low, high) = if a.cmp == Cmp::Gte { (a, b) } else { (b, a) };
                let field = expr.name(&low.path);
                let l = expr.value(&low.value);
                let h = expr.value(&high.value);
                key_parts.push(format!("{field} BETWEEN {l} AND {h}"));
            }
            _ => {
                return Err(error(
                    "definition",
                    "with.filter: DynamoDB compares the sort key once ($eq, $gt, $gte, $lt, $lte, or $gte with $lte)",
                ));
            }
        }
        body["KeyConditionExpression"] = json!(key_parts.join(" AND "));
        if !rest.is_empty() {
            let parts: Vec<String> = rest.iter().map(|c| expr.condition(c)).collect();
            body["FilterExpression"] = json!(parts.join(" AND "));
        }
        let sort = sort_of(with)?;
        match (sort.as_slice(), &schema.range) {
            ([], _) => {}
            ([(path, asc)], Some(r)) if path.len() == 1 && &path[0] == r => {
                body["ScanIndexForward"] = json!(asc);
            }
            _ => {
                return Err(error(
                    "definition",
                    "with.sort: DynamoDB sorts by the table's sort key only",
                ));
            }
        }
        "Query"
    } else {
        if !sort_of(with)?.is_empty() {
            return Err(error(
                "definition",
                format!(
                    "with.sort: DynamoDB sorts by the sort key within one partition: put {} in with.filter",
                    schema.hash
                ),
            ));
        }
        if !conds.is_empty() {
            let parts: Vec<String> = conds.iter().map(|c| expr.condition(c)).collect();
            body["FilterExpression"] = json!(parts.join(" AND "));
        }
        "Scan"
    };
    let fields = projection_of(with)?;
    if !fields.is_empty() {
        let names: Vec<String> = fields
            .iter()
            .map(|f| expr.name(std::slice::from_ref(f)))
            .collect();
        body["ProjectionExpression"] = json!(names.join(", "));
    }
    expr.into(&mut body);
    let mut documents = Vec::new();
    let mut bytes = 0;
    for _ in 0..nosql::MAX_PAGES {
        let answer = call(ctx, action, &body).await?;
        for item in answer["Items"].as_array().cloned().unwrap_or_default() {
            if keep(
                &mut documents,
                &mut bytes,
                item_out(&item),
                limit,
                ctx.max_bytes,
            ) {
                return Ok((documents, true));
            }
        }
        match answer.get("LastEvaluatedKey") {
            Some(next) if !next.is_null() => body["ExclusiveStartKey"] = next.clone(),
            _ => return Ok((documents, false)),
        }
    }
    Ok((documents, true))
}

/// The item key a step names: `key`, or `id` for a table without a sort
/// key.
fn key_of(with: &Map<String, Json>, schema: &KeySchema) -> Result<Option<Map<String, Json>>, Json> {
    let key = match (
        with.get("key").filter(|k| !k.is_null()),
        with.get("id").filter(|k| !k.is_null()),
    ) {
        (None, None) => return Ok(None),
        (Some(Json::Object(k)), None) => k.clone(),
        (None, Some(id)) if schema.range.is_none() => {
            Map::from_iter([(schema.hash.clone(), id.clone())])
        }
        (None, Some(_)) => {
            return Err(error(
                "definition",
                format!(
                    "the table has a sort key: give with.key with {} and {}",
                    schema.hash,
                    schema.range.as_deref().unwrap_or_default()
                ),
            ));
        }
        _ => return Err(error("definition", "give with.key (an object) or with.id")),
    };
    let names = schema.names();
    for name in &names {
        if !key.contains_key(*name) {
            return Err(error("definition", format!("with.key needs {name}")));
        }
    }
    if let Some(extra) = key.keys().find(|k| !names.contains(&k.as_str())) {
        return Err(error(
            "definition",
            format!(
                "with.key has {extra:?}, which isn't a key attribute ({})",
                names.join(", ")
            ),
        ));
    }
    Ok(Some(key))
}

fn marshal(map: &Map<String, Json>) -> Json {
    Json::Object(map.iter().map(|(k, v)| (k.clone(), to_av(v))).collect())
}

/// The key attributes of an item (as JSON), if it has them all.
fn key_from(document: &Json, schema: &KeySchema) -> Option<Map<String, Json>> {
    schema
        .names()
        .into_iter()
        .map(|n| Some((n.to_owned(), document.get(n)?.clone())))
        .collect()
}

/// The items an update or delete works on.
async fn targets(
    ctx: &Ctx<'_>,
    table: &str,
    schema: &KeySchema,
) -> Result<(Vec<Map<String, Json>>, bool), Json> {
    let keyed = key_of(&ctx.with, schema)?;
    let has_filter = ctx.with.get("filter").is_some_and(|f| !f.is_null());
    match keyed {
        Some(_) if has_filter => Err(error(
            "definition",
            "give the item's key (with.key or with.id) or with.filter, not both",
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
            with.remove("sort");
            with.insert(
                "projection".into(),
                Json::Object(
                    schema
                        .names()
                        .into_iter()
                        .map(|n| (n.to_owned(), json!(1)))
                        .collect(),
                ),
            );
            let (items, _) = search(ctx, table, schema, &with, limit).await?;
            Ok((
                items.iter().filter_map(|d| key_from(d, schema)).collect(),
                false,
            ))
        }
    }
}

/// Checks the endpoint answers and the key signs (Test Connection).
pub(crate) async fn ping(ctx: &Ctx<'_>) -> Result<String, Json> {
    let region = db::region_of(&ctx.target.url).unwrap_or_default();
    match call(ctx, "ListTables", &json!({ "Limit": 1 })).await {
        Ok(_) => Ok(format!("DynamoDB in {region}")),
        // Signed in, but the key may only use some tables.
        Err(f) if f["code"] == "AccessDeniedException" => Ok(format!(
            "DynamoDB in {region} (signed in; this key can't list tables)"
        )),
        Err(f) => Err(f),
    }
}

/// Runs a step's operation.
#[allow(clippy::too_many_lines)] // one arm per operation
pub(crate) async fn run(ctx: &Ctx<'_>) -> Result<Json, Json> {
    let table = nosql::collection(
        ctx,
        |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'),
        "letters, digits, _ - and .",
    )?;
    ctx.refuse(&["skip"], "use a filter instead")?;
    let schema = key_schema(ctx, &table).await?;
    match ctx.operation {
        Operation::Find => {
            if ctx.with.get("id").is_some() || ctx.with.get("key").is_some() {
                return Err(error(
                    "definition",
                    "a find takes a filter; nosql.get takes a key",
                ));
            }
            let (documents, truncated) =
                search(ctx, &table, &schema, &ctx.with, ctx.limit()).await?;
            Ok(found(&documents, truncated))
        }
        Operation::Get => {
            let document = if let Some(key) = key_of(&ctx.with, &schema)? {
                let mut body = json!({ "TableName": table, "Key": marshal(&key) });
                let fields = projection_of(&ctx.with)?;
                if !fields.is_empty() {
                    let mut expr = Expr::default();
                    let names: Vec<String> = fields
                        .iter()
                        .map(|f| expr.name(std::slice::from_ref(f)))
                        .collect();
                    body["ProjectionExpression"] = json!(names.join(", "));
                    expr.into(&mut body);
                }
                let answer = call(ctx, "GetItem", &body).await?;
                answer.get("Item").map_or(Json::Null, item_out)
            } else {
                let (documents, _) = search(ctx, &table, &schema, &ctx.with, 1).await?;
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
            for (i, document) in list.iter().enumerate() {
                let Some(item) = document.as_object() else {
                    return Err(error("definition", format!("document {i} isn't an object")));
                };
                let key = key_from(document, &schema).ok_or_else(|| {
                    error(
                        "definition",
                        format!("document {i} needs its key: {}", schema.names().join(", ")),
                    )
                })?;
                let body = json!({
                    "TableName": table,
                    "Item": marshal(item),
                    "ConditionExpression": "attribute_not_exists(#k)",
                    "ExpressionAttributeNames": { "#k": schema.hash },
                });
                if let Err(mut failure) = call(ctx, "PutItem", &body).await {
                    if i > 0 {
                        failure["inserted_ids"] = json!(ids);
                    }
                    if failure["code"] == "ConditionalCheckFailedException" {
                        failure["message"] = json!(format!(
                            "document {i}: an item with its key is there already"
                        ));
                    }
                    return Err(failure);
                }
                ids.push(Json::Object(key));
            }
            Ok(nosql::inserted(ids, many))
        }
        Operation::Update => {
            let changes = changes(ctx.with.get("update"))?;
            let names = schema.names();
            if let Some((path, _)) = changes
                .set
                .iter()
                .chain(&changes.inc)
                .find(|(p, _)| names.contains(&p[0].as_str()))
            {
                return Err(error(
                    "definition",
                    format!("with.update can't change the key attribute {}", path[0]),
                ));
            }
            let (keys, keyed) = targets(ctx, &table, &schema).await?;
            let mut matched = 0u64;
            let mut upserted = Json::Null;
            for key in keys {
                let mut expr = Expr::default();
                let mut sets: Vec<String> = Vec::new();
                for (path, value) in &changes.set {
                    let n = expr.name(path);
                    let v = expr.value(value);
                    sets.push(format!("{n} = {v}"));
                }
                for (path, value) in &changes.inc {
                    let n = expr.name(path);
                    let zero = expr.value(&json!(0));
                    let v = expr.value(value);
                    sets.push(format!("{n} = if_not_exists({n}, {zero}) + {v}"));
                }
                let mut update = String::new();
                if !sets.is_empty() {
                    update = format!("SET {}", sets.join(", "));
                }
                if !changes.unset.is_empty() {
                    let removes: Vec<String> = changes.unset.iter().map(|p| expr.name(p)).collect();
                    if !update.is_empty() {
                        update.push(' ');
                    }
                    update.push_str("REMOVE ");
                    update.push_str(&removes.join(", "));
                }
                let upsert = keyed && ctx.upsert();
                let mut body = json!({
                    "TableName": table,
                    "Key": marshal(&key),
                    "UpdateExpression": update,
                    "ReturnValues": if upsert { "ALL_OLD" } else { "NONE" },
                });
                if !upsert {
                    let k = expr.name(std::slice::from_ref(&schema.hash));
                    body["ConditionExpression"] = json!(format!("attribute_exists({k})"));
                }
                expr.into(&mut body);
                match call(ctx, "UpdateItem", &body).await {
                    Ok(answer) if upsert && answer.get("Attributes").is_none() => {
                        upserted = Json::Object(key);
                    }
                    Ok(_) => matched += 1,
                    Err(f) if f["code"] == "ConditionalCheckFailedException" => {}
                    Err(f) => return Err(f),
                }
            }
            Ok(json!({ "matched": matched, "modified": matched, "upserted_id": upserted }))
        }
        Operation::Delete => {
            let (keys, _) = targets(ctx, &table, &schema).await?;
            let mut deleted = 0u64;
            for key in keys {
                let body =
                    json!({ "TableName": table, "Key": marshal(&key), "ReturnValues": "ALL_OLD" });
                let answer = call(ctx, "DeleteItem", &body).await?;
                if answer.get("Attributes").is_some() {
                    deleted += 1;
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
    fn values_round_trip_as_plain_json() {
        let value = json!({
            "s": "x", "n": 12, "f": 1.5, "big": 12_345_678_901_234_i64, "b": true, "z": null,
            "l": [1, "a"], "m": { "k": "v" }, "bin": { "base64": "AAE=" },
        });
        let av = to_av(&value);
        assert_eq!(av["M"]["n"], json!({ "N": "12" }));
        assert_eq!(av["M"]["bin"], json!({ "B": "AAE=" }));
        assert_eq!(from_av(&av), value);
        // Numbers DynamoDB keeps exactly that JSON can't stay text.
        assert_eq!(
            number("0.1000000000000000055511151231257827"),
            json!("0.1000000000000000055511151231257827")
        );
        assert_eq!(number("2.5"), json!(2.5));
        assert_eq!(from_av(&json!({ "NS": ["1", "2"] })), json!([1, 2]));
    }

    #[test]
    fn expressions_use_placeholders_only() {
        let mut expr = Expr::default();
        let conds = conditions(Some(
            &json!({ "a b": { "$in": ["x", "y"] }, "c.d": { "$exists": true } }),
        ))
        .unwrap();
        let parts: Vec<String> = conds.iter().map(|c| expr.condition(c)).collect();
        assert_eq!(parts, ["#n0 IN (:v0, :v1)", "attribute_exists(#n1.#n2)"]);
        let mut body = json!({});
        expr.into(&mut body);
        assert_eq!(body["ExpressionAttributeNames"]["#n0"], "a b");
        assert_eq!(
            body["ExpressionAttributeValues"][":v1"],
            json!({ "S": "y" })
        );
    }

    #[test]
    fn keys_need_every_key_attribute() {
        let schema = KeySchema {
            hash: "pk".into(),
            range: Some("sk".into()),
        };
        let with = json!({ "key": { "pk": "a", "sk": 1 } });
        assert!(
            key_of(with.as_object().unwrap(), &schema)
                .unwrap()
                .is_some()
        );
        for bad in [
            json!({ "key": { "pk": "a" } }),
            json!({ "id": "a" }),
            json!({ "key": { "pk": "a", "sk": 1, "x": 2 } }),
        ] {
            assert!(key_of(bad.as_object().unwrap(), &schema).is_err(), "{bad}");
        }
        let schema = KeySchema {
            hash: "id".into(),
            range: None,
        };
        let with = json!({ "id": "7" });
        assert_eq!(
            key_of(with.as_object().unwrap(), &schema).unwrap().unwrap()["id"],
            "7"
        );
    }
}
