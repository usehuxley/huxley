//! Checking for new Huxley releases (ADR-126).
//!
//! The scheduler asks `updates.url` (GitHub's latest-release endpoint by
//! default) a minute after it starts and then daily; an administrator can
//! also check from Settings → Updates. The request carries a User-Agent with
//! the running version and nothing else. What it finds, or why it failed, is
//! kept in the single `update_check` row. When a release is newer than the
//! running version, every active owner is notified, once per version: the
//! row records the version they were told about, and only the scheduler that
//! changes it sends the notifications.
//!
//! With `updates.check = false` (air-gapped installs) nothing is fetched.

use std::time::Duration;

use huxley_db::{OrgScope, begin_scoped};
use huxley_notify::{Notice, kinds};
use semver::Version;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use utoipa::ToSchema;
use uuid::Uuid;

/// The running version.
pub const RUNNING: &str = env!("CARGO_PKG_VERSION");

/// Where releases are looked up by default.
pub const DEFAULT_URL: &str = "https://api.github.com/repos/usehuxley/huxley/releases/latest";

/// The largest answer read.
const MAX_BODY: usize = 1024 * 1024;
/// The first check, after the scheduler starts.
const FIRST_CHECK: Duration = Duration::from_secs(60);
/// Between checks.
const EVERY: Duration = Duration::from_hours(24);

/// `[updates]` in the server's configuration.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UpdatesConfig {
    /// Check for new releases. Off: Huxley never calls out.
    pub check: bool,
    /// A GitHub-style latest-release endpoint.
    pub url: String,
}

impl Default for UpdatesConfig {
    fn default() -> Self {
        Self {
            check: true,
            url: DEFAULT_URL.to_owned(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    Scope(#[from] huxley_db::DbError),
    #[error(transparent)]
    Notify(#[from] huxley_notify::NotifyError),
}

pub type UpdateResult<T> = Result<T, UpdateError>;

/// A published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Without a leading `v`.
    pub version: String,
    pub url: Option<String>,
    pub name: Option<String>,
    pub published_at: Option<OffsetDateTime>,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// Reads a GitHub release. Drafts and prereleases aren't releases (`None`).
pub fn parse_release(body: &[u8]) -> Result<Option<Release>, String> {
    let r: GitHubRelease =
        serde_json::from_slice(body).map_err(|e| format!("the answer isn't a release: {e}"))?;
    if r.draft || r.prerelease {
        return Ok(None);
    }
    let tag = r.tag_name.trim();
    let version = tag.strip_prefix('v').unwrap_or(tag);
    if Version::parse(version).is_err() {
        return Err(format!("the release tag `{tag}` isn't a version"));
    }
    Ok(Some(Release {
        version: version.to_owned(),
        url: r.html_url.filter(|u| !u.is_empty()),
        name: r.name.filter(|n| !n.trim().is_empty()),
        published_at: r.published_at.and_then(|p| {
            OffsetDateTime::parse(&p, &time::format_description::well_known::Rfc3339).ok()
        }),
    }))
}

/// Whether `latest` is a newer version than `running`. Never when either
/// isn't a version.
pub fn is_newer(running: &str, latest: &str) -> bool {
    match (Version::parse(running), Version::parse(latest)) {
        (Ok(running), Ok(latest)) => latest > running,
        _ => false,
    }
}

/// Looks releases up.
#[derive(Debug, Clone)]
pub struct Checker {
    enabled: bool,
    url: String,
    running: String,
    client: reqwest::Client,
}

impl Checker {
    pub fn new(config: &UpdatesConfig) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::limited(3))
            .user_agent(concat!("huxley/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("the HTTP client for update checks builds");
        Self {
            enabled: config.check,
            url: config.url.clone(),
            running: RUNNING.to_owned(),
            client,
        }
    }

    /// A checker that never calls out.
    pub fn off() -> Self {
        Self::new(&UpdatesConfig {
            check: false,
            ..UpdatesConfig::default()
        })
    }

    /// Compares with `version` instead of the running one (tests).
    #[must_use]
    pub fn with_running(mut self, version: &str) -> Self {
        version.clone_into(&mut self.running);
        self
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn running(&self) -> &str {
        &self.running
    }

    /// The latest release, or `None` when there's none yet (404).
    pub async fn fetch(&self) -> Result<Option<Release>, String> {
        let host = host(&self.url);
        let response = self
            .client
            .get(&self.url)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .send()
            .await
            .map_err(|e| format!("couldn't reach {host}: {}", e.without_url()))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(format!("{host} answered {status}"));
        }
        if response
            .content_length()
            .is_some_and(|n| n > MAX_BODY as u64)
        {
            return Err(format!("{host}'s answer is too large"));
        }
        let body = response
            .bytes()
            .await
            .map_err(|e| format!("reading {host}'s answer failed: {}", e.without_url()))?;
        if body.len() > MAX_BODY {
            return Err(format!("{host}'s answer is too large"));
        }
        parse_release(&body)
    }
}

fn host(url: &str) -> String {
    url.split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split(['/', '?'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// What the last check found.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    /// Whether checks are on (`updates.check`).
    pub enabled: bool,
    /// The running version.
    pub current: String,
    /// The latest release's version, if the last successful check found one.
    pub latest: Option<String>,
    /// Whether `latest` is newer than `current`.
    pub newer: bool,
    pub release_url: Option<String>,
    pub release_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub published_at: Option<OffsetDateTime>,
    /// When it last checked, successfully or not.
    #[serde(with = "time::serde::rfc3339::option")]
    pub checked_at: Option<OffsetDateTime>,
    /// Why the last check failed; empty after one that worked.
    pub last_error: Option<String>,
}

type Row = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<OffsetDateTime>,
    Option<OffsetDateTime>,
    Option<String>,
);

/// What the last check found. Run in system scope.
pub async fn status(conn: &mut PgConnection, checker: &Checker) -> UpdateResult<UpdateStatus> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT latest_version, release_url, release_name, published_at, checked_at, last_error \
           FROM update_check WHERE id",
    )
    .fetch_optional(conn)
    .await?;
    let (latest, release_url, release_name, published_at, checked_at, last_error) =
        row.unwrap_or_default();
    Ok(UpdateStatus {
        enabled: checker.enabled,
        current: checker.running.clone(),
        newer: latest
            .as_deref()
            .is_some_and(|l| is_newer(&checker.running, l)),
        latest,
        release_url,
        release_name,
        published_at,
        checked_at,
        last_error,
    })
}

/// Checks now: fetches the latest release, keeps what was found (or the
/// error), and tells the owners about a newer version they haven't been
/// told about. Does nothing when checks are off.
pub async fn check(pool: &PgPool, checker: &Checker) -> UpdateResult<UpdateStatus> {
    let found = if checker.enabled {
        Some(checker.fetch().await)
    } else {
        None
    };
    let mut tx = begin_scoped(pool, &OrgScope::System).await?;
    if let Some(found) = found {
        record(&mut tx, checker, found).await?;
    }
    let status = status(&mut tx, checker).await?;
    tx.commit().await?;
    Ok(status)
}

async fn record(
    conn: &mut PgConnection,
    checker: &Checker,
    found: Result<Option<Release>, String>,
) -> UpdateResult<()> {
    sqlx::query("INSERT INTO update_check (id) VALUES (true) ON CONFLICT DO NOTHING")
        .execute(&mut *conn)
        .await?;
    let release = match found {
        Ok(release) => release,
        Err(error) => {
            tracing::warn!(%error, "checking for a new Huxley release failed");
            sqlx::query("UPDATE update_check SET checked_at = now(), last_error = $1 WHERE id")
                .bind(&error)
                .execute(&mut *conn)
                .await?;
            return Ok(());
        }
    };
    sqlx::query(
        "UPDATE update_check SET latest_version = $1, release_url = $2, release_name = $3, \
                published_at = $4, checked_at = now(), last_error = NULL WHERE id",
    )
    .bind(release.as_ref().map(|r| &r.version))
    .bind(release.as_ref().and_then(|r| r.url.as_ref()))
    .bind(release.as_ref().and_then(|r| r.name.as_ref()))
    .bind(release.as_ref().and_then(|r| r.published_at))
    .execute(&mut *conn)
    .await?;
    let Some(release) = release.filter(|r| is_newer(&checker.running, &r.version)) else {
        return Ok(());
    };
    // Whoever changes notified_version tells the owners; another scheduler
    // checking at the same moment waits for this row and then finds it set.
    let claimed: Option<(bool,)> = sqlx::query_as(
        "UPDATE update_check SET notified_version = $1 \
          WHERE id AND notified_version IS DISTINCT FROM $1 RETURNING id",
    )
    .bind(&release.version)
    .fetch_optional(&mut *conn)
    .await?;
    if claimed.is_none() {
        return Ok(());
    }
    tracing::info!(version = %release.version, running = %checker.running, "a new Huxley release is available");
    // For workflows (sc-333), once per release, as the owners are told.
    huxley_db::outbox::emit(
        &mut *conn,
        huxley_db::outbox::DomainEvent {
            event_type: "system.update_available",
            org_id: None,
            subject_type: "update_check",
            subject_id: uuid::Uuid::nil(),
            payload: serde_json::json!({
                "version": &release.version, "running": &checker.running,
                "name": release.name, "url": release.url, "link": "/settings/updates",
            }),
        },
    )
    .await?;
    let title = format!("Huxley {} is available", release.version);
    let body = format!(
        "You're running {}. See what's new and how to update.",
        checker.running
    );
    for user_id in owners(conn).await? {
        huxley_notify::notify(
            conn,
            Notice {
                user_id,
                kind: kinds::UPDATE_AVAILABLE,
                title: &title,
                body: &body,
                link: Some("/settings/updates"),
            },
        )
        .await?;
    }
    Ok(())
}

/// Active owners of the instance: Owner at the root, directly or through a
/// team.
async fn owners(conn: &mut PgConnection) -> UpdateResult<Vec<Uuid>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT DISTINCT u.id FROM role_assignments a \
           JOIN roles r ON r.id = a.role_id AND r.key = 'owner' \
           JOIN organizations o ON o.id = a.org_id AND o.parent_id IS NULL \
           LEFT JOIN team_members tm ON tm.team_id = a.team_id \
           JOIN users u ON u.id = coalesce(a.user_id, tm.user_id) \
          WHERE u.status = 'active' \
          ORDER BY u.id",
    )
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// Checks a minute after the scheduler starts, then daily, until shutdown.
pub async fn run_checker(pool: PgPool, checker: Checker, shutdown: CancellationToken) {
    if !checker.enabled {
        tracing::info!("update checks are off (updates.check = false)");
        // The server stops when any of its tasks ends: wait for shutdown.
        shutdown.cancelled().await;
        return;
    }
    let mut wait = FIRST_CHECK;
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(wait) => {}
        }
        if let Err(e) = check(&pool, &checker).await {
            tracing::error!(error = %e, "recording the update check failed");
        }
        wait = EVERY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_semver() {
        assert!(is_newer("1.1.0", "1.2.0"));
        assert!(is_newer("1.9.0", "1.10.0"), "not as strings");
        assert!(is_newer("1.0.0-rc.1", "1.0.0"));
        assert!(!is_newer("1.2.0", "1.2.0"));
        assert!(!is_newer("1.2.0", "1.1.9"));
        assert!(!is_newer("dev", "9.9.9"), "an unknown running version");
        assert!(!is_newer("1.0.0", "latest"));
    }

    #[test]
    fn releases_are_read_from_github_answers() {
        let body = br#"{"tag_name":"v1.2.0","html_url":"https://github.com/usehuxley/huxley/releases/tag/v1.2.0",
            "name":"Huxley 1.2","published_at":"2027-01-05T10:00:00Z","draft":false,"prerelease":false,"assets":[]}"#;
        let r = parse_release(body).unwrap().unwrap();
        assert_eq!(r.version, "1.2.0");
        assert_eq!(r.name.as_deref(), Some("Huxley 1.2"));
        assert_eq!(
            r.url.as_deref(),
            Some("https://github.com/usehuxley/huxley/releases/tag/v1.2.0")
        );
        assert_eq!(r.published_at.unwrap().year(), 2027);

        let bare = br#"{"tag_name":"2.0.0","name":null,"published_at":null}"#;
        let r = parse_release(bare).unwrap().unwrap();
        assert_eq!(r.version, "2.0.0");
        assert!(r.name.is_none() && r.published_at.is_none() && r.url.is_none());

        assert_eq!(
            parse_release(br#"{"tag_name":"v3.0.0","prerelease":true}"#).unwrap(),
            None
        );
        assert_eq!(
            parse_release(br#"{"tag_name":"v3.0.0","draft":true}"#).unwrap(),
            None
        );
        assert!(parse_release(br#"{"tag_name":"nightly"}"#).is_err());
        assert!(parse_release(b"<html>").is_err());
    }

    #[test]
    fn hosts_are_named_in_errors() {
        assert_eq!(host(DEFAULT_URL), "api.github.com");
        assert_eq!(host("http://127.0.0.1:9/x?y"), "127.0.0.1:9");
    }

    #[test]
    fn checks_are_on_by_default() {
        let c = UpdatesConfig::default();
        assert!(c.check);
        assert_eq!(c.url, DEFAULT_URL);
        assert!(!Checker::off().enabled());
    }
}
