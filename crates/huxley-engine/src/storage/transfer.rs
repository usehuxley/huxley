//! Large objects (sc-306): `storage.put` with `from_url` streams a download
//! into an object, part by part, so it isn't held in memory or capped at
//! the 25 MiB a step's own values may be.
//!
//! - The download goes through the egress client and policy, like
//!   `http.request`.
//! - Up to one part, it's a single upload. Beyond that, S3 gets a multipart
//!   upload (`CreateMultipartUpload`, `UploadPart`, then
//!   `CompleteMultipartUpload`, aborted on any failure), and Azure gets
//!   blocks (`Put Block`, then `Put Block List`; blocks never committed are
//!   discarded by the service).
//! - The whole object is capped at `[engine.egress] max_transfer_bytes`.

use reqwest::Method;
use reqwest::header::{HeaderName, HeaderValue};
use serde_json::{Value as Json, json};

use super::{Call, Target, azure, classify, failed, header, send, what, xml};
use crate::egress::Egress;
use crate::walk::error;
use huxley_integrations::storage::Provider;

/// The smallest part sent (S3's minimum is 5 MiB, except the last).
pub(crate) const PART_BYTES: usize = 8 * 1024 * 1024;
/// S3's and Azure's most parts (Azure allows 50,000 blocks).
const MAX_PARTS: u64 = 10_000;

/// The part size for objects up to `cap` bytes: [`PART_BYTES`], or more so
/// the largest fits in [`MAX_PARTS`].
pub(crate) fn part_size(cap: u64) -> usize {
    let needed = cap.div_ceil(MAX_PARTS);
    usize::try_from(needed)
        .unwrap_or(usize::MAX)
        .max(PART_BYTES)
}

/// `with.headers` for the download: an object of text values. Hop-by-hop
/// and framing headers aren't the step's to set.
fn download_headers(with: &Json) -> Result<Vec<(HeaderName, HeaderValue)>, Json> {
    let map = match &with["headers"] {
        Json::Null => return Ok(Vec::new()),
        Json::Object(map) => map,
        _ => return Err(error("definition", "headers is an object of text values")),
    };
    let mut out = Vec::new();
    for (name, value) in map {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "content-length" | "transfer-encoding" | "connection" | "te" | "upgrade"
        ) {
            return Err(error("definition", format!("headers can't set {name}")));
        }
        let text = match value {
            Json::String(s) => s.clone(),
            Json::Number(n) => n.to_string(),
            _ => return Err(error("definition", format!("header {name:?} is text"))),
        };
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| error("definition", format!("{name:?} isn't a header name")))?;
        let value = HeaderValue::from_str(&text).map_err(|_| {
            error(
                "definition",
                format!("header {name}'s value isn't plain text"),
            )
        })?;
        out.push((name, value));
    }
    Ok(out)
}

/// What an object is being written with: its content type and the
/// provider's metadata and condition headers.
pub(crate) struct Written {
    pub(crate) content_type: String,
    /// `x-amz-meta-*` or `x-ms-meta-*`.
    pub(crate) metadata: Vec<(String, String)>,
    pub(crate) overwrite: bool,
}

/// The download, read a part at a time.
struct Parts {
    response: reqwest::Response,
    carry: Vec<u8>,
    done: bool,
}

impl Parts {
    /// The next `size` bytes (fewer at the end; none once it has ended).
    async fn next(&mut self, size: usize) -> Result<Vec<u8>, Json> {
        let mut buffer = std::mem::take(&mut self.carry);
        while buffer.len() < size && !self.done {
            match self.response.chunk().await.map_err(classify)? {
                Some(chunk) => buffer.extend_from_slice(&chunk),
                None => self.done = true,
            }
        }
        if buffer.len() > size {
            self.carry = buffer.split_off(size);
        }
        Ok(buffer)
    }

    fn ended(&self) -> bool {
        self.done && self.carry.is_empty()
    }
}

fn too_big(cap: u64) -> Json {
    error(
        "limit",
        format!("the download is more than the {cap} bytes allowed"),
    )
}

/// Downloads `with.from_url` into `bucket/key`.
pub(crate) async fn put_from_url(
    egress: &Egress,
    target: &Target,
    bucket: &str,
    key: &str,
    with: &Json,
    content_type: Option<String>,
    written: impl FnOnce(String) -> Result<Written, Json>,
) -> Result<Json, Json> {
    let source = with["from_url"]
        .as_str()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| error("definition", "from_url is the URL to download"))?;
    let url = reqwest::Url::parse(source)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .ok_or_else(|| error("definition", "from_url is an http or https URL"))?;
    egress
        .policy
        .check_url(&url)
        .map_err(|b| error("egress", b.0))?;
    let cap = egress.config().max_transfer_bytes;
    let mut request = egress.client.get(url);
    for (name, value) in download_headers(with)? {
        request = request.header(name, value);
    }
    let response = request.send().await.map_err(classify)?;
    if !response.status().is_success() {
        let status = response.status().as_u16();
        let mut e = error("download", format!("the download answered {status}"));
        e["status"] = json!(status);
        return Err(e);
    }
    if let Some(length) = response.content_length()
        && length > cap
    {
        return Err(error(
            "limit",
            format!("the download is {length} bytes, more than the {cap} allowed"),
        ));
    }
    let content_type = content_type
        .or_else(|| header(response.headers(), "content-type"))
        .unwrap_or_else(|| "application/octet-stream".to_owned());
    let written = written(content_type)?;
    let size = part_size(cap);
    let mut parts = Parts {
        response,
        carry: Vec::new(),
        done: false,
    };
    let mut chunk = parts.next(size).await?;
    if parts.ended() {
        // One part: a plain upload.
        if chunk.len() as u64 > cap {
            return Err(too_big(cap));
        }
        let total = chunk.len();
        return single(egress, target, bucket, key, &written, chunk, total).await;
    }
    let mut upload = Upload::start(egress, target, bucket, key, &written).await?;
    let mut total: u64 = 0;
    let mut part = 0usize;
    let sent: Result<(), Json> = async {
        loop {
            part += 1;
            total += chunk.len() as u64;
            if total > cap {
                return Err(too_big(cap));
            }
            upload
                .part(egress, target, bucket, key, part, chunk)
                .await?;
            if parts.ended() {
                return Ok(());
            }
            chunk = parts.next(size).await?;
            if chunk.is_empty() {
                return Ok(());
            }
        }
    }
    .await;
    let done = match sent {
        Ok(()) => {
            upload
                .complete(egress, target, bucket, key, &written, part)
                .await
        }
        Err(e) => Err(e),
    };
    match done {
        Ok(etag) => Ok(json!({
            "bucket": bucket, "key": key, "size": total, "etag": etag, "parts": part,
        })),
        Err(e) => {
            upload.abort(egress, target, bucket, key).await;
            Err(e)
        }
    }
}

/// The headers a plain upload sends.
pub(crate) fn put_headers(provider: Provider, written: &Written) -> Vec<(String, String)> {
    let mut headers = vec![("content-type".to_owned(), written.content_type.clone())];
    if !written.overwrite {
        headers.push(("if-none-match".into(), "*".into()));
    }
    if provider == Provider::AzureBlob {
        headers.push(("x-ms-blob-type".into(), "BlockBlob".into()));
    }
    headers.extend(written.metadata.iter().cloned());
    headers
}

async fn single(
    egress: &Egress,
    target: &Target,
    bucket: &str,
    key: &str,
    written: &Written,
    body: Vec<u8>,
    size: usize,
) -> Result<Json, Json> {
    let mut call = Call::new(Method::PUT, bucket, Some(key));
    call.headers = put_headers(target.profile.provider, written);
    call.body = body;
    let response = send(egress, target, call).await?;
    if !response.status().is_success() {
        return Err(failed(response, &what(bucket, Some(key))).await);
    }
    let etag = header(response.headers(), "etag").map(|e| e.trim_matches('"').to_owned());
    Ok(json!({ "bucket": bucket, "key": key, "size": size, "etag": etag, "parts": 1 }))
}

/// A multipart upload (S3) or a blob's blocks (Azure) under way.
enum Upload {
    S3 { id: String, etags: Vec<String> },
    Azure,
}

impl Upload {
    async fn start(
        egress: &Egress,
        target: &Target,
        bucket: &str,
        key: &str,
        written: &Written,
    ) -> Result<Self, Json> {
        match target.profile.provider {
            Provider::AzureBlob => Ok(Self::Azure),
            Provider::S3 => {
                let mut call = Call::new(Method::POST, bucket, Some(key));
                call.query = vec![("uploads".into(), String::new())];
                call.headers = vec![("content-type".into(), written.content_type.clone())];
                call.headers.extend(written.metadata.iter().cloned());
                let response = send(egress, target, call).await?;
                if !response.status().is_success() {
                    return Err(failed(response, &what(bucket, Some(key))).await);
                }
                let bytes = super::read_body(response, super::MAX_ERROR_BYTES).await?;
                let id = xml::parse(&String::from_utf8_lossy(&bytes))
                    .ok()
                    .and_then(|d| d.child_text("UploadId"))
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| error("storage", "the service didn't start the upload"))?;
                Ok(Self::S3 {
                    id,
                    etags: Vec::new(),
                })
            }
        }
    }

    async fn part(
        &mut self,
        egress: &Egress,
        target: &Target,
        bucket: &str,
        key: &str,
        number: usize,
        body: Vec<u8>,
    ) -> Result<(), Json> {
        let call = match self {
            Self::S3 { id, .. } => {
                let mut call = Call::new(Method::PUT, bucket, Some(key));
                call.query = vec![
                    ("partNumber".into(), number.to_string()),
                    ("uploadId".into(), id.clone()),
                ];
                call.body = body;
                call
            }
            Self::Azure => azure::block_call(bucket, key, number, body),
        };
        let response = send(egress, target, call).await?;
        if !response.status().is_success() {
            return Err(failed(response, &what(bucket, Some(key))).await);
        }
        if let Self::S3 { etags, .. } = self {
            let etag = header(response.headers(), "etag")
                .ok_or_else(|| error("storage", "the service gave a part no ETag"))?;
            etags.push(etag);
        }
        Ok(())
    }

    /// Commits the parts: the object's `ETag`.
    async fn complete(
        &self,
        egress: &Egress,
        target: &Target,
        bucket: &str,
        key: &str,
        written: &Written,
        parts: usize,
    ) -> Result<Option<String>, Json> {
        let mut call = Call::new(Method::POST, bucket, Some(key));
        match self {
            Self::S3 { id, etags } => {
                call.query = vec![("uploadId".into(), id.clone())];
                call.headers = vec![("content-type".into(), "application/xml".into())];
                call.body = s3_complete_body(etags).into_bytes();
            }
            Self::Azure => {
                call.method = Method::PUT;
                call.query = vec![("comp".into(), "blocklist".into())];
                call.headers = vec![
                    ("content-type".into(), "application/xml".into()),
                    (
                        "x-ms-blob-content-type".into(),
                        written.content_type.clone(),
                    ),
                ];
                call.headers.extend(written.metadata.iter().cloned());
                call.body = azure::block_list_body(parts);
            }
        }
        if !written.overwrite {
            call.headers.push(("if-none-match".into(), "*".into()));
        }
        let response = send(egress, target, call).await?;
        if !response.status().is_success() {
            return Err(failed(response, &what(bucket, Some(key))).await);
        }
        let etag = header(response.headers(), "etag").map(|e| e.trim_matches('"').to_owned());
        if let Self::S3 { .. } = self {
            // A 200 can still carry an <Error>; the ETag is in the body.
            let bytes = super::read_body(response, super::MAX_ERROR_BYTES).await?;
            let doc = xml::parse(&String::from_utf8_lossy(&bytes)).ok();
            if let Some(doc) = &doc
                && doc.name == "Error"
            {
                return Err(super::failure(
                    500,
                    doc.child_text("Code"),
                    doc.child_text("Message"),
                    &what(bucket, Some(key)),
                ));
            }
            return Ok(doc
                .and_then(|d| d.child_text("ETag"))
                .map(|e| e.trim_matches('"').to_owned())
                .or(etag));
        }
        Ok(etag)
    }

    /// Gives up an S3 upload, so its parts aren't kept (and billed).
    /// Azure discards uncommitted blocks itself.
    async fn abort(&self, egress: &Egress, target: &Target, bucket: &str, key: &str) {
        if let Self::S3 { id, .. } = self {
            let mut call = Call::new(Method::DELETE, bucket, Some(key));
            call.query = vec![("uploadId".into(), id.clone())];
            let _ = send(egress, target, call).await;
        }
    }
}

/// `<CompleteMultipartUpload>` with each part's number and `ETag`.
fn s3_complete_body(etags: &[String]) -> String {
    use std::fmt::Write as _;
    let mut xml = String::from("<CompleteMultipartUpload>");
    for (i, etag) in etags.iter().enumerate() {
        let etag = etag
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let _ = write!(
            xml,
            "<Part><PartNumber>{}</PartNumber><ETag>{etag}</ETag></Part>",
            i + 1
        );
    }
    xml.push_str("</CompleteMultipartUpload>");
    xml
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_grow_to_fit_the_cap() {
        assert_eq!(part_size(1024), PART_BYTES);
        assert_eq!(part_size(5 * 1024 * 1024 * 1024), PART_BYTES);
        assert_eq!(part_size(200 * 1024 * 1024 * 1024), 21_474_837);
    }

    #[test]
    fn completion_lists_every_part() {
        assert_eq!(
            s3_complete_body(&["\"a\"".into(), "\"b\"".into()]),
            "<CompleteMultipartUpload><Part><PartNumber>1</PartNumber><ETag>\"a\"</ETag></Part>\
             <Part><PartNumber>2</PartNumber><ETag>\"b\"</ETag></Part></CompleteMultipartUpload>"
        );
    }

    #[test]
    fn download_headers_are_checked() {
        assert!(download_headers(&json!({ "headers": { "Authorization": "Bearer x" } })).is_ok());
        assert!(download_headers(&json!({ "headers": { "Host": "x" } })).is_err());
        assert!(download_headers(&json!({ "headers": { "a b": "x" } })).is_err());
        assert!(download_headers(&json!({ "headers": "x" })).is_err());
    }
}
