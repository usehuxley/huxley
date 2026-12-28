//! Git sync (ADR-116): an organization's published items are committed to
//! a Git repository (GitHub, GitLab, Gitea, Forgejo, Bitbucket or Azure
//! DevOps), as files in the layout the CLI pulls.
//!
//! A shipper checks each enabled connection every few seconds. It compares
//! every item's newest version and path with what the connection last
//! wrote, and only when something differs does it read the repository and
//! commit, everything in one commit. It only touches files it wrote.

mod items;
mod remote;

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::time::Duration;

use huxley_core::RequestContext;
use huxley_crypto::Binding;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use utoipa::ToSchema;
use uuid::Uuid;

use self::items::{File, Item, Scope, Tracked, items, label, render, tracked};
pub use self::remote::blob_sha;
use self::remote::{Change, Commit, Remote};
use crate::{Engine, EngineError, EngineResult};

const TOKEN_PURPOSE: &str = "git_sync_token";
/// The branch pull request mode commits to.
pub const SYNC_BRANCH: &str = "huxley/sync";
/// The longest a failing connection waits before trying again.
const MAX_BACKOFF_SECS: i64 = 900;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = GitProvider)]
pub enum Provider {
    /// GitHub, or GitHub Enterprise Server.
    Github,
    /// GitLab.com, or a self-managed GitLab.
    Gitlab,
    /// Gitea (1.22 or later).
    Gitea,
    /// Forgejo (7 or later), Codeberg included.
    Forgejo,
    /// Bitbucket Cloud.
    Bitbucket,
    /// Azure DevOps Services, or Azure DevOps Server.
    AzureDevops,
}

impl Provider {
    const fn default_api_url(self) -> &'static str {
        match self {
            Self::Github => "https://api.github.com",
            Self::Gitlab => "https://gitlab.com",
            Self::Gitea => "https://gitea.com",
            Self::Forgejo => "https://codeberg.org",
            Self::Bitbucket => "https://api.bitbucket.org",
            Self::AzureDevops => "https://dev.azure.com",
        }
    }

    /// What its repositories are called, as `check` explains them.
    const fn repository_shape(self) -> &'static str {
        match self {
            Self::Gitlab => "the project's path, such as group/project",
            Self::Bitbucket => "workspace/repository, as in the repository's address",
            Self::AzureDevops => {
                "organization/project/repository (on Azure DevOps Server, collection/project/repository)"
            }
            Self::Github | Self::Gitea | Self::Forgejo => {
                "owner/name, as in the repository's address"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = GitSyncMode)]
pub enum SyncMode {
    /// Commit straight to the branch.
    Direct,
    /// Commit to `huxley/sync` and keep a pull (merge) request open into
    /// the branch.
    PullRequest,
}

/// An organization's connection, as it's shown: never its token.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct GitConnection {
    pub id: Uuid,
    pub org_id: Uuid,
    pub provider: Provider,
    pub api_url: String,
    pub repository: String,
    pub branch: String,
    /// Where in the repository the files go ('' for the top).
    pub folder: String,
    pub mode: SyncMode,
    /// Built-in (system) workflows are written too.
    pub include_system: bool,
    pub enabled: bool,
    /// Every item will be written again on the next pass.
    pub resync: bool,
    /// The open pull (merge) request, in pull request mode.
    pub change_url: Option<String>,
    pub last_commit_url: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_synced_at: Option<OffsetDateTime>,
    /// Failed passes in a row.
    pub failures: i32,
    pub last_error: Option<String>,
    /// Files Huxley keeps in the repository.
    pub files: i64,
}

/// A new connection, or changes to one.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = GitConnectionInput)]
pub struct ConnectionInput {
    pub provider: Provider,
    /// The API address: left out for GitHub.com or GitLab.com. GitHub
    /// Enterprise Server's ends in `/api/v3`.
    #[serde(default)]
    pub api_url: Option<String>,
    /// `owner/name` on GitHub; the project's full path on GitLab.
    pub repository: String,
    pub branch: String,
    #[serde(default)]
    pub folder: Option<String>,
    pub mode: SyncMode,
    #[serde(default)]
    pub include_system: bool,
    /// An access token that can write the repository's contents (and open
    /// pull requests, in that mode). Left out when changing a connection,
    /// the current one stays.
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

const fn yes() -> bool {
    true
}

/// A file a commit wrote, moved or removed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = GitSyncChange)]
pub struct LoggedChange {
    pub kind: String,
    pub key: String,
    pub path: String,
    /// added, changed, moved or removed.
    pub action: String,
    pub version: Option<i32>,
}

/// A commit made, or a pass that failed.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = GitSyncLogEntry)]
pub struct LogEntry {
    pub id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    #[schema(value_type = Vec<LoggedChange>)]
    pub changes: sqlx::types::Json<Vec<LoggedChange>>,
    pub commit_sha: Option<String>,
    pub commit_url: Option<String>,
    pub change_url: Option<String>,
    pub error: Option<String>,
}

macro_rules! select_connection {
    ($rest:literal) => {
        concat!(
            "SELECT c.id, c.org_id, c.provider, c.api_url, c.repository, c.branch, c.folder, \
                    c.mode, c.include_system, c.enabled, c.resync, c.change_url, c.last_commit_url, \
                    c.last_synced_at, c.failures, c.last_error, \
                    (SELECT count(*) FROM git_sync_files f WHERE f.connection_id = c.id) AS files \
               FROM git_connections c ",
            $rest
        )
    };
}

/// The organization's connection.
pub async fn get(conn: &mut PgConnection, org_id: Uuid) -> EngineResult<Option<GitConnection>> {
    Ok(sqlx::query_as(select_connection!("WHERE c.org_id = $1"))
        .bind(org_id)
        .fetch_optional(conn)
        .await?)
}

/// The connection's latest commits and failures, newest first.
pub async fn log(conn: &mut PgConnection, org_id: Uuid, limit: i64) -> EngineResult<Vec<LogEntry>> {
    Ok(sqlx::query_as(
        "SELECT l.id, l.at, l.changes, l.commit_sha, l.commit_url, l.change_url, l.error \
           FROM git_sync_log l JOIN git_connections c ON c.id = l.connection_id \
          WHERE c.org_id = $1 ORDER BY l.at DESC LIMIT $2",
    )
    .bind(org_id)
    .bind(limit)
    .fetch_all(conn)
    .await?)
}

fn invalid(field: &str, what: &str) -> EngineError {
    EngineError::Invalid(format!("{field}: {what}"))
}

fn segment_ok(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The settings, tidied: (API URL, repository, branch, folder).
fn check(input: &ConnectionInput) -> EngineResult<(String, String, String, String)> {
    let api_url = input
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .unwrap_or(input.provider.default_api_url())
        .trim_end_matches('/')
        .to_owned();
    let url = reqwest::Url::parse(&api_url).map_err(|_| invalid("apiUrl", "an https URL"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(invalid("apiUrl", "an https URL"));
    }
    let repository = input.repository.trim().trim_matches('/').to_owned();
    let parts: Vec<&str> = repository.split('/').collect();
    let shaped = match input.provider {
        Provider::Gitlab => parts.len() >= 2,
        Provider::AzureDevops => parts.len() == 3,
        Provider::Github | Provider::Gitea | Provider::Forgejo | Provider::Bitbucket => {
            parts.len() == 2
        }
    };
    // Azure DevOps projects may have spaces in their names.
    let named = |p: &&str| {
        segment_ok(p)
            || (input.provider == Provider::AzureDevops
                && !p.trim().is_empty()
                && p.chars()
                    .all(|c| c == ' ' || !c.is_control() && !"\\?#%&*:<>|\"".contains(c)))
    };
    if !shaped || !parts.iter().all(named) || repository.len() > 300 {
        return Err(invalid("repository", input.provider.repository_shape()));
    }
    let branch = input.branch.trim().to_owned();
    if branch.is_empty()
        || branch.len() > 200
        || branch.starts_with('/')
        || branch.ends_with('/')
        || branch.contains("..")
        || branch
            .chars()
            .any(|c| c.is_whitespace() || "~^:?*[\\".contains(c))
    {
        return Err(invalid("branch", "a branch name, such as main"));
    }
    if input.mode == SyncMode::PullRequest && branch == SYNC_BRANCH {
        return Err(invalid(
            "branch",
            "the branch pull requests go into, not huxley/sync itself",
        ));
    }
    let folder = input
        .folder
        .as_deref()
        .unwrap_or_default()
        .trim()
        .trim_matches('/')
        .to_owned();
    if !folder.is_empty() && (folder.len() > 200 || !folder.split('/').all(segment_ok)) {
        return Err(invalid(
            "folder",
            "a folder in the repository, such as huxley or ops/huxley",
        ));
    }
    Ok((api_url, repository, branch, folder))
}

impl Engine {
    async fn seal_token(&self, org_id: Uuid, id: Uuid, token: &str) -> EngineResult<Vec<u8>> {
        Ok(self
            .crypto
            .encrypt(
                org_id,
                Binding {
                    purpose: TOKEN_PURPOSE,
                    record: id,
                },
                token.as_bytes(),
            )
            .await?)
    }

    async fn open_token(&self, id: Uuid, sealed: &[u8]) -> EngineResult<String> {
        let plain = self
            .crypto
            .decrypt(
                Binding {
                    purpose: TOKEN_PURPOSE,
                    record: id,
                },
                sealed,
            )
            .await?;
        Ok(String::from_utf8_lossy(&plain).into_owned())
    }

    /// Connects the organization to a repository, or changes its
    /// connection. Pointing it somewhere else forgets what it wrote, and
    /// every item is written again.
    pub async fn save_git_connection(
        &self,
        ctx: &RequestContext,
        org_id: Uuid,
        input: &ConnectionInput,
    ) -> EngineResult<GitConnection> {
        let (api_url, repository, branch, folder) = check(input)?;
        let token = input
            .token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty());
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let existing: Option<(Uuid, Provider, String, String, String, String)> = sqlx::query_as(
            "SELECT id, provider, api_url, repository, branch, folder FROM git_connections \
              WHERE org_id = $1 FOR UPDATE",
        )
        .bind(org_id)
        .fetch_optional(&mut *tx)
        .await?;
        let id = existing.as_ref().map_or_else(huxley_core::new_id, |e| e.0);
        let sealed = match token {
            Some(t) => Some(self.seal_token(org_id, id, t).await?),
            None if existing.is_none() => {
                return Err(invalid("token", "an access token for the repository"));
            }
            None => None,
        };
        let moved = existing.as_ref().is_some_and(|(_, p, u, r, b, f)| {
            (*p, u.as_str(), r.as_str(), b.as_str(), f.as_str())
                != (input.provider, &api_url, &repository, &branch, &folder)
        });
        if existing.is_some() {
            if moved {
                sqlx::query("DELETE FROM git_sync_files WHERE connection_id = $1")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query(
                "UPDATE git_connections SET provider = $2, api_url = $3, repository = $4, branch = $5, \
                        folder = $6, mode = $7, include_system = $8, \
                        token_sealed = COALESCE($9, token_sealed), enabled = $10, \
                        resync = resync OR $11, change_url = CASE WHEN $11 THEN NULL ELSE change_url END, \
                        failures = 0, last_error = NULL, next_attempt_at = now(), updated_at = now() \
                  WHERE id = $1",
            )
            .bind(id)
            .bind(input.provider)
            .bind(&api_url)
            .bind(&repository)
            .bind(&branch)
            .bind(&folder)
            .bind(input.mode)
            .bind(input.include_system)
            .bind(sealed)
            .bind(input.enabled)
            .bind(moved)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(
                "INSERT INTO git_connections (id, org_id, provider, api_url, repository, branch, folder, \
                        mode, include_system, token_sealed, enabled, created_by) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
            )
            .bind(id)
            .bind(org_id)
            .bind(input.provider)
            .bind(&api_url)
            .bind(&repository)
            .bind(&branch)
            .bind(&folder)
            .bind(input.mode)
            .bind(input.include_system)
            .bind(sealed)
            .bind(input.enabled)
            .bind(ctx.actor.id())
            .execute(&mut *tx)
            .await?;
        }
        audit::record(
            &mut tx,
            ctx,
            AuditRecord::new(if existing.is_some() {
                "git_sync.changed"
            } else {
                "git_sync.connected"
            })
            .org(org_id)
            .target("git_connection", id)
            .details(json!({
                "provider": input.provider, "apiUrl": api_url, "repository": repository,
                "branch": branch, "folder": folder, "mode": input.mode,
                "includeSystem": input.include_system, "enabled": input.enabled,
                "tokenChanged": token.is_some(),
            })),
        )
        .await?;
        let saved = get(&mut tx, org_id).await?.expect("just saved");
        tx.commit().await?;
        Ok(saved)
    }

    /// Disconnects the organization. The repository keeps its files.
    pub async fn delete_git_connection(
        &self,
        ctx: &RequestContext,
        org_id: Uuid,
    ) -> EngineResult<bool> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let gone: Option<(Uuid, String)> = sqlx::query_as(
            "DELETE FROM git_connections WHERE org_id = $1 RETURNING id, repository",
        )
        .bind(org_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((id, repository)) = gone else {
            return Ok(false);
        };
        audit::record(
            &mut tx,
            ctx,
            AuditRecord::new("git_sync.disconnected")
                .org(org_id)
                .target("git_connection", id)
                .details(json!({ "repository": repository })),
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Writes every item again on the next pass. False when the
    /// organization isn't connected.
    pub async fn resync_git(&self, ctx: &RequestContext, org_id: Uuid) -> EngineResult<bool> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let id: Option<Uuid> = sqlx::query_scalar(
            "UPDATE git_connections SET resync = true, failures = 0, next_attempt_at = now() \
              WHERE org_id = $1 RETURNING id",
        )
        .bind(org_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(id) = id else { return Ok(false) };
        audit::record(
            &mut tx,
            ctx,
            AuditRecord::new("git_sync.resync")
                .org(org_id)
                .target("git_connection", id),
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Checks the token can read the repository and its branch. `None`
    /// when the organization isn't connected; otherwise what was found, or
    /// what went wrong.
    pub async fn test_git_connection(
        &self,
        org_id: Uuid,
    ) -> EngineResult<Option<Result<String, String>>> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let Some(c) = settings_of(&mut tx, org_id).await? else {
            return Ok(None);
        };
        tx.commit().await?;
        let token = self.open_token(c.id, &c.token_sealed).await?;
        let remote = c.remote(&self.egress.client, &token);
        Ok(Some(match remote.head(&c.branch).await {
            Ok(Some(sha)) => Ok(format!(
                "Connected. {} is at {}.",
                c.branch,
                sha.get(..7).unwrap_or(&sha)
            )),
            Ok(None) => Err(no_branch(&c.branch)),
            Err(e) => Err(e),
        }))
    }

    /// One pass over every enabled connection that's due. Returns how many
    /// files were committed.
    pub async fn sync_git(&self) -> EngineResult<usize> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let due: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM git_connections WHERE enabled AND next_attempt_at <= now() ORDER BY id",
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let mut committed = 0;
        for id in due {
            committed += self.sync_connection(id).await?;
        }
        Ok(committed)
    }

    async fn sync_connection(&self, id: Uuid) -> EngineResult<usize> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        // Another scheduler syncing this connection has it locked.
        let Some(c) = settings_locked(&mut tx, id).await? else {
            return Ok(0);
        };
        let items = items(&mut tx, &c.scope()).await?;
        let tracked = tracked(&mut tx, id).await?;
        let plan = plan(items, tracked, c.resync);
        if plan.pending.is_empty() && plan.removed.is_empty() {
            sqlx::query(
                "UPDATE git_connections SET resync = false, next_attempt_at = now() WHERE id = $1",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(0);
        }
        let mut rendered = Vec::with_capacity(plan.pending.len());
        for (item, before) in plan.pending {
            let file = render(&mut tx, &item).await?;
            rendered.push((item, before, file));
        }
        let token = self.open_token(c.id, &c.token_sealed).await?;
        let remote = c.remote(&self.egress.client, &token);
        match push(&remote, &c, &rendered, &plan.removed).await {
            Ok(pushed) => {
                record(&mut tx, &c, &rendered, &plan.removed, &pushed).await?;
                tx.commit().await?;
                Ok(pushed.logged.len())
            }
            Err(error) => {
                // A new error is logged once, not on every retry.
                if c.last_error.as_deref() != Some(error.as_str()) {
                    sqlx::query(
                        "INSERT INTO git_sync_log (id, connection_id, org_id, error) VALUES ($1, $2, $3, $4)",
                    )
                    .bind(huxley_core::new_id())
                    .bind(id)
                    .bind(c.org_id)
                    .bind(&error)
                    .execute(&mut *tx)
                    .await?;
                    // For workflows (sc-333), once per new error, as it's
                    // logged: e.g. tell whoever looks after Git sync.
                    huxley_db::outbox::emit(
                        &mut tx,
                        huxley_db::outbox::DomainEvent {
                            event_type: "git_sync.failed",
                            org_id: Some(c.org_id),
                            subject_type: "git_connection",
                            subject_id: id,
                            payload: serde_json::json!({
                                "connectionId": id, "error": error,
                                "link": "/settings/git-sync",
                            }),
                        },
                    )
                    .await?;
                }
                sqlx::query(
                    "UPDATE git_connections SET failures = failures + 1, last_error = $2, \
                            next_attempt_at = now() + make_interval(secs => least(10 * power(2, least(failures, 10)), $3)) \
                      WHERE id = $1",
                )
                .bind(id)
                .bind(&error)
                .bind(MAX_BACKOFF_SECS)
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
                tracing::warn!(connection = %id, %error, "git sync failed");
                Ok(0)
            }
        }
    }
}

/// A file as Git sync writes it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = GitSyncFile)]
pub struct RepoFile {
    /// workflow, form, script, snippet, report, `report_block`, widget,
    /// integration, `kb_template` or
    /// `engine_project`.
    pub kind: String,
    pub key: String,
    /// From the top of the layout: `workflows/Ops/onboard.yaml`.
    pub path: String,
    pub content: String,
}

/// The kinds Git sync writes.
pub const KINDS: &[&str] = &[
    "workflow",
    "form",
    "script",
    "snippet",
    "report",
    "report_block",
    "widget",
    "dashboard",
    "integration",
    "kb_template",
    "engine_project",
];

/// The organization's items of `kinds` as the files Git sync writes (no
/// folder in front), for `huxley sync` to pull and compare with. Items
/// carry the key of the engine project they're in only when `kinds` has
/// `engine_project` (the caller may see projects).
pub async fn files(
    conn: &mut PgConnection,
    org_id: Uuid,
    include_system: bool,
    kinds: &[&str],
) -> EngineResult<Vec<RepoFile>> {
    let scope = Scope {
        org_id,
        include_system,
        folder: "",
    };
    let projects = kinds.contains(&"engine_project");
    let mut out = Vec::new();
    for mut item in items(&mut *conn, &scope).await? {
        if !kinds.contains(&item.kind) {
            continue;
        }
        if !projects {
            item.project = None;
        }
        let file = render(&mut *conn, &item).await?;
        for (path, content) in item.paths.iter().zip(file.contents) {
            out.push(RepoFile {
                kind: item.kind.to_owned(),
                key: item.key.clone(),
                path: path.clone(),
                content,
            });
        }
    }
    Ok(out)
}

fn no_branch(branch: &str) -> String {
    format!(
        "The branch {branch} isn't in the repository. Create it first (an empty repository needs a first commit)."
    )
}

/// A connection's settings, with its sealed token.
struct Settings {
    id: Uuid,
    org_id: Uuid,
    provider: Provider,
    api_url: String,
    repository: String,
    branch: String,
    folder: String,
    mode: SyncMode,
    include_system: bool,
    resync: bool,
    token_sealed: Vec<u8>,
    last_error: Option<String>,
}

type SettingsRow = (
    Uuid,
    Uuid,
    Provider,
    String,
    String,
    String,
    String,
    SyncMode,
    bool,
    bool,
    Vec<u8>,
    Option<String>,
);

impl Settings {
    fn remote<'a>(&'a self, client: &'a reqwest::Client, token: &'a str) -> Remote<'a> {
        Remote {
            client,
            provider: self.provider,
            api_url: &self.api_url,
            repository: &self.repository,
            token,
        }
    }

    fn scope(&self) -> Scope<'_> {
        Scope {
            org_id: self.org_id,
            include_system: self.include_system,
            folder: &self.folder,
        }
    }
}

macro_rules! select_settings {
    ($rest:literal) => {
        concat!(
            "SELECT id, org_id, provider, api_url, repository, branch, folder, mode, include_system, \
                    resync, token_sealed, last_error FROM git_connections ",
            $rest
        )
    };
}

/// The organization's connection.
async fn settings_of(conn: &mut PgConnection, org_id: Uuid) -> EngineResult<Option<Settings>> {
    let row: Option<SettingsRow> = sqlx::query_as(select_settings!("WHERE org_id = $1"))
        .bind(org_id)
        .fetch_optional(conn)
        .await?;
    Ok(row.map(Settings::from))
}

/// The connection, locked, if it's enabled and no other scheduler holds it.
async fn settings_locked(conn: &mut PgConnection, id: Uuid) -> EngineResult<Option<Settings>> {
    let row: Option<SettingsRow> = sqlx::query_as(select_settings!(
        "WHERE id = $1 AND enabled FOR UPDATE SKIP LOCKED"
    ))
    .bind(id)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(Settings::from))
}

impl From<SettingsRow> for Settings {
    fn from(
        (
            id,
            org_id,
            provider,
            api_url,
            repository,
            branch,
            folder,
            mode,
            include_system,
            resync,
            token_sealed,
            last_error,
        ): SettingsRow,
    ) -> Self {
        Self {
            id,
            org_id,
            provider,
            api_url,
            repository,
            branch,
            folder,
            mode,
            include_system,
            resync,
            token_sealed,
            last_error,
        }
    }
}

/// What a pass has to do.
struct Plan {
    /// Items to write, with what was written for them before.
    pending: Vec<(Item, Option<Tracked>)>,
    /// Items gone (archived, deleted or now left out) whose files go.
    removed: Vec<Tracked>,
}

fn plan(items: Vec<Item>, tracked: Vec<Tracked>, resync: bool) -> Plan {
    let mut before: HashMap<(String, Uuid), Tracked> = tracked
        .into_iter()
        .map(|t| ((t.kind.clone(), t.id), t))
        .collect();
    let mut pending = Vec::new();
    for item in items {
        let was = before.remove(&(item.kind.to_owned(), item.id));
        let same = was
            .as_ref()
            .is_some_and(|t| t.paths == item.paths && t.marker == item.marker);
        if resync || !same {
            pending.push((item, was));
        }
    }
    let mut removed: Vec<Tracked> = before.into_values().collect();
    removed.sort_by(|a, b| a.paths.cmp(&b.paths));
    Plan { pending, removed }
}

/// Remembers what a pass wrote, and logs its commit.
async fn record(
    tx: &mut PgConnection,
    c: &Settings,
    rendered: &[(Item, Option<Tracked>, File)],
    removed: &[Tracked],
    pushed: &Pushed,
) -> EngineResult<()> {
    for (item, _, _) in rendered {
        sqlx::query(
            "INSERT INTO git_sync_files (connection_id, org_id, kind, item_id, key, paths, marker) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7) \
                 ON CONFLICT (connection_id, kind, item_id) DO UPDATE \
                    SET key = $5, paths = $6, marker = $7, synced_at = now()",
        )
        .bind(c.id)
        .bind(c.org_id)
        .bind(item.kind)
        .bind(item.id)
        .bind(&item.key)
        .bind(&item.paths)
        .bind(&item.marker)
        .execute(&mut *tx)
        .await?;
    }
    for gone in removed {
        sqlx::query(
            "DELETE FROM git_sync_files WHERE connection_id = $1 AND kind = $2 AND item_id = $3",
        )
        .bind(c.id)
        .bind(&gone.kind)
        .bind(gone.id)
        .execute(&mut *tx)
        .await?;
    }
    let commit_url = pushed.commit.as_ref().and_then(|c| c.url.clone());
    if let Some(commit) = &pushed.commit {
        sqlx::query(
                "INSERT INTO git_sync_log (id, connection_id, org_id, changes, commit_sha, commit_url, change_url) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(huxley_core::new_id())
            .bind(c.id)
            .bind(c.org_id)
            .bind(sqlx::types::Json(&pushed.logged))
            .bind(&commit.sha)
            .bind(&commit.url)
            .bind(&pushed.change_url)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query(
        "UPDATE git_connections SET resync = false, failures = 0, last_error = NULL, \
                    last_synced_at = now(), next_attempt_at = now(), change_url = $2, \
                    last_commit_url = COALESCE($3, last_commit_url) WHERE id = $1",
    )
    .bind(c.id)
    .bind(&pushed.change_url)
    .bind(commit_url)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// What a pass did in the repository.
struct Pushed {
    commit: Option<Commit>,
    change_url: Option<String>,
    logged: Vec<LoggedChange>,
}

async fn push(
    remote: &Remote<'_>,
    c: &Settings,
    rendered: &[(Item, Option<Tracked>, File)],
    removed: &[Tracked],
) -> Result<Pushed, String> {
    let base = remote
        .head(&c.branch)
        .await?
        .ok_or_else(|| no_branch(&c.branch))?;
    let (branch, parent, open) = match c.mode {
        SyncMode::Direct => (c.branch.as_str(), base.clone(), None),
        SyncMode::PullRequest => match remote.open_change(SYNC_BRANCH, &c.branch).await? {
            Some(url) => {
                let head = remote
                    .head(SYNC_BRANCH)
                    .await?
                    .unwrap_or_else(|| base.clone());
                (SYNC_BRANCH, head, Some(url))
            }
            None => (SYNC_BRANCH, base.clone(), None),
        },
    };
    // Bitbucket reads the files about to be written to compare them.
    let wanted: Vec<&str> = rendered
        .iter()
        .flat_map(|(i, _, _)| i.paths.iter().map(String::as_str))
        .collect();
    let files = remote.files(&parent, &c.folder, &wanted).await?;
    let (changes, logged) = changes(&files, rendered, removed);
    if changes.is_empty() {
        return Ok(Pushed {
            commit: None,
            change_url: open,
            logged,
        });
    }
    let message = message(rendered, &logged, c.mode == SyncMode::Direct);
    if c.mode == SyncMode::PullRequest && open.is_none() {
        // Merged or closed: start again from the branch.
        remote.reset_branch(SYNC_BRANCH, &base).await?;
    }
    let commit = remote
        .commit(branch, &parent, &changes, &files, &message)
        .await?;
    let change_url = match (c.mode, open) {
        (SyncMode::Direct, _) => None,
        (SyncMode::PullRequest, Some(url)) => Some(url),
        (SyncMode::PullRequest, None) => Some(
            remote
                .create_change(
                    SYNC_BRANCH,
                    &c.branch,
                    "Changes published in Huxley",
                    "Huxley keeps this pull request open while items are published, and adds a commit for each change. Merge it to bring them into the branch.",
                )
                .await?,
        ),
    };
    Ok(Pushed {
        commit: Some(commit),
        change_url,
        logged,
    })
}

/// The files to write and remove, comparing with what's in the
/// repository, and what to log about them.
fn changes(
    files: &HashMap<String, String>,
    rendered: &[(Item, Option<Tracked>, File)],
    removed: &[Tracked],
) -> (Vec<Change>, Vec<LoggedChange>) {
    let writing: HashSet<&str> = rendered
        .iter()
        .flat_map(|(i, _, _)| i.paths.iter().map(String::as_str))
        .collect();
    // An old file goes if it's there and nothing is being written to it.
    let stale = |path: &str| files.contains_key(path) && !writing.contains(path);
    let mut changes = Vec::new();
    let mut logged = Vec::new();
    for (item, before, file) in rendered {
        let old: Vec<&str> = before
            .iter()
            .flat_map(|t| t.paths.iter().map(String::as_str))
            .filter(|p| stale(p))
            .collect();
        for path in &old {
            changes.push(Change::Delete {
                path: (*path).to_owned(),
            });
        }
        let mut wrote = false;
        for (path, content) in item.paths.iter().zip(&file.contents) {
            if files.get(path) != Some(&blob_sha(content)) {
                changes.push(Change::Write {
                    path: path.clone(),
                    content: content.clone(),
                });
                wrote = true;
            }
        }
        let moved = before
            .as_ref()
            .and_then(|t| t.paths.first())
            .is_some_and(|main| Some(main) != item.paths.first() && old.contains(&main.as_str()));
        let action = if moved {
            "moved"
        } else if !wrote && old.is_empty() {
            continue;
        } else if files.contains_key(&item.paths[0]) {
            "changed"
        } else {
            "added"
        };
        logged.push(LoggedChange {
            kind: item.kind.to_owned(),
            key: item.key.clone(),
            path: item.paths[0].clone(),
            action: action.to_owned(),
            version: item.version,
        });
    }
    for gone in removed {
        let old: Vec<&String> = gone.paths.iter().filter(|p| stale(p)).collect();
        if old.is_empty() {
            continue;
        }
        for path in &old {
            changes.push(Change::Delete {
                path: (*path).clone(),
            });
        }
        logged.push(LoggedChange {
            kind: gone.kind.clone(),
            key: gone.key.clone(),
            path: gone.paths.first().cloned().unwrap_or_default(),
            action: "removed".to_owned(),
            version: None,
        });
    }
    (changes, logged)
}

fn describe(change: &LoggedChange) -> String {
    let what = format!("{} {}", label(&change.kind), change.key);
    match (change.action.as_str(), change.version) {
        ("removed", _) => format!("Remove {what}"),
        ("moved", Some(v)) => format!("Move {what} (v{v})"),
        (_, Some(v)) => format!("Publish {what} v{v}"),
        _ => format!("Update {what}"),
    }
}

/// The commit message: the change, or a count and a line per change, then
/// the notes and who published, and `[skip ci]` for direct commits (CI
/// publishing them back would publish nothing new).
fn message(
    rendered: &[(Item, Option<Tracked>, File)],
    logged: &[LoggedChange],
    direct: bool,
) -> String {
    let file_of = |change: &LoggedChange| {
        rendered
            .iter()
            .find(|(i, _, _)| i.key == change.key && i.kind == change.kind)
            .map(|(_, _, f)| f)
    };
    let mut out = String::new();
    if let [only] = logged {
        out.push_str(&describe(only));
        if let Some(file) = file_of(only) {
            if let Some(notes) = file.notes.as_deref() {
                let _ = write!(out, "\n\n{notes}");
            }
            if let Some(by) = file.by.as_deref() {
                let _ = write!(out, "\n\nPublished in Huxley by {by}.");
            }
        }
    } else {
        let _ = writeln!(out, "Sync {} items from Huxley", logged.len());
        for change in logged {
            let _ = write!(out, "\n- {}", describe(change));
            if let Some(by) = file_of(change).and_then(|f| f.by.as_deref())
                && change.action != "removed"
            {
                let _ = write!(out, " (published by {by})");
            }
        }
    }
    if direct {
        out.push_str("\n\n[skip ci]");
    }
    out
}

/// Syncs every few seconds until `shutdown`.
pub async fn run_syncer(engine: Engine, shutdown: CancellationToken) {
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
        if let Err(e) = engine.sync_git().await {
            tracing::warn!(error = %e, "git sync failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> ConnectionInput {
        ConnectionInput {
            provider: Provider::Github,
            api_url: None,
            repository: "acme/automations".into(),
            branch: "main".into(),
            folder: Some("/huxley/".into()),
            mode: SyncMode::Direct,
            include_system: false,
            token: Some("t".into()),
            enabled: true,
        }
    }

    #[test]
    fn settings_are_checked_and_tidied() {
        let (url, repo, branch, folder) = check(&input()).unwrap();
        assert_eq!(url, "https://api.github.com");
        assert_eq!(
            (repo.as_str(), branch.as_str()),
            ("acme/automations", "main")
        );
        assert_eq!(folder, "huxley");
        for bad in [
            ConnectionInput {
                repository: "acme".into(),
                ..input()
            },
            ConnectionInput {
                repository: "a/b/c".into(),
                ..input()
            },
            ConnectionInput {
                branch: "has space".into(),
                ..input()
            },
            ConnectionInput {
                folder: Some("../up".into()),
                ..input()
            },
            ConnectionInput {
                folder: Some(".git".into()),
                ..input()
            },
            ConnectionInput {
                mode: SyncMode::PullRequest,
                branch: SYNC_BRANCH.into(),
                ..input()
            },
        ] {
            assert!(check(&bad).is_err(), "{bad:?}");
        }
        let gitlab = ConnectionInput {
            provider: Provider::Gitlab,
            repository: "group/sub/project".into(),
            ..input()
        };
        assert_eq!(check(&gitlab).unwrap().0, "https://gitlab.com");
        let azure = ConnectionInput {
            provider: Provider::AzureDevops,
            repository: "acme/Ops Team/automations".into(),
            ..input()
        };
        assert_eq!(check(&azure).unwrap().0, "https://dev.azure.com");
        for (provider, repository) in [
            (Provider::AzureDevops, "acme/automations"),
            (Provider::AzureDevops, "acme/Ops?/automations"),
            (Provider::Bitbucket, "acme/Ops Team"),
            (Provider::Forgejo, "a/b/c"),
        ] {
            let bad = ConnectionInput {
                provider,
                repository: repository.into(),
                ..input()
            };
            assert!(check(&bad).is_err(), "{provider:?} {repository}");
        }
        for (provider, url) in [
            (Provider::Gitea, "https://gitea.com"),
            (Provider::Forgejo, "https://codeberg.org"),
            (Provider::Bitbucket, "https://api.bitbucket.org"),
        ] {
            let ok = ConnectionInput {
                provider,
                ..input()
            };
            assert_eq!(check(&ok).unwrap().0, url);
        }
    }

    fn item(key: &str, path: &str, version: i32) -> Item {
        Item {
            kind: "workflow",
            id: Uuid::from_u128(u128::from(key.as_bytes()[0])),
            key: key.into(),
            paths: vec![path.into()],
            marker: format!("v{version}"),
            version: Some(version),
            tags: Vec::new(),
            project: None,
        }
    }

    fn was(item: &Item, path: &str, marker: &str) -> Tracked {
        Tracked {
            kind: item.kind.into(),
            id: item.id,
            key: item.key.clone(),
            paths: vec![path.into()],
            marker: marker.into(),
        }
    }

    #[test]
    fn only_what_changed_is_planned() {
        let a = item("a", "workflows/a.yaml", 2);
        let b = item("b", "workflows/b.yaml", 1);
        let gone = item("c", "workflows/c.yaml", 1);
        let tracked = vec![
            was(&a, "workflows/a.yaml", "v1"),
            was(&b, "workflows/b.yaml", "v1"),
            was(&gone, "workflows/c.yaml", "v1"),
        ];
        let p = plan(vec![a.clone(), b.clone()], tracked.clone(), false);
        assert_eq!(p.pending.len(), 1);
        assert_eq!(p.pending[0].0.key, "a");
        assert_eq!(p.removed.len(), 1);
        assert_eq!(p.removed[0].key, "c");
        // Everything again on a resync.
        assert_eq!(plan(vec![a, b], tracked, true).pending.len(), 2);
    }

    #[test]
    fn changes_compare_with_the_repository() {
        let file = |s: &str| File {
            contents: vec![s.into()],
            notes: None,
            by: Some("Ada".into()),
        };
        let a = item("a", "workflows/ops/a.yaml", 2);
        let b = item("b", "workflows/b.yaml", 1);
        let c = item("c", "workflows/c.yaml", 1);
        let files: HashMap<String, String> = [
            ("workflows/a.yaml".to_owned(), blob_sha("A")),
            ("workflows/b.yaml".to_owned(), blob_sha("B")),
            ("workflows/c.yaml".to_owned(), blob_sha("C")),
            ("README.md".to_owned(), blob_sha("R")),
        ]
        .into();
        let rendered = vec![
            // Moved to a folder and changed.
            (
                a.clone(),
                Some(was(&a, "workflows/a.yaml", "v1")),
                file("A2"),
            ),
            // Already there as it is.
            (
                b.clone(),
                Some(was(&b, "workflows/b.yaml", "v0")),
                file("B"),
            ),
        ];
        let removed = vec![was(&c, "workflows/c.yaml", "v1")];
        let (changes, logged) = changes(&files, &rendered, &removed);
        assert_eq!(
            changes,
            vec![
                Change::Delete {
                    path: "workflows/a.yaml".into()
                },
                Change::Write {
                    path: "workflows/ops/a.yaml".into(),
                    content: "A2".into()
                },
                Change::Delete {
                    path: "workflows/c.yaml".into()
                },
            ]
        );
        let actions: Vec<&str> = logged.iter().map(|l| l.action.as_str()).collect();
        assert_eq!(actions, ["moved", "removed"]);
        let text = message(&rendered, &logged, true);
        assert!(text.starts_with("Sync 2 items from Huxley"), "{text}");
        assert!(
            text.contains("- Move workflow a (v2) (published by Ada)"),
            "{text}"
        );
        assert!(text.contains("- Remove workflow c"), "{text}");
        assert!(text.ends_with("[skip ci]"), "{text}");
    }
}
