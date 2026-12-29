//! Where a restore reads a backup from: a bucket URL (`s3://bucket/key`,
//! `az://container/key`) with the provider's settings, as object storage
//! takes them (ADR-145: `huxley backup restore`; sc-328: the setup
//! wizard's Restore From Backup).

use std::collections::BTreeMap;

use futures_util::StreamExt as _;
use secrecy::SecretString;

use super::{Source, archive, incremental};

/// Where an earlier backup `name` is: next to `source` (a URL or a path).
/// None for standard input, or a name that isn't a backup's.
pub fn beside(source: &str, name: &str) -> Option<String> {
    if source == "-" || incremental::parse_name(name).is_none() || name.contains('/') {
        return None;
    }
    if source.contains("://") {
        let (folder, _) = source.rsplit_once('/')?;
        return Some(format!("{folder}/{name}"));
    }
    let path = std::path::Path::new(source);
    Some(
        path.parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join(name)
            .to_string_lossy()
            .into_owned(),
    )
}

/// Opens the backup at `url` (a bucket URL) for reading as it downloads,
/// with `options` (`aws_access_key_id`, `azure_storage_account_name`, …;
/// the provider's environment variables fill in the rest). Returns its
/// size too.
pub async fn open_url(
    url: &str,
    options: BTreeMap<String, SecretString>,
) -> Result<(u64, Source), String> {
    if !url.contains("://") || url.starts_with("file:") {
        return Err(format!("{url} isn't a bucket URL, such as s3://bucket/key"));
    }
    let (folder, name) = url
        .rsplit_once('/')
        .filter(|(f, n)| !n.is_empty() && !f.ends_with('/'))
        .ok_or_else(|| format!("{url} doesn't name a file"))?;
    let store = huxley_storage::Storage::from_config(&huxley_storage::StorageConfig {
        url: format!("{folder}/"),
        options,
        ..huxley_storage::StorageConfig::default()
    })
    .map_err(|e| format!("{url}: {e}"))?;
    let (size, mut stream) = store
        .get_stream(name)
        .await
        .map_err(|e| format!("couldn't read {url}: {e}"))?;
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    tokio::spawn(async move {
        while let Some(chunk) = stream.next().await {
            let item = chunk.map_err(|e| e.to_string());
            let stop = item.is_err();
            if tx.send(item).await.is_err() || stop {
                return;
            }
        }
    });
    Ok((size, Box::new(archive::ChannelReader::new(rx))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_bucket_urls_open() {
        for url in ["/etc/passwd", "file:///etc/passwd", "s3://bucket/"] {
            let err = open_url(url, BTreeMap::new()).await.err().unwrap();
            assert!(err.contains(url), "{err}");
        }
    }
}
