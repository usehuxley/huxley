//! S3 and S3-compatible services: addressing (path or virtual-host style)
//! and AWS Signature Version 4 (`aws-sigv4`), for requests and presigned
//! URLs.

use std::time::{Duration, SystemTime};

use aws_credential_types::Credentials;
use aws_sigv4::http_request::{
    PayloadChecksumKind, PercentEncodingMode, SignableBody, SignableRequest, SignatureLocation,
    SigningSettings, UriPathNormalizationMode, sign,
};
use aws_sigv4::sign::v4;
use aws_smithy_runtime_api::client::identity::Identity;
use reqwest::Method;
use serde_json::{Map, Value as Json, json};

use super::xml::Element;
use super::{Auth, Call, Prepared, Target, any_date, encode, query_string};
use crate::walk::error;

const SERVICE: &str = "s3";

/// The URL for a bucket (and key), path or virtual-host style.
fn url(
    target: &Target,
    bucket: &str,
    key: Option<&str>,
    query: &[(String, String)],
) -> Result<reqwest::Url, Json> {
    let mut url = target.base.clone();
    let base_path = url.path().trim_end_matches('/').to_owned();
    let key_path = key.map_or_default(|k| format!("/{}", encode(k, true)));
    if bucket.is_empty() {
        // The service itself (ListBuckets).
        url.set_path(&format!("{base_path}/"));
    } else if target.profile.path_style {
        url.set_path(&format!("{base_path}/{}{key_path}", encode(bucket, false)));
    } else {
        let host = url.host_str().unwrap_or_default().to_owned();
        url.set_host(Some(&format!("{bucket}.{host}")))
            .map_err(|_| {
                error(
                    "definition",
                    format!("{bucket:?} can't be in a host name: use path_style"),
                )
            })?;
        let path = if key_path.is_empty() {
            "/".to_owned()
        } else {
            key_path
        };
        url.set_path(&format!("{base_path}{path}"));
    }
    if query.is_empty() {
        url.set_query(None);
    } else {
        url.set_query(Some(&query_string(query)));
    }
    Ok(url)
}

fn signing_failed(e: &dyn std::fmt::Display) -> Json {
    error("internal", format!("signing the request: {e}"))
}

/// Signs `headers` for `method url` with the key: the headers to add.
#[allow(clippy::too_many_arguments)]
fn signed_headers(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: &[u8],
    id: &str,
    secret: &str,
    region: &str,
    time: SystemTime,
) -> Result<Vec<(String, String)>, Json> {
    let identity: Identity = Credentials::new(id, secret, None, None, "huxley-connection").into();
    let mut settings = SigningSettings::default();
    settings.percent_encoding_mode = PercentEncodingMode::Single;
    settings.uri_path_normalization_mode = UriPathNormalizationMode::Disabled;
    settings.payload_checksum_kind = PayloadChecksumKind::XAmzSha256;
    let params = v4::SigningParams::builder()
        .identity(&identity)
        .region(region)
        .name(SERVICE)
        .time(time)
        .settings(settings)
        .build()
        .map_err(|e| signing_failed(&e))?
        .into();
    let request = SignableRequest::new(
        method,
        url,
        headers.iter().map(|(n, v)| (n.as_str(), v.as_str())),
        SignableBody::Bytes(body),
    )
    .map_err(|e| signing_failed(&e))?;
    let (instructions, _) = sign(request, &params)
        .map_err(|e| signing_failed(&e))?
        .into_parts();
    let (added, _) = instructions.into_parts();
    Ok(added
        .into_iter()
        .map(|h| (h.name().to_owned(), h.value().to_owned()))
        .collect())
}

fn region(target: &Target) -> &str {
    target.profile.region.as_deref().unwrap_or("us-east-1")
}

/// Addresses and signs a call.
pub(crate) fn prepare(target: &Target, call: Call<'_>, now: SystemTime) -> Result<Prepared, Json> {
    let url = url(target, call.bucket, call.key, &call.query)?;
    let mut headers = call.headers;
    if let Auth::S3Keys { id, secret } = &target.auth {
        let added = signed_headers(
            call.method.as_str(),
            url.as_str(),
            &headers,
            &call.body,
            id,
            secret,
            region(target),
            now,
        )?;
        headers.extend(added);
    }
    Ok((url, (call.method, headers), call.body))
}

/// One page of `ListObjectsV2`.
pub(crate) fn list_call<'a>(
    bucket: &'a str,
    prefix: &str,
    delimiter: &str,
    page_size: usize,
    cursor: Option<&str>,
) -> Call<'a> {
    let mut query = vec![("list-type".to_owned(), "2".to_owned())];
    if let Some(cursor) = cursor {
        query.push(("continuation-token".into(), cursor.to_owned()));
    }
    if !delimiter.is_empty() {
        query.push(("delimiter".into(), delimiter.to_owned()));
    }
    query.push(("max-keys".into(), page_size.to_string()));
    if !prefix.is_empty() {
        query.push(("prefix".into(), prefix.to_owned()));
    }
    Call {
        query,
        ..Call::new(Method::GET, bucket, None)
    }
}

/// The bucket names in a `ListAllMyBucketsResult` (`ListBuckets`).
pub(crate) fn read_buckets(doc: &Element) -> Vec<String> {
    doc.child("Buckets").map_or_else(Vec::new, |b| {
        b.all("Bucket")
            .filter_map(|x| x.child_text("Name"))
            .collect()
    })
}

/// A `ListBucketResult` page into `objects` and `prefixes`: the next
/// page's token, if there's more.
pub(crate) fn read_list(
    page: &Element,
    objects: &mut Vec<Json>,
    prefixes: &mut Vec<Json>,
) -> Option<String> {
    for item in page.all("Contents") {
        let mut object = Map::new();
        object.insert(
            "key".into(),
            json!(item.child_text("Key").unwrap_or_default()),
        );
        object.insert(
            "size".into(),
            item.child_text("Size")
                .and_then(|s| s.parse::<u64>().ok())
                .map_or(Json::Null, |s| json!(s)),
        );
        object.insert(
            "modified".into(),
            item.child_text("LastModified")
                .map_or(Json::Null, |d| any_date(&d)),
        );
        object.insert(
            "etag".into(),
            item.child_text("ETag")
                .map_or(Json::Null, |e| json!(e.trim_matches('"'))),
        );
        objects.push(Json::Object(object));
    }
    for item in page.all("CommonPrefixes") {
        if let Some(p) = item.child_text("Prefix") {
            prefixes.push(json!(p));
        }
    }
    let truncated = page.child_text("IsTruncated").as_deref() == Some("true");
    truncated
        .then(|| page.child_text("NextContinuationToken"))
        .flatten()
}

/// A presigned URL (query-string `SigV4`), and the headers the request
/// must send.
pub(crate) fn presign(
    target: &Target,
    bucket: &str,
    key: &str,
    method: &str,
    expires: Duration,
    content_type: Option<&str>,
    now: SystemTime,
) -> Result<(String, Json), Json> {
    let Auth::S3Keys { id, secret } = &target.auth else {
        return Err(error(
            "unsupported",
            "presigned URLs need a connection with an access key",
        ));
    };
    let mut url = url(target, bucket, Some(key), &[])?;
    let method = if method == "put" { "PUT" } else { "GET" };
    let mut headers: Vec<(String, String)> = Vec::new();
    if method == "PUT"
        && let Some(t) = content_type
    {
        headers.push(("content-type".into(), t.to_owned()));
    }
    let identity: Identity = Credentials::new(id, secret, None, None, "huxley-connection").into();
    let mut settings = SigningSettings::default();
    settings.percent_encoding_mode = PercentEncodingMode::Single;
    settings.uri_path_normalization_mode = UriPathNormalizationMode::Disabled;
    settings.payload_checksum_kind = PayloadChecksumKind::NoHeader;
    settings.signature_location = SignatureLocation::QueryParams;
    settings.expires_in = Some(expires);
    let params = v4::SigningParams::builder()
        .identity(&identity)
        .region(region(target))
        .name(SERVICE)
        .time(now)
        .settings(settings)
        .build()
        .map_err(|e| signing_failed(&e))?
        .into();
    let request = SignableRequest::new(
        method,
        url.as_str(),
        headers.iter().map(|(n, v)| (n.as_str(), v.as_str())),
        SignableBody::UnsignedPayload,
    )
    .map_err(|e| signing_failed(&e))?;
    let (instructions, _) = sign(request, &params)
        .map_err(|e| signing_failed(&e))?
        .into_parts();
    let (_, params) = instructions.into_parts();
    let pairs: Vec<(String, String)> = params
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.into_owned()))
        .collect();
    url.set_query(Some(&query_string(&pairs)));
    let headers: Map<String, Json> = headers
        .into_iter()
        .map(|(_, v)| ("Content-Type".to_owned(), json!(v)))
        .collect();
    Ok((url.to_string(), Json::Object(headers)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use huxley_integrations::storage::{Profile, Provider};

    fn target(base: &str, path_style: bool) -> Target {
        Target {
            profile: Profile {
                provider: Provider::S3,
                region: Some("us-east-1".into()),
                path_style,
                account: None,
                bucket: None,
            },
            base: reqwest::Url::parse(base).unwrap(),
            auth: Auth::S3Keys {
                id: "AKIAIOSFODNN7EXAMPLE".into(),
                secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            },
        }
    }

    #[test]
    fn urls_are_path_or_virtual_host_style() {
        let t = target("http://minio.lan:9000", true);
        assert_eq!(
            url(&t, "acme", Some("a b/c.txt"), &[]).unwrap().as_str(),
            "http://minio.lan:9000/acme/a%20b/c.txt"
        );
        let t = target("https://s3.us-east-1.amazonaws.com", false);
        assert_eq!(
            url(&t, "acme", Some("x/y"), &[("prefix".into(), "a b".into())])
                .unwrap()
                .as_str(),
            "https://acme.s3.us-east-1.amazonaws.com/x/y?prefix=a%20b"
        );
        assert_eq!(
            url(&t, "acme", None, &[]).unwrap().as_str(),
            "https://acme.s3.us-east-1.amazonaws.com/"
        );
    }

    /// AWS's documented presigned URL example (S3 developer guide,
    /// "Authenticating Requests: Using Query Parameters").
    #[test]
    fn presigned_urls_match_aws_example() {
        let t = target("https://s3.amazonaws.com", false);
        let at = SystemTime::UNIX_EPOCH + Duration::from_hours(380_376); // 2013-05-24T00:00:00Z
        let (url, headers) = presign(
            &t,
            "examplebucket",
            "test.txt",
            "get",
            Duration::from_hours(24),
            None,
            at,
        )
        .unwrap();
        assert!(
            url.ends_with(
                "X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
            ),
            "{url}"
        );
        assert!(url.starts_with("https://examplebucket.s3.amazonaws.com/test.txt?"));
        assert_eq!(headers, json!({}));
    }

    /// AWS's documented GET Object example (S3 API reference, "Examples:
    /// Signature Calculations"): the same signature for the same request.
    #[test]
    fn requests_are_signed_like_aws_example() {
        let t = target("https://s3.amazonaws.com", false);
        let at = SystemTime::UNIX_EPOCH + Duration::from_hours(380_376);
        let mut call = Call::new(Method::GET, "examplebucket", Some("test.txt"));
        call.headers.push(("range".into(), "bytes=0-9".into()));
        let (url, (_, headers), _) = prepare(&t, call, at).unwrap();
        assert_eq!(
            url.as_str(),
            "https://examplebucket.s3.amazonaws.com/test.txt"
        );
        let auth = headers
            .iter()
            .find(|(n, _)| n == "authorization")
            .map(|(_, v)| v.clone())
            .unwrap();
        assert!(
            auth.ends_with(
                "Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
            ),
            "{auth}"
        );
    }

    #[test]
    fn buckets_are_listed_from_the_service() {
        let t = target("https://s3.us-east-1.amazonaws.com", false);
        assert_eq!(
            url(&t, "", None, &[]).unwrap().as_str(),
            "https://s3.us-east-1.amazonaws.com/"
        );
        let doc = super::super::xml::parse(
            "<ListAllMyBucketsResult><Buckets><Bucket><Name>b</Name></Bucket><Bucket><Name>a</Name></Bucket></Buckets></ListAllMyBucketsResult>",
        )
        .unwrap();
        assert_eq!(read_buckets(&doc), ["b", "a"]);
    }

    #[test]
    fn lists_read_pages_and_prefixes() {
        let page = super::super::xml::parse(
            r#"<ListBucketResult><IsTruncated>true</IsTruncated>
<Contents><Key>a/1.txt</Key><LastModified>2026-12-24T10:00:00.000Z</LastModified><ETag>"abc"</ETag><Size>12</Size></Contents>
<CommonPrefixes><Prefix>a/b/</Prefix></CommonPrefixes>
<NextContinuationToken>tok==</NextContinuationToken></ListBucketResult>"#,
        )
        .unwrap();
        let (mut objects, mut prefixes) = (Vec::new(), Vec::new());
        let next = read_list(&page, &mut objects, &mut prefixes);
        assert_eq!(next.as_deref(), Some("tok=="));
        assert_eq!(
            objects,
            [
                json!({ "key": "a/1.txt", "size": 12, "modified": "2026-12-24T10:00:00Z", "etag": "abc" })
            ]
        );
        assert_eq!(prefixes, [json!("a/b/")]);
    }
}
