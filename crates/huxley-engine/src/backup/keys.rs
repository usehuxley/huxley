//! Include Encryption Keys (sc-328, ADR-145 amended): a backup can carry
//! every data key (ADR-018), unwrapped, so it restores on an instance with
//! another key-encryption key, or none of the old one's (a lost KEK, a
//! move to another key service).
//!
//! The keys are an entry of their own, `keys.age`, encrypted a second time
//! to the owners' public keys only: not to the test-restore key, so a test
//! restore (or anyone holding only the database and the KEK) can't read
//! them. Restoring with one of the owners' private keys re-wraps each data
//! key with the restoring instance's active KEK, in the restore's own
//! transaction.
//!
//! Off by default: whoever holds one of the backups' private keys can read
//! every secret in them with it, with no KEK needed.

use std::io::{Read as _, Write as _};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use huxley_crypto::{Crypto, ExportedKey};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{Identities, archive};

/// The entry's path in the archive.
pub const ENTRY: &str = "keys.age";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_field_names)] // `key` is what it holds
struct Key {
    id: Uuid,
    org_id: Uuid,
    /// The key, base64.
    key: String,
}

#[derive(Serialize, Deserialize)]
struct Keys {
    keys: Vec<Key>,
}

/// Every data key `conn` sees, unwrapped and encrypted to `recipients`.
/// A backup reads them in its own snapshot (`dump::export`).
pub async fn seal(
    crypto: &Crypto,
    conn: &mut PgConnection,
    recipients: &[String],
) -> Result<Vec<u8>, String> {
    let exported = crypto
        .export_keys(conn)
        .await
        .map_err(|e| format!("reading the data keys: {e}"))?;
    let plain = Zeroizing::new(
        serde_json::to_vec(&Keys {
            keys: exported
                .iter()
                .map(|k| Key {
                    id: k.id,
                    org_id: k.org_id,
                    key: STANDARD.encode(&*k.key),
                })
                .collect(),
        })
        .map_err(|e| e.to_string())?,
    );
    let parsed = recipients
        .iter()
        .map(|k| archive::recipient(k))
        .collect::<Result<Vec<_>, _>>()?;
    let encryptor =
        age::Encryptor::with_recipients(parsed.iter().map(|r| r.as_ref() as &dyn age::Recipient))
            .map_err(|e| format!("encrypting the keys: {e}"))?;
    let mut out = Vec::new();
    let mut writer = encryptor.wrap_output(&mut out).map_err(|e| e.to_string())?;
    writer.write_all(&plain).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// The data keys in a backup's `keys.age`, decrypted with `identities`.
pub fn open(sealed: &[u8], identities: &Identities) -> Result<Vec<ExportedKey>, String> {
    let decryptor = age::Decryptor::new(sealed).map_err(|e| format!("the backup's keys: {e}"))?;
    let mut reader = decryptor
        .decrypt(identities.iter().map(|i| i.as_ref() as &dyn age::Identity))
        .map_err(|_| {
            "the backup's encryption keys open only with one of the owners' private keys, \
             not this one"
                .to_owned()
        })?;
    let mut plain = Zeroizing::new(Vec::new());
    reader
        .read_to_end(&mut plain)
        .map_err(|e| format!("the backup's keys: {e}"))?;
    let keys: Keys =
        serde_json::from_slice(&plain).map_err(|e| format!("the backup's keys: {e}"))?;
    keys.keys
        .into_iter()
        .map(|k| {
            Ok(ExportedKey {
                id: k.id,
                org_id: k.org_id,
                key: Zeroizing::new(
                    STANDARD
                        .decode(k.key.as_bytes())
                        .map_err(|e| format!("the backup's keys: {e}"))?,
                ),
            })
        })
        .collect()
}
