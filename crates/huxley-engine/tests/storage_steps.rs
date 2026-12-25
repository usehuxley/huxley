//! `storage.*` steps (ADR-142) against tiny S3 and Azure Blob servers on
//! localhost. The servers check what a real one would refuse without
//! (the signature's scope and payload hash, the API version, the blob
//! type), store objects in memory and answer in the services' XML.
//!
//! Set `HUXLEY_TEST_MINIO` (e.g. `http://127.0.0.1:19000`, keys
//! `minioadmin`) or `HUXLEY_TEST_AZURITE` (e.g.
//! `http://127.0.0.1:10092/devstoreaccount1`) to run the same round trip
//! against a real `MinIO` or Azurite too.

#![allow(
    // Mock servers: plain string building, one long match each.
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::collapsible_if,
    clippy::type_complexity
)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, RunStatus, StartRun};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::store;
use serde_json::{Value as Json, json};
use sha2::Digest as _;
use uuid::Uuid;

const ACCESS_KEY: &str = "AKIATESTKEY";
const SECRET_KEY: &str = "s3cret/never-shown";
/// Azurite's well-known development key.
const ACCOUNT_KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";

#[derive(Debug, Clone)]
struct Object {
    body: Vec<u8>,
    content_type: String,
    metadata: Vec<(String, String)>,
}

#[derive(Default)]
struct Server {
    /// `s3/<bucket>/<key>` or `az/<container>/<blob>` (decoded).
    objects: BTreeMap<String, Object>,
    /// Every request: method, path and query as sent.
    seen: Vec<String>,
    /// Multipart uploads (S3) and uncommitted blocks (Azure) under way:
    /// the object's settings and its parts, by part number or block id.
    pending: BTreeMap<String, (Object, BTreeMap<String, Vec<u8>>)>,
    /// Uploads given up (`AbortMultipartUpload`).
    aborted: Vec<String>,
}

type Shared = Arc<Mutex<Server>>;

fn decode(path: &str) -> String {
    percent_decode(path)
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query(uri: &Uri) -> BTreeMap<String, String> {
    uri.query()
        .unwrap_or_default()
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

fn xml(status: StatusCode, body: String) -> Response {
    (status, [("content-type", "application/xml")], body).into_response()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

/// Keys under `prefix` in `space` (`s3/<bucket>/`), folded at `delimiter`.
fn listing(
    server: &Server,
    space: &str,
    prefix: &str,
    delimiter: &str,
) -> Vec<(String, Option<usize>)> {
    let mut out: Vec<(String, Option<usize>)> = Vec::new();
    for (full, object) in server.objects.range(space.to_owned()..) {
        let Some(key) = full.strip_prefix(space) else {
            break;
        };
        let Some(rest) = key.strip_prefix(prefix) else {
            continue;
        };
        match (!delimiter.is_empty())
            .then(|| rest.find(delimiter))
            .flatten()
        {
            Some(at) => {
                let folder = format!("{prefix}{}", &rest[..at + delimiter.len()]);
                if !out.iter().any(|(k, _)| *k == folder) {
                    out.push((folder, None));
                }
            }
            None => out.push((key.to_owned(), Some(object.body.len()))),
        }
    }
    out
}

fn s3(server: &Shared, method: &Method, uri: &Uri, headers: &HeaderMap, body: &Bytes) -> Response {
    let header = |n: &str| {
        headers
            .get(n)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    // What a real server checks first: the key, the scope, the payload.
    let auth = header("authorization");
    let hash = hex(&sha2::Sha256::digest(body));
    if !auth.starts_with(&format!("AWS4-HMAC-SHA256 Credential={ACCESS_KEY}/"))
        || !auth.contains("/us-east-1/s3/aws4_request")
        || header("x-amz-content-sha256") != hash
    {
        return xml(
            StatusCode::FORBIDDEN,
            "<Error><Code>SignatureDoesNotMatch</Code><Message>no</Message></Error>".into(),
        );
    }
    let path = uri.path().strip_prefix("/s3/").unwrap_or_default();
    let (bucket, key) = match path.split_once('/') {
        Some((b, k)) => (decode(b), Some(decode(k))),
        None => (decode(path), None),
    };
    let mut s = server.lock().unwrap();
    if bucket.is_empty() {
        // ListBuckets.
        return xml(
            StatusCode::OK,
            "<ListAllMyBucketsResult><Buckets><Bucket><Name>zeta</Name></Bucket><Bucket><Name>acme</Name></Bucket></Buckets></ListAllMyBucketsResult>".into(),
        );
    }
    let Some(key) = key else {
        // ListObjectsV2.
        let q = query(uri);
        let all = listing(
            &s,
            &format!("s3/{bucket}/"),
            q.get("prefix").map_or("", String::as_str),
            q.get("delimiter").map_or("", String::as_str),
        );
        let start: usize = q
            .get("continuation-token")
            .and_then(|t| t.strip_prefix("at-"))
            .and_then(|t| t.parse().ok())
            .unwrap_or(0);
        let max: usize = q["max-keys"].parse().unwrap();
        let page: Vec<_> = all.iter().skip(start).take(max).collect();
        let more = start + page.len() < all.len();
        let mut out = String::from("<ListBucketResult>");
        for (k, size) in &page {
            match size {
                Some(size) => out.push_str(&format!(
                    "<Contents><Key>{}</Key><LastModified>2026-12-24T10:00:00.000Z</LastModified><ETag>&quot;e1&quot;</ETag><Size>{size}</Size></Contents>",
                    escape(k)
                )),
                None => out.push_str(&format!(
                    "<CommonPrefixes><Prefix>{}</Prefix></CommonPrefixes>",
                    escape(k)
                )),
            }
        }
        out.push_str(&format!("<IsTruncated>{more}</IsTruncated>"));
        if more {
            out.push_str(&format!(
                "<NextContinuationToken>at-{}</NextContinuationToken>",
                start + page.len()
            ));
        }
        out.push_str("</ListBucketResult>");
        return xml(StatusCode::OK, out);
    };
    let id = format!("s3/{bucket}/{key}");
    let missing = || {
        xml(
            StatusCode::NOT_FOUND,
            "<Error><Code>NoSuchKey</Code><Message>The specified key does not exist.</Message></Error>"
                .into(),
        )
    };
    let q = query(uri);
    // Multipart uploads: one id per object.
    if *method == Method::POST && q.contains_key("uploads") {
        s.pending.insert(
            id.clone(),
            (
                Object {
                    body: Vec::new(),
                    content_type: header("content-type"),
                    metadata: meta(headers, "x-amz-meta-"),
                },
                BTreeMap::new(),
            ),
        );
        return xml(
            StatusCode::OK,
            "<InitiateMultipartUploadResult><UploadId>up-1</UploadId></InitiateMultipartUploadResult>".into(),
        );
    }
    if let Some(upload) = q.get("uploadId") {
        assert_eq!(upload, "up-1");
        match *method {
            Method::PUT => {
                let number: usize = q["partNumber"].parse().unwrap();
                let (_, parts) = s.pending.get_mut(&id).expect("an upload");
                parts.insert(format!("{number:05}"), body.to_vec());
                return (StatusCode::OK, [("etag", format!("\"p{number}\""))]).into_response();
            }
            Method::POST => {
                let listed = String::from_utf8_lossy(body).to_string();
                let (mut object, parts) = s.pending.remove(&id).expect("an upload");
                for (i, (_, part)) in parts.iter().enumerate() {
                    let n = i + 1;
                    assert!(
                        listed.contains(&format!(
                            "<PartNumber>{n}</PartNumber><ETag>\"p{n}\"</ETag>"
                        )),
                        "{listed}"
                    );
                    object.body.extend_from_slice(part);
                }
                s.objects.insert(id, object);
                return xml(
                    StatusCode::OK,
                    "<CompleteMultipartUploadResult><ETag>&quot;multi-2&quot;</ETag></CompleteMultipartUploadResult>".into(),
                );
            }
            Method::DELETE => {
                s.pending.remove(&id);
                s.aborted.push(id);
                return StatusCode::NO_CONTENT.into_response();
            }
            _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
        }
    }
    match *method {
        Method::PUT => {
            let source = header("x-amz-copy-source");
            if !source.is_empty() {
                let from = format!("s3{}", decode(&source));
                let Some(object) = s.objects.get(&from).cloned() else {
                    return missing();
                };
                s.objects.insert(id, object);
                return xml(
                    StatusCode::OK,
                    "<CopyObjectResult><ETag>&quot;copied&quot;</ETag></CopyObjectResult>".into(),
                );
            }
            if header("if-none-match") == "*" && s.objects.contains_key(&id) {
                return xml(
                    StatusCode::PRECONDITION_FAILED,
                    "<Error><Code>PreconditionFailed</Code><Message>At least one of the pre-conditions you specified did not hold</Message></Error>".into(),
                );
            }
            let metadata = meta(headers, "x-amz-meta-");
            s.objects.insert(
                id,
                Object {
                    body: body.to_vec(),
                    content_type: header("content-type"),
                    metadata,
                },
            );
            (StatusCode::OK, [("etag", "\"e1\"")]).into_response()
        }
        Method::GET | Method::HEAD => match s.objects.get(&id) {
            None => missing(),
            Some(o) => object_response(o, "x-amz-meta-", *method == Method::HEAD),
        },
        Method::DELETE => {
            s.objects.remove(&id);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn meta(headers: &HeaderMap, prefix: &str) -> Vec<(String, String)> {
    headers
        .iter()
        .filter_map(|(n, v)| {
            n.as_str()
                .strip_prefix(prefix)
                .map(|n| (n.to_owned(), v.to_str().unwrap_or_default().to_owned()))
        })
        .collect()
}

fn object_response(o: &Object, prefix: &str, head: bool) -> Response {
    let mut response = if head {
        StatusCode::OK.into_response()
    } else {
        (StatusCode::OK, o.body.clone()).into_response()
    };
    let h = response.headers_mut();
    h.insert("content-type", o.content_type.parse().unwrap());
    h.insert("content-length", o.body.len().to_string().parse().unwrap());
    h.insert("etag", "\"e1\"".parse().unwrap());
    h.insert(
        "last-modified",
        "Thu, 24 Dec 2026 10:00:00 GMT".parse().unwrap(),
    );
    for (name, value) in &o.metadata {
        h.insert(
            axum::http::HeaderName::try_from(format!("{prefix}{name}")).unwrap(),
            value.parse().unwrap(),
        );
    }
    response
}

fn azure(
    server: &Shared,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: &Bytes,
) -> Response {
    let header = |n: &str| {
        headers
            .get(n)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    let q = query(uri);
    let signed =
        header("authorization").starts_with("SharedKey devstoreaccount1:") || q.contains_key("sig");
    if !signed || header("x-ms-version").is_empty() || header("x-ms-date").is_empty() {
        return (
            StatusCode::FORBIDDEN,
            [("x-ms-error-code", "AuthenticationFailed")],
            "<Error><Code>AuthenticationFailed</Code><Message>Server failed to authenticate the request.</Message></Error>",
        )
            .into_response();
    }
    let path = uri
        .path()
        .strip_prefix("/devstoreaccount1/")
        .unwrap_or_default();
    let (container, blob) = match path.split_once('/') {
        Some((c, b)) => (decode(c), Some(decode(b))),
        None => (decode(path), None),
    };
    let mut s = server.lock().unwrap();
    if container.is_empty() {
        // List Containers.
        assert_eq!(q.get("comp").map(String::as_str), Some("list"));
        return xml(
            StatusCode::OK,
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><EnumerationResults><Containers><Container><Name>reports</Name></Container><Container><Name>logs</Name></Container></Containers><NextMarker /></EnumerationResults>".into(),
        );
    }
    let Some(blob) = blob else {
        assert_eq!(q.get("comp").map(String::as_str), Some("list"));
        let all = listing(
            &s,
            &format!("az/{container}/"),
            q.get("prefix").map_or("", String::as_str),
            q.get("delimiter").map_or("", String::as_str),
        );
        let start: usize = q.get("marker").and_then(|m| m.parse().ok()).unwrap_or(0);
        let max: usize = q["maxresults"].parse().unwrap();
        let page: Vec<_> = all.iter().skip(start).take(max).collect();
        let more = start + page.len() < all.len();
        let mut out =
            String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><EnumerationResults><Blobs>");
        for (k, size) in &page {
            match size {
                Some(size) => out.push_str(&format!(
                    "<Blob><Name>{}</Name><Properties><Last-Modified>Thu, 24 Dec 2026 10:00:00 GMT</Last-Modified><Etag>0x8D1</Etag><Content-Length>{size}</Content-Length></Properties></Blob>",
                    escape(k)
                )),
                None => out.push_str(&format!("<BlobPrefix><Name>{}</Name></BlobPrefix>", escape(k))),
            }
        }
        out.push_str("</Blobs>");
        if more {
            out.push_str(&format!("<NextMarker>{}</NextMarker>", start + page.len()));
        } else {
            out.push_str("<NextMarker />");
        }
        out.push_str("</EnumerationResults>");
        return xml(StatusCode::OK, out);
    };
    let id = format!("az/{container}/{blob}");
    let missing = || {
        (
            StatusCode::NOT_FOUND,
            [("x-ms-error-code", "BlobNotFound")],
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><Error><Code>BlobNotFound</Code><Message>The specified blob does not exist.</Message></Error>",
        )
            .into_response()
    };
    match (method.clone(), q.get("comp").map(String::as_str)) {
        (Method::PUT, Some("block")) => {
            let entry = s.pending.entry(id).or_insert_with(|| {
                (
                    Object {
                        body: Vec::new(),
                        content_type: String::new(),
                        metadata: Vec::new(),
                    },
                    BTreeMap::new(),
                )
            });
            entry.1.insert(q["blockid"].clone(), body.to_vec());
            return StatusCode::CREATED.into_response();
        }
        (Method::PUT, Some("blocklist")) => {
            let listed = String::from_utf8_lossy(body).to_string();
            let (_, blocks) = s.pending.remove(&id).expect("blocks");
            let mut object = Object {
                body: Vec::new(),
                content_type: header("x-ms-blob-content-type"),
                metadata: meta(headers, "x-ms-meta-"),
            };
            for latest in listed.split("<Latest>").skip(1) {
                let block = latest.split("</Latest>").next().unwrap();
                object.body.extend_from_slice(&blocks[block]);
            }
            s.objects.insert(id, object);
            return (StatusCode::CREATED, [("etag", "\"0x8DB\"")]).into_response();
        }
        _ => {}
    }
    match *method {
        Method::PUT => {
            let source = header("x-ms-copy-source");
            if !source.is_empty() {
                let path = source
                    .split_once("/devstoreaccount1/")
                    .map_or_default(|(_, p)| p.split('?').next().unwrap_or_default());
                let Some(object) = s.objects.get(&format!("az/{}", decode(path))).cloned() else {
                    return (
                        StatusCode::NOT_FOUND,
                        [("x-ms-error-code", "CannotVerifyCopySource")],
                        "<Error><Code>CannotVerifyCopySource</Code><Message>The specified blob does not exist.</Message></Error>",
                    )
                        .into_response();
                };
                s.objects.insert(id, object);
                return (
                    StatusCode::ACCEPTED,
                    [("x-ms-copy-status", "success"), ("etag", "\"0x8D2\"")],
                )
                    .into_response();
            }
            if header("x-ms-blob-type") != "BlockBlob" {
                return (StatusCode::BAD_REQUEST, "MissingRequiredHeader").into_response();
            }
            if header("if-none-match") == "*" && s.objects.contains_key(&id) {
                return (
                    StatusCode::CONFLICT,
                    [("x-ms-error-code", "BlobAlreadyExists")],
                    "<Error><Code>BlobAlreadyExists</Code><Message>The specified blob already exists.</Message></Error>",
                )
                    .into_response();
            }
            let metadata = meta(headers, "x-ms-meta-");
            s.objects.insert(
                id,
                Object {
                    body: body.to_vec(),
                    content_type: header("content-type"),
                    metadata,
                },
            );
            (StatusCode::CREATED, [("etag", "\"0x8D1\"")]).into_response()
        }
        Method::GET | Method::HEAD => match s.objects.get(&id) {
            None if *method == Method::HEAD => {
                (StatusCode::NOT_FOUND, [("x-ms-error-code", "BlobNotFound")]).into_response()
            }
            None => missing(),
            Some(o) => object_response(o, "x-ms-meta-", *method == Method::HEAD),
        },
        Method::DELETE => match s.objects.remove(&id) {
            Some(_) => StatusCode::ACCEPTED.into_response(),
            None => missing(),
        },
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

/// The byte at `i` of a download.
fn byte(i: usize) -> u8 {
    u8::try_from(i % 251).unwrap()
}

/// `size` bytes, sent with a length or (`stream`) without one, in 1 MiB
/// chunks.
fn download(size: usize, stream: bool) -> Response {
    let body: Vec<u8> = (0..size).map(byte).collect();
    if !stream {
        return ([("content-type", "application/zip")], body).into_response();
    }
    let chunks: Vec<Result<Bytes, std::io::Error>> = body
        .chunks(1024 * 1024)
        .map(|c| Ok(Bytes::copy_from_slice(c)))
        .collect();
    (
        [("content-type", "application/zip")],
        axum::body::Body::from_stream(futures_util::stream::iter(chunks)),
    )
        .into_response()
}

struct Harness {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    crypto: Crypto,
    msp: Uuid,
    client: Uuid,
    server: Shared,
    port: u16,
}

async fn org(pools: &TestPools, parent: Uuid, kind: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, $3::org_kind, $4, '')",
    )
    .bind(id)
    .bind(parent)
    .bind(kind)
    .bind(unique("org"))
    .execute(&pools.owner)
    .await
    .unwrap();
    id
}

async fn harness() -> Option<Harness> {
    let db = isolated("storage_steps").await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let msp = org(&pools, root, "provider").await;
    let client = org(&pools, msp, "client").await;

    let server: Shared = Arc::default();
    let shared = server.clone();
    let app = axum::Router::new()
        .fallback(
            move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
                let s = shared.clone();
                async move {
                    if let Some(size) = uri.path().strip_prefix("/download/") {
                        return download(size.parse().unwrap(), uri.query() == Some("stream"));
                    }
                    s.lock().unwrap().seen.push(format!("{method} {uri}"));
                    if uri.path().starts_with("/s3/") {
                        s3(&s, &method, &uri, &headers, &body)
                    } else {
                        azure(&s, &method, &uri, &headers, &body)
                    }
                }
            },
        )
        // Parts are 8 MiB, past axum's default limit.
        .layer(axum::extract::DefaultBodyLimit::disable());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto.clone(), &config);
    Some(Harness {
        _db: db,
        pools,
        engine,
        crypto,
        msp,
        client,
        server,
        port,
    })
}

#[derive(Debug, sqlx::FromRow)]
struct RunRow {
    status: RunStatus,
    #[allow(dead_code)]
    outputs: Option<Json>,
    #[allow(dead_code)]
    error: Option<Json>,
}

impl Harness {
    /// Adds a storage integration `key` from `document` with one shared
    /// connection (`main`) using `scheme`, `settings` and `secrets`.
    async fn add(
        &self,
        key: &str,
        document: Json,
        scheme: &str,
        settings: Json,
        secrets: &[(&str, &str)],
    ) {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let integration = store::create(&mut tx, &ctx, self.msp, Some(key), &document.to_string())
            .await
            .unwrap();
        let input = ConnectionInput {
            name: "Main".into(),
            key: Some(format!("{key}-main")),
            auth_scheme: Some(scheme.into()),
            settings: settings.as_object().cloned().unwrap_or_default(),
            secrets: secrets
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            shared: true,
            ..ConnectionInput::default()
        };
        connections::create(
            &mut tx,
            &self.crypto,
            &ctx,
            self.msp,
            integration.summary.id,
            &input,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    async fn add_s3(&self, key: &str, base: &str, secret: &str) {
        self.add(
            key,
            json!({ "storage": { "provider": "s3", "url": base, "bucket": "acme" } }),
            "keys",
            json!({ "username": ACCESS_KEY }),
            &[("password", secret)],
        )
        .await;
    }

    async fn add_azure(&self, key: &str, base: &str) {
        self.add(
            key,
            json!({ "storage": { "provider": "azure_blob", "url": base,
                                 "account": "devstoreaccount1", "bucket": "reports" } }),
            "shared_key",
            json!({}),
            &[("key", ACCOUNT_KEY)],
        )
        .await;
    }

    async fn run(&self, org: Uuid, steps: &str) -> (Uuid, RunRow) {
        let yaml = format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n  steps:\n{steps}"
        );
        let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let id = self
            .engine
            .start_run(
                &mut tx,
                StartRun {
                    org_id: org,
                    workflow_id: None,
                    version: None,
                    document: Some(document),
                    trigger_type: "manual".into(),
                    trigger: json!({}),
                    inputs: json!({}),
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            self.engine.drain("test", 50).await.unwrap();
            let run: RunRow =
                sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if run.status.is_finished() {
                return (id, run);
            }
            assert!(Instant::now() < deadline, "run didn't finish: {run:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Each step's output or error, by id (last attempt).
    async fn results(&self, run: Uuid) -> BTreeMap<String, Json> {
        let rows: Vec<(String, Option<Json>, Option<Json>, Option<Json>)> = sqlx::query_as(
            "SELECT DISTINCT ON (step_key) step_key, input, output, error FROM step_runs \
              WHERE run_id = $1 ORDER BY step_key, attempt DESC",
        )
        .bind(run)
        .fetch_all(&self.pools.owner)
        .await
        .unwrap();
        rows.into_iter()
            .map(|(k, input, output, error)| {
                (
                    k,
                    json!({ "input": input, "output": output, "error": error }),
                )
            })
            .collect()
    }
}

/// A step's output, or its error (`continue_on_error`).
fn output(result: &Json) -> Json {
    if result["output"].is_null() {
        result["error"].clone()
    } else {
        result["output"].clone()
    }
}

/// The same round trip for any provider: write, look, read, list, copy,
/// delete, and the failures on the way.
const ROUND_TRIP: &str = r#"    - id: put
      type: storage.put
      storage: files
      with:
        key: "in/a b.txt"
        text: hello
        content_type: text/plain
        metadata: { source: huxley }
    - id: again
      type: storage.put
      storage: files
      continue_on_error: true
      with: { key: "in/a b.txt", text: other, overwrite: false }
    - id: bin
      type: storage.put
      storage: files
      with: { key: in/deep/x.bin, base64: "/wA=" }
    - { id: head, type: storage.head, storage: files, with: { key: "in/a b.txt" } }
    - { id: nothing, type: storage.head, storage: files, with: { key: in/none } }
    - { id: get, type: storage.get, storage: files, with: { key: "in/a b.txt" } }
    - { id: raw, type: storage.get, storage: files, with: { key: in/deep/x.bin } }
    - id: small
      type: storage.get
      storage: files
      continue_on_error: true
      with: { key: "in/a b.txt", max_bytes: 2 }
    - { id: folders, type: storage.list, storage: files, with: { prefix: in/, delimiter: / } }
    - { id: first, type: storage.list, storage: files, with: { prefix: in/, limit: 1 } }
    - id: rest
      type: storage.list
      storage: files
      with: { prefix: in/, cursor: "{{ steps.first.output.cursor }}" }
    - id: copy
      type: storage.copy
      storage: files
      with: { key: "in/a b.txt", to_key: out/copy.txt }
    - { id: copied, type: storage.get, storage: files, with: { key: out/copy.txt } }
    - { id: del, type: storage.delete, storage: files, with: { key: out/copy.txt } }
    - id: gone
      type: storage.get
      storage: files
      continue_on_error: true
      with: { key: out/copy.txt }
    - { id: link, type: storage.presign, storage: files, with: { key: "in/a b.txt", expires: 10m } }
"#;

fn check_round_trip(r: &BTreeMap<String, Json>, azure: bool) {
    let out = |k: &str| output(&r[k]);
    assert_eq!(out("put")["key"], "in/a b.txt");
    assert_eq!(out("put")["size"], 5);
    assert_eq!(out("again")["kind"], "exists", "{:?}", r["again"]);
    let head = out("head");
    assert_eq!(head["exists"], true);
    assert_eq!(head["size"], 5);
    assert_eq!(head["metadata"]["source"], "huxley");
    assert!(
        head["content_type"]
            .as_str()
            .unwrap()
            .starts_with("text/plain")
    );
    assert_eq!(out("nothing"), json!({ "exists": false, "key": "in/none" }));
    assert_eq!(out("get")["encoding"], "text");
    assert_eq!(out("get")["content"], "hello");
    assert_eq!(out("raw")["encoding"], "base64");
    assert_eq!(out("raw")["content"], "/wA=");
    assert_eq!(out("small")["kind"], "limit");
    let folders = out("folders");
    let keys: Vec<&str> = folders["objects"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["key"].as_str())
        .collect();
    assert_eq!(keys, ["in/a b.txt"]);
    assert_eq!(folders["prefixes"], json!(["in/deep/"]));
    assert_eq!(folders["truncated"], false);
    assert_eq!(out("first")["objects"].as_array().unwrap().len(), 1);
    assert_eq!(out("first")["truncated"], true);
    assert_eq!(out("rest")["objects"][0]["key"], "in/deep/x.bin");
    assert_eq!(out("rest")["truncated"], false);
    assert_eq!(out("copy")["key"], "out/copy.txt");
    assert_eq!(out("copied")["content"], "hello");
    assert_eq!(out("del")["deleted"], true);
    assert_eq!(out("gone")["kind"], "not_found");
    assert_eq!(out("gone")["status"], 404);
    let link = out("link");
    let url = link["url"].as_str().unwrap();
    assert!(url.contains("in/a%20b.txt?"), "{url}");
    if azure {
        assert!(url.contains("sig=") && url.contains("sp=r"), "{url}");
    } else {
        assert!(
            url.contains("X-Amz-Signature=") && url.contains("X-Amz-Expires=600"),
            "{url}"
        );
    }
}

#[tokio::test]
async fn s3_round_trip() {
    let Some(h) = harness().await else { return };
    h.add_s3(
        "files",
        &format!("http://localhost:{}/s3", h.port),
        SECRET_KEY,
    )
    .await;
    let (id, run) = h.run(h.client, ROUND_TRIP).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let results = h.results(id).await;
    check_round_trip(&results, false);
    // Keys are encoded per segment; the default bucket is used.
    let seen = h.server.lock().unwrap().seen.clone();
    assert!(
        seen.contains(&"PUT /s3/acme/in/a%20b.txt".to_owned()),
        "{seen:?}"
    );
    // The secret key is never kept.
    let all = serde_json::to_string(&results).unwrap();
    assert!(!all.contains(SECRET_KEY) && !all.contains("never-shown"));
}

#[tokio::test]
async fn azure_round_trip() {
    let Some(h) = harness().await else { return };
    h.add_azure(
        "files",
        &format!("http://localhost:{}/devstoreaccount1", h.port),
    )
    .await;
    let (id, run) = h.run(h.client, ROUND_TRIP).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let results = h.results(id).await;
    check_round_trip(&results, true);
    let seen = h.server.lock().unwrap().seen.clone();
    assert!(
        seen.contains(&"PUT /devstoreaccount1/reports/in/a%20b.txt".to_owned()),
        "{seen:?}"
    );
    let all = serde_json::to_string(&results).unwrap();
    assert!(!all.contains(ACCOUNT_KEY));
    // Deleting what isn't there says so.
    let (id, run) = h
        .run(
            h.client,
            "    - { id: del, type: storage.delete, storage: files, with: { key: nope } }\n",
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(h.results(id).await["del"]["output"]["deleted"], false);
}

#[tokio::test]
async fn failures_have_kinds() {
    let Some(h) = harness().await else { return };
    let base = format!("http://localhost:{}/s3", h.port);
    h.add_s3("files", &base, SECRET_KEY).await;
    // A wrong key: what the server refuses.
    h.add(
        "wrong",
        json!({ "storage": { "provider": "s3", "url": base, "region": "eu-west-1" } }),
        "keys",
        json!({ "username": ACCESS_KEY }),
        &[("password", "x")],
    )
    .await;
    // An endpoint the egress policy doesn't allow.
    h.add_s3("private", "http://10.255.255.1:9000", SECRET_KEY)
        .await;
    let (id, run) = h
        .run(
            h.client,
            r#"    - { id: denied, type: storage.get, storage: wrong, continue_on_error: true, with: { bucket: acme, key: k } }
    - { id: blocked, type: storage.get, storage: private, continue_on_error: true, with: { key: k } }
    - { id: nobucket, type: storage.list, storage: wrong, continue_on_error: true }
    - { id: missing, type: storage.list, storage: nope, continue_on_error: true }
    - { id: badkey, type: storage.get, storage: files, continue_on_error: true, with: { key: "a/../b" } }
"#,
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let r = h.results(id).await;
    let out = |k: &str| output(&r[k]);
    assert_eq!(out("denied")["kind"], "denied");
    assert_eq!(out("denied")["code"], "SignatureDoesNotMatch");
    assert_eq!(out("denied")["status"], 403);
    assert_eq!(out("blocked")["kind"], "egress");
    assert_eq!(out("nobucket")["kind"], "definition");
    assert!(
        out("nobucket")["message"]
            .as_str()
            .unwrap()
            .contains("bucket")
    );
    assert_eq!(out("missing")["kind"], "definition");
    assert_eq!(out("badkey")["kind"], "definition");
    let all = serde_json::to_string(&r).unwrap();
    assert!(!all.contains(SECRET_KEY));
}

#[tokio::test]
async fn publishing_checks_the_storage_integration() {
    let Some(h) = harness().await else { return };
    h.add_s3(
        "files",
        &format!("http://localhost:{}/s3", h.port),
        SECRET_KEY,
    )
    .await;
    let workflow = huxley_hwf::parse_yaml(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: { key: t, name: T }\nspec:\n  steps:\n    - { id: a, type: storage.list, storage: files }\n    - { id: b, type: storage.list, storage: elsewhere }\n",
    )
    .unwrap();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let problems = huxley_integrations::usage::check_actions(&mut tx, h.client, &workflow)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].path, "spec.steps[1].storage");
}

/// Uploads through a presigned PUT URL (with the headers it says), then
/// reads the object back through the step.
async fn upload_through_a_presigned_url(h: &Harness) {
    let (id, run) = h
        .run(
            h.client,
            "    - { id: link, type: storage.presign, storage: files, with: { key: up/p.csv, method: put, content_type: text/csv } }\n",
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let link = h.results(id).await["link"]["output"].clone();
    let mut put = reqwest::Client::new()
        .put(link["url"].as_str().unwrap())
        .body("a,b\n1,2\n");
    for (name, value) in link["headers"].as_object().unwrap() {
        put = put.header(name, value.as_str().unwrap());
    }
    let answer = put.send().await.unwrap();
    assert!(answer.status().is_success(), "{:?}", answer.text().await);
    let (id, _) = h
        .run(
            h.client,
            "    - { id: get, type: storage.get, storage: files, with: { key: up/p.csv } }\n",
        )
        .await;
    let got = h.results(id).await["get"]["output"].clone();
    assert_eq!(got["content"], "a,b\n1,2\n");
    assert_eq!(got["content_type"], "text/csv");
}

/// The round trip against a real `MinIO` (`HUXLEY_TEST_MINIO`, keys from
/// `HUXLEY_TEST_MINIO_KEY`/`_SECRET`, default `minioadmin`), in a bucket
/// `acme` that must exist.
#[tokio::test]
async fn real_minio() {
    let Ok(base) = std::env::var("HUXLEY_TEST_MINIO") else {
        return;
    };
    let Some(h) = harness().await else { return };
    let key = std::env::var("HUXLEY_TEST_MINIO_KEY").unwrap_or_else(|_| "minioadmin".into());
    let secret = std::env::var("HUXLEY_TEST_MINIO_SECRET").unwrap_or_else(|_| "minioadmin".into());
    let private = Engine::with_config(
        h.pools.app.clone(),
        h.crypto.clone(),
        &EngineConfig {
            egress: EgressConfig {
                allow_private: true,
                ..EgressConfig::default()
            },
            ..EngineConfig::default()
        },
    );
    h.add(
        "files",
        json!({ "storage": { "provider": "s3", "url": base, "bucket": "acme" } }),
        "keys",
        json!({ "username": key }),
        &[("password", &secret)],
    )
    .await;
    let h = Harness {
        engine: private,
        ..h
    };
    let (id, run) = h.run(h.client, ROUND_TRIP).await;
    let results = h.results(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?} {results:#?}");
    check_round_trip(&results, false);
    // The presigned URL works.
    let url = results["link"]["output"]["url"]
        .as_str()
        .unwrap()
        .to_owned();
    let body = reqwest::get(&url).await.unwrap();
    assert_eq!(body.status(), 200, "{url}");
    assert_eq!(body.text().await.unwrap(), "hello");
    upload_through_a_presigned_url(&h).await;
    h.run(
        h.client,
        "    - { id: a, type: storage.delete, storage: files, with: { key: \"in/a b.txt\" } }\n    - { id: b, type: storage.delete, storage: files, with: { key: in/deep/x.bin } }\n    - { id: c, type: storage.delete, storage: files, with: { key: up/p.csv } }\n",
    )
    .await;
}

/// The round trip against a real Azurite (`HUXLEY_TEST_AZURITE`, its
/// well-known account), in a container `reports` that must exist.
#[tokio::test]
async fn real_azurite() {
    let Ok(base) = std::env::var("HUXLEY_TEST_AZURITE") else {
        return;
    };
    let Some(h) = harness().await else { return };
    let private = Engine::with_config(
        h.pools.app.clone(),
        h.crypto.clone(),
        &EngineConfig {
            egress: EgressConfig {
                allow_private: true,
                ..EgressConfig::default()
            },
            ..EngineConfig::default()
        },
    );
    h.add_azure("files", &base).await;
    let h = Harness {
        engine: private,
        ..h
    };
    let (id, run) = h.run(h.client, ROUND_TRIP).await;
    let results = h.results(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?} {results:#?}");
    check_round_trip(&results, true);
    let url = results["link"]["output"]["url"]
        .as_str()
        .unwrap()
        .to_owned();
    let body = reqwest::get(&url).await.unwrap();
    assert_eq!(body.status(), 200, "{url}");
    assert_eq!(body.text().await.unwrap(), "hello");
    upload_through_a_presigned_url(&h).await;
    h.run(
        h.client,
        "    - { id: a, type: storage.delete, storage: files, with: { key: \"in/a b.txt\" } }\n    - { id: b, type: storage.delete, storage: files, with: { key: in/deep/x.bin } }\n    - { id: c, type: storage.delete, storage: files, with: { key: up/p.csv } }\n",
    )
    .await;
}

const MIB: usize = 1024 * 1024;

/// A storage step's engine with downloads capped at `cap` bytes.
fn capped(h: &Harness, cap: u64) -> Engine {
    Engine::with_config(
        h.pools.app.clone(),
        h.crypto.clone(),
        &EngineConfig {
            egress: EgressConfig {
                private_hosts: vec!["localhost".into()],
                max_transfer_bytes: cap,
                ..EgressConfig::default()
            },
            ..EngineConfig::default()
        },
    )
}

/// Large uploads (sc-306): a download beyond one part goes up in parts,
/// small ones in one request; past the cap, the upload is given up.
async fn large_uploads(h: Harness, prefix: &str, id: &str) {
    let port = h.port;
    let steps = format!(
        r#"    - id: big
      type: storage.put
      storage: files
      with:
        key: big.zip
        from_url: "http://localhost:{port}/download/{big}"
        headers: {{ x-token: abc }}
        metadata: {{ source: huxley }}
    - id: small
      type: storage.put
      storage: files
      with: {{ key: small.zip, from_url: "http://localhost:{port}/download/1000", content_type: application/x-small }}
"#,
        big = 17 * MIB + 5
    );
    let (run_id, run) = h.run(h.client, &steps).await;
    let r = h.results(run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?} {r:#?}");
    assert_eq!(r["big"]["output"]["parts"], 3, "{r:#?}");
    assert_eq!(r["big"]["output"]["size"], 17 * MIB + 5);
    assert_eq!(r["small"]["output"]["parts"], 1);
    {
        let s = h.server.lock().unwrap();
        let big = &s.objects[&format!("{prefix}/big.zip")];
        assert_eq!(big.body.len(), 17 * MIB + 5);
        assert!(big.body.iter().enumerate().all(|(i, b)| *b == byte(i)));
        assert_eq!(big.content_type, "application/zip");
        assert_eq!(big.metadata, [("source".to_owned(), "huxley".to_owned())]);
        let small = &s.objects[&format!("{prefix}/small.zip")];
        assert_eq!(small.body.len(), 1000);
        assert_eq!(small.content_type, "application/x-small");
        assert!(s.pending.is_empty());
    }

    // Past the cap: refused up front when the download says its length,
    // given up part way when it doesn't.
    let h = Harness {
        engine: capped(&h, 10 * MIB as u64),
        ..h
    };
    let steps = format!(
        r#"    - {{ id: known, type: storage.put, storage: files, continue_on_error: true, with: {{ key: k.zip, from_url: "http://localhost:{port}/download/{big}" }} }}
    - {{ id: streamed, type: storage.put, storage: files, continue_on_error: true, with: {{ key: s.zip, from_url: "http://localhost:{port}/download/{big}?stream" }} }}
"#,
        big = 17 * MIB
    );
    let (run_id, run) = h.run(h.client, &steps).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let r = h.results(run_id).await;
    assert_eq!(output(&r["known"])["kind"], "limit", "{r:#?}");
    assert_eq!(output(&r["streamed"])["kind"], "limit", "{r:#?}");
    let s = h.server.lock().unwrap();
    assert!(!s.objects.contains_key(&format!("{prefix}/k.zip")));
    assert!(!s.objects.contains_key(&format!("{prefix}/s.zip")));
    if id == "s3" {
        assert_eq!(s.aborted, [format!("{prefix}/s.zip")]);
    }
}

#[tokio::test]
async fn s3_large_uploads_go_in_parts() {
    let Some(h) = harness().await else { return };
    h.add_s3(
        "files",
        &format!("http://localhost:{}/s3", h.port),
        SECRET_KEY,
    )
    .await;
    Box::pin(large_uploads(h, "s3/acme", "s3")).await;
}

#[tokio::test]
async fn azure_large_uploads_go_in_blocks() {
    let Some(h) = harness().await else { return };
    h.add_azure(
        "files",
        &format!("http://localhost:{}/devstoreaccount1", h.port),
    )
    .await;
    Box::pin(large_uploads(h, "az/reports", "azure")).await;
}

/// The editor's bucket picker (sc-306) lists what the connection sees.
#[tokio::test]
async fn buckets_are_listed_for_the_picker() {
    let Some(h) = harness().await else { return };
    h.add_s3(
        "files",
        &format!("http://localhost:{}/s3", h.port),
        SECRET_KEY,
    )
    .await;
    h.add_azure(
        "blobs",
        &format!("http://localhost:{}/devstoreaccount1", h.port),
    )
    .await;
    let s3 = h
        .engine
        .storage_buckets(h.client, "files", None)
        .await
        .unwrap();
    assert_eq!(s3.unwrap(), ["acme", "zeta"]);
    let az = h
        .engine
        .storage_buckets(h.client, "blobs", None)
        .await
        .unwrap();
    assert_eq!(az.unwrap(), ["logs", "reports"]);
    let missing = h
        .engine
        .storage_buckets(h.client, "nope", None)
        .await
        .unwrap();
    assert_eq!(missing.unwrap_err()["kind"], "definition");
}

/// Google Cloud Storage through the S3 provider with HMAC keys
/// (`HUXLEY_TEST_GCS_KEY`/`_SECRET`, bucket `HUXLEY_TEST_GCS_BUCKET`).
#[tokio::test]
async fn real_gcs() {
    let (Ok(key), Ok(secret), Ok(bucket)) = (
        std::env::var("HUXLEY_TEST_GCS_KEY"),
        std::env::var("HUXLEY_TEST_GCS_SECRET"),
        std::env::var("HUXLEY_TEST_GCS_BUCKET"),
    ) else {
        return;
    };
    let Some(h) = harness().await else { return };
    h.add(
        "files",
        json!({ "storage": { "provider": "s3", "url": "https://storage.googleapis.com",
                             "region": "auto", "path_style": true, "bucket": bucket } }),
        "keys",
        json!({ "username": key }),
        &[("password", &secret)],
    )
    .await;
    let (id, run) = h.run(h.client, ROUND_TRIP).await;
    let results = h.results(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?} {results:#?}");
    check_round_trip(&results, false);
    h.run(
        h.client,
        "    - { id: a, type: storage.delete, storage: files, with: { key: \"in/a b.txt\" } }\n    - { id: b, type: storage.delete, storage: files, with: { key: in/deep/x.bin } }\n",
    )
    .await;
}
