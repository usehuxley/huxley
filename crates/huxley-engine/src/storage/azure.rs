//! Azure Blob Storage: addressing, Shared Key signing, SAS tokens, Entra
//! ID tokens, and service SAS URLs for presigning.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use aws_lc_rs::hmac;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::Method;
use serde_json::{Map, Value as Json, json};
use time::OffsetDateTime;

use super::xml::Element;
use super::{Auth, Call, Prepared, Target, any_date, encode, query_string};
use crate::walk::error;

/// The REST API version requests ask for.
pub(crate) const VERSION: &str = "2023-11-03";
/// The version service SAS URLs are signed for (its string-to-sign).
const SAS_VERSION: &str = "2022-11-02";

/// The URL for a container (and blob), without credentials.
fn url(target: &Target, container: &str, blob: Option<&str>) -> reqwest::Url {
    let mut url = target.base.clone();
    let base_path = url.path().trim_end_matches('/').to_owned();
    let blob_path = blob.map_or_default(|b| format!("/{}", encode(b, true)));
    url.set_path(&format!(
        "{base_path}/{}{blob_path}",
        encode(container, false)
    ));
    url.set_query(None);
    url
}

/// `Tue, 24 Dec 2026 16:00:00 GMT`.
pub(crate) fn http_date(t: OffsetDateTime) -> String {
    let t = t.to_offset(time::UtcOffset::UTC);
    let weekday = &t.weekday().to_string()[..3];
    let month = &t.month().to_string()[..3];
    format!(
        "{weekday}, {:02} {month} {} {:02}:{:02}:{:02} GMT",
        t.day(),
        t.year(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

/// `2026-12-24T16:00:00Z`.
fn iso_seconds(t: OffsetDateTime) -> String {
    let t = t.to_offset(time::UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

fn hmac_base64(key: &[u8], text: &str) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    STANDARD.encode(hmac::sign(&key, text.as_bytes()).as_ref())
}

/// The Shared Key string to sign (version 2015-02-21 and later).
fn string_to_sign(
    account: &str,
    method: &Method,
    url: &reqwest::Url,
    headers: &[(String, String)],
    content_length: usize,
) -> String {
    let get = |name: &str| {
        headers
            .iter()
            .find(|(n, _)| n == name)
            .map_or("", |(_, v)| v.as_str())
    };
    let length = if content_length == 0 {
        String::new()
    } else {
        content_length.to_string()
    };
    let mut ms: Vec<(String, String)> = headers
        .iter()
        .filter(|(n, _)| n.starts_with("x-ms-"))
        .map(|(n, v)| (n.clone(), v.trim().to_owned()))
        .collect();
    ms.sort();
    let canonical_headers = ms.iter().fold(String::new(), |mut out, (n, v)| {
        let _ = writeln!(out, "{n}:{v}");
        out
    });
    let mut resource = format!("/{account}{}", url.path());
    let mut params: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (k, v) in url.query_pairs() {
        params
            .entry(k.to_ascii_lowercase())
            .or_default()
            .push(v.into_owned());
    }
    for (k, mut values) in params {
        values.sort();
        let _ = write!(resource, "\n{k}:{}", values.join(","));
    }
    [
        method.as_str(),
        get("content-encoding"),
        get("content-language"),
        &length,
        get("content-md5"),
        get("content-type"),
        "", // Date: x-ms-date is sent instead
        get("if-modified-since"),
        get("if-match"),
        get("if-none-match"),
        get("if-unmodified-since"),
        get("range"),
    ]
    .join("\n")
        + "\n"
        + &canonical_headers
        + &resource
}

/// Addresses and signs a call.
pub(crate) fn prepare(
    target: &Target,
    call: Call<'_>,
    now: OffsetDateTime,
) -> Result<Prepared, Json> {
    let mut url = url(target, call.bucket, call.key);
    let mut query = call.query;
    if let Auth::AzureSas { query: sas } = &target.auth {
        // The SAS's own parameters, then the call's.
        let mut combined = sas.clone();
        if !query.is_empty() {
            combined.push('&');
            combined.push_str(&query_string(&query));
        }
        url.set_query(Some(&combined));
        query.clear();
    } else if !query.is_empty() {
        url.set_query(Some(&query_string(&query)));
    }
    let mut headers = call.headers;
    headers.push(("x-ms-date".into(), http_date(now)));
    headers.push(("x-ms-version".into(), VERSION.into()));
    match &target.auth {
        Auth::AzureKey { key } => {
            let text = string_to_sign(
                target.account(),
                &call.method,
                &url,
                &headers,
                call.body.len(),
            );
            headers.push((
                "authorization".into(),
                format!("SharedKey {}:{}", target.account(), hmac_base64(key, &text)),
            ));
        }
        Auth::Bearer { token } => {
            headers.push(("authorization".into(), format!("Bearer {token}")));
        }
        Auth::AzureSas { .. } | Auth::Anonymous => {}
        Auth::S3Keys { .. } => {
            return Err(error(
                "connection",
                "an S3 access key can't sign Azure requests",
            ));
        }
    }
    if call.method == Method::PUT && call.body.is_empty() {
        headers.push(("content-length".into(), "0".into()));
    }
    Ok((url, (call.method, headers), call.body))
}

/// One page of List Blobs.
pub(crate) fn list_call<'a>(
    container: &'a str,
    prefix: &str,
    delimiter: &str,
    page_size: usize,
    cursor: Option<&str>,
) -> Call<'a> {
    let mut query = vec![
        ("restype".to_owned(), "container".to_owned()),
        ("comp".to_owned(), "list".to_owned()),
        ("maxresults".to_owned(), page_size.to_string()),
    ];
    if !prefix.is_empty() {
        query.push(("prefix".into(), prefix.to_owned()));
    }
    if !delimiter.is_empty() {
        query.push(("delimiter".into(), delimiter.to_owned()));
    }
    if let Some(cursor) = cursor {
        query.push(("marker".into(), cursor.to_owned()));
    }
    Call {
        query,
        ..Call::new(Method::GET, container, None)
    }
}

/// An `EnumerationResults` page into `objects` and `prefixes`: the next
/// page's marker, if there's more.
pub(crate) fn read_list(
    page: &Element,
    objects: &mut Vec<Json>,
    prefixes: &mut Vec<Json>,
) -> Option<String> {
    let empty = Element::default();
    let blobs = page.child("Blobs").unwrap_or(&empty);
    for item in blobs.all("Blob") {
        let props = item.child("Properties").unwrap_or(&empty);
        let mut object = Map::new();
        object.insert(
            "key".into(),
            json!(item.child_text("Name").unwrap_or_default()),
        );
        object.insert(
            "size".into(),
            props
                .child_text("Content-Length")
                .and_then(|s| s.parse::<u64>().ok())
                .map_or(Json::Null, |s| json!(s)),
        );
        object.insert(
            "modified".into(),
            props
                .child_text("Last-Modified")
                .map_or(Json::Null, |d| any_date(&d)),
        );
        object.insert(
            "etag".into(),
            props
                .child_text("Etag")
                .map_or(Json::Null, |e| json!(e.trim_matches('"'))),
        );
        objects.push(Json::Object(object));
    }
    for item in blobs.all("BlobPrefix") {
        if let Some(p) = item.child_text("Name") {
            prefixes.push(json!(p));
        }
    }
    page.child_text("NextMarker")
}

/// The copy source for Copy Blob: the blob's URL (with the SAS, for a SAS
/// connection; Shared Key and Entra authorize a source in the same
/// account themselves).
pub(crate) fn source_url(target: &Target, container: &str, blob: &str) -> String {
    let mut url = url(target, container, Some(blob));
    if let Auth::AzureSas { query } = &target.auth {
        url.set_query(Some(query));
    }
    url.to_string()
}

/// A user delegation key (Get User Delegation Key), for signing SAS URLs
/// with an Entra ID connection (sc-306). `value` is the decoded key.
#[derive(Clone)]
pub(crate) struct DelegationKey {
    pub(crate) oid: String,
    pub(crate) tid: String,
    pub(crate) start: String,
    pub(crate) expiry: String,
    pub(crate) service: String,
    pub(crate) version: String,
    pub(crate) value: Vec<u8>,
}

impl std::fmt::Debug for DelegationKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DelegationKey")
    }
}

/// Get User Delegation Key, valid from `start` until `expiry` (at most 7
/// days ahead). Only an Entra ID token may ask.
pub(crate) fn delegation_key_call<'a>(start: OffsetDateTime, expiry: OffsetDateTime) -> Call<'a> {
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><KeyInfo><Start>{}</Start><Expiry>{}</Expiry></KeyInfo>",
        iso_seconds(start),
        iso_seconds(expiry)
    );
    Call {
        query: vec![
            ("restype".into(), "service".into()),
            ("comp".into(), "userdelegationkey".into()),
        ],
        headers: vec![("content-type".into(), "application/xml".into())],
        body: body.into_bytes(),
        ..Call::new(Method::POST, "", None)
    }
}

/// A `UserDelegationKey` answer.
pub(crate) fn read_delegation_key(doc: &Element) -> Option<DelegationKey> {
    let value = STANDARD.decode(doc.child_text("Value")?.trim()).ok()?;
    Some(DelegationKey {
        oid: doc.child_text("SignedOid")?,
        tid: doc.child_text("SignedTid")?,
        start: doc.child_text("SignedStart")?,
        expiry: doc.child_text("SignedExpiry")?,
        service: doc
            .child_text("SignedService")
            .unwrap_or_else(|| "b".into()),
        version: doc.child_text("SignedVersion")?,
        value,
    })
}

/// List Containers: one page of at most 5000 names.
pub(crate) fn containers_call<'a>() -> Call<'a> {
    Call {
        query: vec![
            ("comp".into(), "list".into()),
            ("maxresults".into(), "5000".into()),
        ],
        ..Call::new(Method::GET, "", None)
    }
}

/// The container names in an `EnumerationResults` answer.
pub(crate) fn read_containers(doc: &Element) -> Vec<String> {
    doc.child("Containers").map_or_else(Vec::new, |c| {
        c.all("Container")
            .filter_map(|x| x.child_text("Name"))
            .collect()
    })
}

/// A SAS URL for one blob: `sp=r` to read, `sp=cw` to write. A service SAS
/// signed with the account key, or a user delegation SAS signed with
/// `delegation` for an Entra ID connection (sc-306). The headers the
/// request must send.
#[allow(clippy::too_many_arguments)]
pub(crate) fn presign(
    target: &Target,
    container: &str,
    blob: &str,
    method: &str,
    expires: Duration,
    content_type: Option<&str>,
    now: OffsetDateTime,
    delegation: Option<&DelegationKey>,
) -> Result<(String, Json), Json> {
    let permissions = if method == "put" { "cw" } else { "r" };
    let expiry = iso_seconds(now + expires);
    let mut url = url(target, container, Some(blob));
    let protocol = if url.scheme() == "https" { "https" } else { "" };
    let resource = format!("/blob/{}/{container}/{blob}", target.account());
    let mut pairs = vec![
        ("sv".to_owned(), SAS_VERSION.to_owned()),
        ("se".to_owned(), expiry.clone()),
        ("sr".to_owned(), "b".to_owned()),
        ("sp".to_owned(), permissions.to_owned()),
    ];
    let signature = match (&target.auth, delegation) {
        (Auth::AzureKey { key }, _) => {
            let text = [
                permissions,
                "", // start
                &expiry,
                &resource,
                "", // identifier
                "", // IP
                protocol,
                SAS_VERSION,
                "b",
                "", // snapshot time
                "", // encryption scope
                "", // rscc
                "", // rscd
                "", // rsce
                "", // rscl
                "", // rsct
            ]
            .join("\n");
            hmac_base64(key, &text)
        }
        (Auth::Bearer { .. }, Some(k)) => {
            // The 2020-12-06 and later string to sign for a user
            // delegation SAS on a blob.
            let text = [
                permissions,
                "", // start
                &expiry,
                &resource,
                &k.oid,
                &k.tid,
                &k.start,
                &k.expiry,
                &k.service,
                &k.version,
                "", // authorized user object id
                "", // unauthorized user object id
                "", // correlation id
                "", // IP
                protocol,
                SAS_VERSION,
                "b",
                "", // snapshot time
                "", // encryption scope
                "", // rscc
                "", // rscd
                "", // rsce
                "", // rscl
                "", // rsct
            ]
            .join("\n");
            for (name, value) in [
                ("skoid", &k.oid),
                ("sktid", &k.tid),
                ("skt", &k.start),
                ("ske", &k.expiry),
                ("sks", &k.service),
                ("skv", &k.version),
            ] {
                pairs.push((name.into(), value.clone()));
            }
            hmac_base64(&k.value, &text)
        }
        _ => {
            return Err(error(
                "unsupported",
                "presigned URLs on Azure need a Shared Key (account key) or Entra ID connection",
            ));
        }
    };
    if !protocol.is_empty() {
        pairs.push(("spr".into(), protocol.into()));
    }
    pairs.push(("sig".into(), signature));
    url.set_query(Some(&query_string(&pairs)));
    let mut headers = Map::new();
    if method == "put" {
        headers.insert("x-ms-blob-type".into(), json!("BlockBlob"));
        if let Some(t) = content_type {
            headers.insert("Content-Type".into(), json!(t));
        }
    }
    Ok((url.to_string(), Json::Object(headers)))
}

/// Put Block: one block of a large upload. Block ids are the same length
/// (base64 of the zero-padded part number).
pub(crate) fn block_call<'a>(
    container: &'a str,
    blob: &'a str,
    part: usize,
    body: Vec<u8>,
) -> Call<'a> {
    Call {
        query: vec![
            ("comp".into(), "block".into()),
            ("blockid".into(), block_id(part)),
        ],
        body,
        ..Call::new(Method::PUT, container, Some(blob))
    }
}

pub(crate) fn block_id(part: usize) -> String {
    STANDARD.encode(format!("{part:06}"))
}

/// Put Block List: commits `parts` blocks, in order, as the blob.
pub(crate) fn block_list_body(parts: usize) -> Vec<u8> {
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><BlockList>");
    for part in 1..=parts {
        let _ = write!(xml, "<Latest>{}</Latest>", block_id(part));
    }
    xml.push_str("</BlockList>");
    xml.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use huxley_integrations::storage::{Profile, Provider};

    fn target(base: &str, auth: Auth) -> Target {
        Target {
            profile: Profile {
                provider: Provider::AzureBlob,
                region: None,
                path_style: false,
                account: Some("devstoreaccount1".into()),
                bucket: None,
            },
            base: reqwest::Url::parse(base).unwrap(),
            auth,
        }
    }

    /// Azurite's well-known development key.
    fn dev_key() -> Auth {
        Auth::AzureKey {
            key: STANDARD
                .decode("Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==")
                .unwrap(),
        }
    }

    #[test]
    fn dates_are_http_dates() {
        let t = OffsetDateTime::from_unix_timestamp(1_798_128_000).unwrap(); // 2026-12-24T16:00:00Z
        assert_eq!(http_date(t), "Thu, 24 Dec 2026 16:00:00 GMT");
        assert_eq!(iso_seconds(t), "2026-12-24T16:00:00Z");
    }

    #[test]
    fn shared_key_signs_the_canonical_request() {
        let t = target("http://127.0.0.1:10000/devstoreaccount1", dev_key());
        let mut call = list_call("reports", "2026/", "/", 10, None);
        call.headers
            .push(("x-ms-client-request-id".into(), "1".into()));
        let now = OffsetDateTime::from_unix_timestamp(1_798_128_000).unwrap();
        let (url, (method, headers), _) = prepare(&t, call, now).unwrap();
        assert_eq!(method, Method::GET);
        assert_eq!(
            url.as_str(),
            "http://127.0.0.1:10000/devstoreaccount1/reports?restype=container&comp=list&maxresults=10&prefix=2026%2F&delimiter=%2F"
        );
        let text = string_to_sign("devstoreaccount1", &method, &url, &headers, 0);
        assert_eq!(
            text,
            "GET\n\n\n\n\n\n\n\n\n\n\n\nx-ms-client-request-id:1\nx-ms-date:Thu, 24 Dec 2026 16:00:00 GMT\nx-ms-version:2023-11-03\n\
             /devstoreaccount1/devstoreaccount1/reports\ncomp:list\ndelimiter:/\nmaxresults:10\nprefix:2026/\nrestype:container"
        );
        let auth = headers.iter().find(|(n, _)| n == "authorization").unwrap();
        assert!(auth.1.starts_with("SharedKey devstoreaccount1:"));
    }

    #[test]
    fn sas_tokens_go_in_the_url() {
        let t = target(
            "https://contoso.blob.core.windows.net",
            Auth::AzureSas {
                query: "sv=2022-11-02&sig=abc%2B".into(),
            },
        );
        let now = OffsetDateTime::from_unix_timestamp(1_798_128_000).unwrap();
        let (url, (_, headers), _) =
            prepare(&t, list_call("c", "", "", 5, Some("m1")), now).unwrap();
        assert_eq!(
            url.as_str(),
            "https://contoso.blob.core.windows.net/c?sv=2022-11-02&sig=abc%2B&restype=container&comp=list&maxresults=5&marker=m1"
        );
        assert!(!headers.iter().any(|(n, _)| n == "authorization"));
        assert!(
            presign(
                &t,
                "c",
                "b",
                "get",
                Duration::from_secs(60),
                None,
                now,
                None
            )
            .is_err()
        );
    }

    #[test]
    fn presigned_urls_are_service_sas() {
        let t = target("https://contoso.blob.core.windows.net", dev_key());
        let now = OffsetDateTime::from_unix_timestamp(1_798_128_000).unwrap();
        let (url, headers) = presign(
            &t,
            "c",
            "a b.txt",
            "put",
            Duration::from_hours(1),
            Some("text/csv"),
            now,
            None,
        )
        .unwrap();
        assert!(url.starts_with(
            "https://contoso.blob.core.windows.net/c/a%20b.txt?sv=2022-11-02&se=2026-12-24T17%3A00%3A00Z&sr=b&sp=cw&spr=https&sig="
        ), "{url}");
        assert_eq!(
            headers,
            json!({ "x-ms-blob-type": "BlockBlob", "Content-Type": "text/csv" })
        );
    }

    #[test]
    fn user_delegation_sas_is_signed_with_the_key() {
        let t = target(
            "https://contoso.blob.core.windows.net",
            Auth::Bearer { token: "t".into() },
        );
        let now = OffsetDateTime::from_unix_timestamp(1_798_128_000).unwrap();
        let doc = super::super::xml::parse(
            "<UserDelegationKey><SignedOid>oid-1</SignedOid><SignedTid>tid-1</SignedTid>\
             <SignedStart>2026-12-24T15:59:00Z</SignedStart><SignedExpiry>2026-12-24T17:00:00Z</SignedExpiry>\
             <SignedService>b</SignedService><SignedVersion>2023-11-03</SignedVersion>\
             <Value>a2V5LWJ5dGVz</Value></UserDelegationKey>",
        )
        .unwrap();
        let key = read_delegation_key(&doc).unwrap();
        assert_eq!(key.value, b"key-bytes");
        // Without a key, an Entra connection can't presign.
        assert!(
            presign(
                &t,
                "c",
                "b",
                "get",
                Duration::from_hours(1),
                None,
                now,
                None
            )
            .is_err()
        );
        let (url, _) = presign(
            &t,
            "c",
            "a b.txt",
            "get",
            Duration::from_hours(1),
            None,
            now,
            Some(&key),
        )
        .unwrap();
        let expected = hmac_base64(
            b"key-bytes",
            "r\n\n2026-12-24T17:00:00Z\n/blob/devstoreaccount1/c/a b.txt\noid-1\ntid-1\n\
             2026-12-24T15:59:00Z\n2026-12-24T17:00:00Z\nb\n2023-11-03\n\n\n\n\nhttps\n2022-11-02\nb\n\n\n\n\n\n\n",
        );
        assert!(
            url.starts_with(
                "https://contoso.blob.core.windows.net/c/a%20b.txt?sv=2022-11-02&se=2026-12-24T17%3A00%3A00Z&sr=b&sp=r&skoid=oid-1&sktid=tid-1&skt=2026-12-24T15%3A59%3A00Z&ske=2026-12-24T17%3A00%3A00Z&sks=b&skv=2023-11-03&spr=https&sig="
            ),
            "{url}"
        );
        assert!(url.ends_with(&encode(&expected, false)), "{url}");
        let call = delegation_key_call(now, now + Duration::from_hours(1));
        assert_eq!(call.method, Method::POST);
        assert!(
            String::from_utf8(call.body)
                .unwrap()
                .contains("<Expiry>2026-12-24T17:00:00Z</Expiry>")
        );
    }

    #[test]
    fn block_lists_name_every_block() {
        assert_eq!(block_id(1), STANDARD.encode("000001"));
        let xml = String::from_utf8(block_list_body(2)).unwrap();
        assert!(xml.ends_with(&format!(
            "<BlockList><Latest>{}</Latest><Latest>{}</Latest></BlockList>",
            block_id(1),
            block_id(2)
        )));
    }

    #[test]
    fn lists_read_blobs_and_prefixes() {
        let page = super::super::xml::parse(
            r#"<EnumerationResults ContainerName="c"><Blobs>
<Blob><Name>a/1.txt</Name><Properties><Last-Modified>Thu, 24 Dec 2026 16:00:00 GMT</Last-Modified><Etag>0x8D</Etag><Content-Length>7</Content-Length></Properties></Blob>
<BlobPrefix><Name>a/b/</Name></BlobPrefix></Blobs><NextMarker/></EnumerationResults>"#,
        )
        .unwrap();
        let (mut objects, mut prefixes) = (Vec::new(), Vec::new());
        assert_eq!(read_list(&page, &mut objects, &mut prefixes), None);
        assert_eq!(
            objects,
            [
                json!({ "key": "a/1.txt", "size": 7, "modified": "2026-12-24T16:00:00Z", "etag": "0x8D" })
            ]
        );
        assert_eq!(prefixes, [json!("a/b/")]);
    }
}
