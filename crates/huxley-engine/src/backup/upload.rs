//! Uploading a backup in parts (ADR-145): S3 multipart uploads and Azure
//! block blobs, through a storage integration's connection (ADR-142) and
//! the engine's egress client.

use std::fmt::Write as _;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::{Bytes, BytesMut};
use huxley_integrations::storage::Provider;
use reqwest::Method;
use serde_json::Value as Json;
use tokio::sync::mpsc;

use crate::egress::Egress;
use crate::storage::{Call, Target, failed, send};

/// Each part's size: 10,000 S3 parts of this make 320 GiB.
pub const PART_BYTES: usize = 32 * 1024 * 1024;
const ATTEMPTS: u32 = 4;

fn message(e: &Json) -> String {
    e["message"]
        .as_str()
        .map_or_else(|| e.to_string(), str::to_owned)
}

/// Whether a failure is worth trying again.
fn retryable(e: &Json) -> bool {
    matches!(e["kind"].as_str(), Some("network" | "timeout"))
        || e["status"].as_u64().is_some_and(|s| s >= 500 || s == 429)
}

/// Sends `call` (made by `make`), trying again on network errors and 5xx.
async fn send_retried<'a>(
    egress: &Egress,
    target: &Target,
    what: &str,
    make: impl Fn() -> Call<'a>,
) -> Result<reqwest::Response, String> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        let e: Json = match send(egress, target, make()).await {
            Ok(response) if response.status().is_success() => return Ok(response),
            Ok(response) => failed(response, what).await,
            Err(e) => e,
        };
        if attempt >= ATTEMPTS || !retryable(&e) {
            return Err(message(&e));
        }
        tokio::time::sleep(Duration::from_secs(2u64.pow(attempt))).await;
    }
}

/// Downloads `key` from `bucket`: its bytes as they arrive, down a channel
/// (a read that fails sends its error last).
pub(super) async fn download(
    egress: &Egress,
    target: &Target,
    bucket: &str,
    key: &str,
) -> Result<mpsc::Receiver<Result<Bytes, String>>, String> {
    let what = format!("{bucket}/{key}");
    let mut response = send_retried(egress, target, &what, || {
        Call::new(Method::GET, bucket, Some(key))
    })
    .await?;
    let (tx, rx) = mpsc::channel(8);
    tokio::spawn(async move {
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    if tx.send(Ok(chunk)).await.is_err() {
                        return;
                    }
                }
                Ok(None) => return,
                Err(e) => {
                    let _ = tx.send(Err(format!("downloading {what}: {e}"))).await;
                    return;
                }
            }
        }
    });
    Ok(rx)
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = text.find(open)? + open.len();
    let end = text[start..].find(close)? + start;
    Some(&text[start..end])
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// An upload in progress.
enum Upload {
    S3 { id: String, parts: Vec<String> },
    Azure { blocks: Vec<String> },
}

/// Uploads what `chunks` brings (an `Err` in it stops the upload) to `bucket`/`key`: in one request when it
/// fits in a part, else in parts. Returns the bytes uploaded. An upload
/// that fails is aborted (S3); Azure drops uncommitted blocks itself.
pub async fn upload(
    egress: &Egress,
    target: &Target,
    bucket: &str,
    key: &str,
    content_type: &str,
    mut chunks: mpsc::Receiver<Result<Bytes, String>>,
) -> Result<u64, String> {
    let what = format!("{bucket}/{key}");
    let mut buf = BytesMut::with_capacity(PART_BYTES + 1024 * 1024);
    let mut upload: Option<Upload> = None;
    let mut total = 0u64;
    let result = async {
        loop {
            let chunk = chunks.recv().await.transpose()?;
            let done = chunk.is_none();
            if let Some(chunk) = chunk {
                total += chunk.len() as u64;
                buf.extend_from_slice(&chunk);
            }
            if done && upload.is_none() {
                // Small enough for one request.
                let body = buf.split().freeze();
                send_retried(egress, target, &what, || {
                    let mut call = Call::new(Method::PUT, bucket, Some(key));
                    call.headers
                        .push(("content-type".into(), content_type.to_owned()));
                    if target.profile.provider == Provider::AzureBlob {
                        call.headers
                            .push(("x-ms-blob-type".into(), "BlockBlob".into()));
                    }
                    call.body = body.to_vec();
                    call
                })
                .await?;
                return Ok(());
            }
            while buf.len() >= PART_BYTES || (done && !buf.is_empty()) {
                let take = buf.len().min(PART_BYTES);
                let part = buf.split_to(take).freeze();
                if upload.is_none() {
                    upload = Some(start(egress, target, bucket, key, content_type, &what).await?);
                }
                if let Some(u) = upload.as_mut() {
                    put_part(egress, target, bucket, key, &what, u, part).await?;
                }
            }
            if done {
                break;
            }
        }
        if let Some(u) = &upload {
            complete(egress, target, bucket, key, content_type, &what, u).await?;
        }
        Ok(())
    }
    .await;
    // Stop taking the archive now, so it isn't held up for this one (other
    // destinations go on).
    drop(chunks);
    if let Err(e) = result {
        if let Some(Upload::S3 { id, .. }) = &upload {
            let mut call = Call::new(Method::DELETE, bucket, Some(key));
            call.query.push(("uploadId".into(), id.to_owned()));
            let _ = send(egress, target, call).await;
        }
        return Err(e);
    }
    Ok(total)
}

async fn start(
    egress: &Egress,
    target: &Target,
    bucket: &str,
    key: &str,
    content_type: &str,
    what: &str,
) -> Result<Upload, String> {
    match target.profile.provider {
        Provider::S3 => {
            let response = send_retried(egress, target, what, || {
                let mut call = Call::new(Method::POST, bucket, Some(key));
                call.query.push(("uploads".into(), String::new()));
                call.headers
                    .push(("content-type".into(), content_type.to_owned()));
                call
            })
            .await?;
            let text = response.text().await.map_err(|e| e.to_string())?;
            let id = between(&text, "<UploadId>", "</UploadId>")
                .ok_or("the service didn't start the upload")?;
            Ok(Upload::S3 {
                id: id.to_owned(),
                parts: Vec::new(),
            })
        }
        Provider::AzureBlob => Ok(Upload::Azure { blocks: Vec::new() }),
    }
}

async fn put_part(
    egress: &Egress,
    target: &Target,
    bucket: &str,
    key: &str,
    what: &str,
    upload: &mut Upload,
    part: Bytes,
) -> Result<(), String> {
    match upload {
        Upload::S3 { id, parts } => {
            let number = parts.len() + 1;
            if number > 10_000 {
                return Err("the backup is larger than 10,000 parts".into());
            }
            let response = send_retried(egress, target, what, || {
                let mut call = Call::new(Method::PUT, bucket, Some(key));
                call.query.push(("partNumber".into(), number.to_string()));
                call.query.push(("uploadId".into(), id.to_owned()));
                call.body = part.to_vec();
                call
            })
            .await?;
            let etag = response
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .ok_or("the service gave a part no ETag")?
                .to_owned();
            parts.push(etag);
        }
        Upload::Azure { blocks } => {
            if blocks.len() >= 50_000 {
                return Err("the backup is larger than 50,000 blocks".into());
            }
            let block = STANDARD.encode(format!("huxley-{:08}", blocks.len() + 1));
            let id = block.as_str();
            send_retried(egress, target, what, || {
                let mut call = Call::new(Method::PUT, bucket, Some(key));
                call.query.push(("comp".into(), "block".into()));
                call.query.push(("blockid".into(), id.to_owned()));
                call.body = part.to_vec();
                call
            })
            .await?;
            blocks.push(block);
        }
    }
    Ok(())
}

async fn complete(
    egress: &Egress,
    target: &Target,
    bucket: &str,
    key: &str,
    content_type: &str,
    what: &str,
    upload: &Upload,
) -> Result<(), String> {
    match upload {
        Upload::S3 { id, parts } => {
            let mut body = String::from("<CompleteMultipartUpload>");
            for (i, etag) in parts.iter().enumerate() {
                let _ = write!(
                    body,
                    "<Part><PartNumber>{}</PartNumber><ETag>{}</ETag></Part>",
                    i + 1,
                    escape(etag)
                );
            }
            body.push_str("</CompleteMultipartUpload>");
            let response = send_retried(egress, target, what, || {
                let mut call = Call::new(Method::POST, bucket, Some(key));
                call.query.push(("uploadId".into(), id.to_owned()));
                call.headers
                    .push(("content-type".into(), "application/xml".into()));
                call.body = body.clone().into_bytes();
                call
            })
            .await?;
            // S3 can answer 200 with an error in the body.
            let text = response.text().await.map_err(|e| e.to_string())?;
            if text.contains("<Error>") {
                return Err(format!(
                    "completing the upload: {}",
                    between(&text, "<Message>", "</Message>").unwrap_or("failed")
                ));
            }
        }
        Upload::Azure { blocks } => {
            let mut body = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><BlockList>");
            for b in blocks {
                let _ = write!(body, "<Latest>{b}</Latest>");
            }
            body.push_str("</BlockList>");
            send_retried(egress, target, what, || {
                let mut call = Call::new(Method::PUT, bucket, Some(key));
                call.query.push(("comp".into(), "blocklist".into()));
                call.headers
                    .push(("content-type".into(), "application/xml".into()));
                call.headers
                    .push(("x-ms-blob-content-type".into(), content_type.to_owned()));
                call.body = body.clone().into_bytes();
                call
            })
            .await?;
        }
    }
    Ok(())
}

/// Sends everything `rx` gives on to each of `outs` (sc-328: one backup,
/// several destinations), until `rx` ends or every one of `outs` has
/// stopped; one that stops (its upload failed) doesn't stop the others.
/// Returns how many were still taking it at the end.
pub async fn tee(
    mut rx: mpsc::Receiver<Result<Bytes, String>>,
    outs: Vec<mpsc::Sender<Result<Bytes, String>>>,
) -> usize {
    let mut outs: Vec<Option<mpsc::Sender<Result<Bytes, String>>>> =
        outs.into_iter().map(Some).collect();
    while let Some(item) = rx.recv().await {
        for out in &mut outs {
            if let Some(tx) = out
                && tx.send(item.clone()).await.is_err()
            {
                *out = None;
            }
        }
        if outs.iter().all(Option::is_none) {
            return 0;
        }
    }
    outs.iter().filter(|o| o.is_some()).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_stopped_destination_doesnt_stop_the_others() {
        let (tx, rx) = mpsc::channel(1);
        let (a_tx, mut a_rx) = mpsc::channel(1);
        let (b_tx, b_rx) = mpsc::channel(1);
        let teeing = tokio::spawn(tee(rx, vec![a_tx, b_tx]));
        // B stops at once, as a failed upload does.
        drop(b_rx);
        let feeding = tokio::spawn(async move {
            for i in 0..5u8 {
                tx.send(Ok(Bytes::from(vec![i]))).await.unwrap();
            }
        });
        let mut got = Vec::new();
        while let Some(chunk) = a_rx.recv().await {
            got.extend_from_slice(&chunk.unwrap());
        }
        feeding.await.unwrap();
        assert_eq!(got, [0, 1, 2, 3, 4]);
        assert_eq!(teeing.await.unwrap(), 1);

        // When all stop, so does the tee, and the writer hears it.
        let (tx, rx) = mpsc::channel(1);
        let (a_tx, a_rx) = mpsc::channel(1);
        drop(a_rx);
        let teeing = tokio::spawn(tee(rx, vec![a_tx]));
        tx.send(Ok(Bytes::from_static(b"x"))).await.unwrap();
        assert_eq!(teeing.await.unwrap(), 0);
        assert!(tx.send(Ok(Bytes::new())).await.is_err());
    }

    #[test]
    fn upload_ids_are_read() {
        let xml = "<InitiateMultipartUploadResult><Bucket>b</Bucket><Key>k</Key>\
                   <UploadId>abc-123</UploadId></InitiateMultipartUploadResult>";
        assert_eq!(between(xml, "<UploadId>", "</UploadId>"), Some("abc-123"));
        assert_eq!(between("<x/>", "<UploadId>", "</UploadId>"), None);
        assert_eq!(escape("\"e<t>&\""), "&quot;e&lt;t&gt;&amp;&quot;");
    }
}
