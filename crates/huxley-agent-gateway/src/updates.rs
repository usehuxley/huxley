//! Serving agent updates (design §6.10.6). The release repository (TUF:
//! `N.root.json`, `timestamp.json`, `snapshot.json`, `targets.json`,
//! `targets/<file>`) is a directory the gateway reads; the operator keeps
//! it in step with the releases. Devices verify every signature
//! themselves: the gateway only decides **which** release a device should
//! move to, by its provider's rollout settings:
//!
//! - a pinned version, if any (never a downgrade);
//! - canary devices (a stable share by device ID) get a new version first;
//! - everyone else waits `delay_hours` after it first appears, and until a
//!   device of the provider reports running it;
//! - paused: nobody moves.

use std::path::{Path, PathBuf};

use huxley_agent_crypto::Signed;
use huxley_agent_proto::update::{Targets, parse_version};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::registry::{DeviceIdentity, RegistryError, RegistryResult};

/// The largest piece of a file per call (gRPC messages are capped at 1 MiB).
pub const CHUNK_BYTES: u64 = 512 * 1024;

/// A provider's rollout settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentUpdateSettings)]
pub struct Settings {
    pub pinned_version: Option<String>,
    pub canary_percent: i32,
    pub delay_hours: i32,
    pub paused: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pinned_version: None,
            canary_percent: 10,
            delay_hours: 24,
            paused: false,
        }
    }
}

pub async fn settings(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<Settings> {
    Ok(sqlx::query_as(
        "SELECT pinned_version, canary_percent, delay_hours, paused FROM agent_update_settings WHERE org_id = $1",
    )
    .bind(org_id)
    .fetch_optional(conn)
    .await?
    .unwrap_or_default())
}

/// Saves a provider's settings (the server; the gateway can only read).
pub async fn set_settings(
    conn: &mut PgConnection,
    org_id: Uuid,
    s: &Settings,
) -> RegistryResult<Settings> {
    if let Some(v) = &s.pinned_version
        && parse_version(v).is_none()
    {
        return Err(RegistryError::Invalid("pin a version like 1.2.3".into()));
    }
    if !(0..=100).contains(&s.canary_percent) || !(0..=720).contains(&s.delay_hours) {
        return Err(RegistryError::Invalid(
            "canaries are 0 to 100 percent, the delay 0 to 720 hours".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO agent_update_settings (org_id, pinned_version, canary_percent, delay_hours, paused, updated_at) \
         VALUES ($1, $2, $3, $4, $5, now()) ON CONFLICT (org_id) DO UPDATE SET \
             pinned_version = EXCLUDED.pinned_version, canary_percent = EXCLUDED.canary_percent, \
             delay_hours = EXCLUDED.delay_hours, paused = EXCLUDED.paused, updated_at = now()",
    )
    .bind(org_id)
    .bind(&s.pinned_version)
    .bind(s.canary_percent)
    .bind(s.delay_hours)
    .bind(s.paused)
    .execute(&mut *conn)
    .await?;
    settings(conn, org_id).await
}

/// The repository's files.
#[derive(Debug, Clone)]
pub struct Repository {
    dir: PathBuf,
}

/// The metadata a device needs.
#[derive(Debug, Clone, Default)]
pub struct Metadata {
    pub roots: Vec<Vec<u8>>,
    pub timestamp: Vec<u8>,
    pub snapshot: Vec<u8>,
    pub targets_json: Vec<u8>,
    /// The targets, parsed (unverified: only to choose; devices verify).
    pub targets: Option<Targets>,
}

impl Repository {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The repository a provider's devices use: its own, when the provider
    /// signs its own releases (`providers/<provider id>/`, design
    /// §6.10.7.1), or this one. Devices pinned to the provider's own update
    /// root can verify only that one, and devices pinned to Huxley's root
    /// only this one.
    #[must_use]
    pub fn for_provider(&self, provider: Option<Uuid>) -> Self {
        provider
            .map(|id| self.dir.join("providers").join(id.to_string()))
            .filter(|dir| dir.is_dir())
            .map_or_else(|| self.clone(), Self::new)
    }

    /// Where its files are.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn read(&self, name: &str) -> std::io::Result<Vec<u8>> {
        std::fs::read(self.dir.join(name))
    }

    /// Roots newer than `known`, and the online metadata.
    pub fn metadata(&self, known: u64) -> std::io::Result<Metadata> {
        let mut roots = Vec::new();
        // `known` comes from the device: bounded, and never overflowing.
        let first = known.saturating_add(1);
        let last = first.saturating_add(huxley_agent_proto::update::MAX_ROOT_STEPS as u64 - 1);
        for version in first..=last {
            match self.read(&format!("{version}.root.json")) {
                Ok(bytes) => roots.push(bytes),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => return Err(e),
            }
        }
        let targets_json = self.read("targets.json")?;
        let targets = self.targets()?;
        Ok(Metadata {
            roots,
            timestamp: self.read("timestamp.json")?,
            snapshot: self.read("snapshot.json")?,
            targets_json,
            targets,
        })
    }

    /// The targets, parsed (unverified: only to choose and to find files).
    pub fn targets(&self) -> std::io::Result<Option<Targets>> {
        let bytes = self.read("targets.json")?;
        Ok(serde_json::from_slice::<Signed>(&bytes)
            .ok()
            .and_then(|s| s.unverified_payload().ok())
            .and_then(|b| serde_json::from_slice::<Targets>(&b).ok()))
    }

    /// A piece of a release file, if `name` is one of the targets.
    pub fn chunk(
        &self,
        targets: &Targets,
        name: &str,
        offset: u64,
    ) -> RegistryResult<(Vec<u8>, u64)> {
        let target = targets.targets.get(name).ok_or(RegistryError::NotFound)?;
        // A target name is a plain file name (the release tooling makes
        // sure); refuse anything else outright.
        if !huxley_agent_proto::update::plain_name(name) {
            return Err(RegistryError::NotFound);
        }
        let path: &Path = &self.dir.join("targets").join(name);
        let bytes = std::fs::read(path).map_err(|_| RegistryError::NotFound)?;
        let total = bytes.len() as u64;
        if total != target.length || offset > total {
            return Err(RegistryError::Invalid("no such piece".into()));
        }
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let end = usize::try_from((offset + CHUNK_BYTES).min(total)).unwrap_or(usize::MAX);
        Ok((bytes[start..end].to_vec(), total))
    }
}

/// Whether a device is one of its provider's canaries: a stable share by
/// device ID.
pub fn is_canary(device: Uuid, percent: i32) -> bool {
    let digest = huxley_agent_crypto::sha384(&[device.as_bytes()]);
    i32::from(u16::from_be_bytes([digest[0], digest[1]]) % 100) < percent
}

/// The release a device should move to, if any.
pub async fn choose(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
    platform: &str,
    current: &str,
    targets: &Targets,
) -> RegistryResult<Option<String>> {
    let Some(provider) = device.provider_org_id else {
        return Ok(None);
    };
    let s = settings(&mut *conn, provider).await?;
    if s.paused {
        return Ok(None);
    }
    let Some(current) = parse_version(current) else {
        return Ok(None);
    };
    let wanted = s.pinned_version.as_deref().and_then(parse_version);
    let candidate = targets
        .targets
        .iter()
        .filter(|(_, t)| t.platform == platform)
        .filter_map(|(n, t)| parse_version(&t.version).map(|v| (v, n, t)))
        // Never a downgrade; a pin is a ceiling.
        .filter(|(v, _, _)| *v > current && wanted.is_none_or(|w| *v <= w))
        .max_by(|a, b| a.0.cmp(&b.0));
    let Some((_, name, target)) = candidate else {
        return Ok(None);
    };
    // When the release first appeared, for the delay.
    sqlx::query(
        "INSERT INTO agent_update_releases (version, platform) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(&target.version)
    .bind(platform)
    .execute(&mut *conn)
    .await?;
    if is_canary(device.id, s.canary_percent) {
        return Ok(Some(name.clone()));
    }
    let first_seen: OffsetDateTime = sqlx::query_scalar(
        "SELECT first_seen_at FROM agent_update_releases WHERE version = $1 AND platform = $2",
    )
    .bind(&target.version)
    .bind(platform)
    .fetch_one(&mut *conn)
    .await?;
    if OffsetDateTime::now_utc() < first_seen + Duration::hours(i64::from(s.delay_hours)) {
        return Ok(None);
    }
    // And a device of the provider runs it already (unless there are no
    // canaries to go first).
    if s.canary_percent > 0 {
        let proven: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM agent_devices WHERE provider_org_id = $1 AND agent_version = $2)",
        )
        .bind(provider)
        .bind(&target.version)
        .fetch_one(&mut *conn)
        .await?;
        if !proven {
            return Ok(None);
        }
    }
    Ok(Some(name.clone()))
}
