//! Git linking (ADR-131): GitHub and GitLab webhooks ("Git sources") whose
//! deliveries link branches, pull (merge) requests and commits to the
//! stories they mention (`dev-<n>`, any case), and can move a story to done
//! when its pull request merges.
//!
//! Verifying a delivery (the source's secret) is the caller's job; this
//! reads what was delivered ([`parse`]) and records it ([`record`]).

use huxley_core::RequestContext;
use huxley_db::audit::AuditRecord;
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::config::audit;
use crate::stories;
use crate::{DevError, DevResult, name};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "dev_git_provider", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
#[schema(as = DevGitProvider)]
pub enum Provider {
    Github,
    Gitlab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "dev_git_kind", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
#[schema(as = DevGitKind)]
pub enum Kind {
    Branch,
    PullRequest,
    Commit,
}

// ---------- sources ----------

/// A GitHub or GitLab webhook that links work to stories.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevGitSource)]
pub struct Source {
    pub id: Uuid,
    pub name: String,
    pub provider: Provider,
    /// In its webhook URL, `/hooks/dev/<token>`.
    pub token: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_delivery_at: Option<OffsetDateTime>,
    pub last_error: Option<String>,
    pub version: i32,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DevGitSourceInput)]
pub struct SourceInput {
    pub name: String,
    pub provider: Provider,
}

const SOURCE: &str = "id, name, provider, token, last_delivery_at, last_error, version";

pub async fn sources(conn: &mut PgConnection) -> DevResult<Vec<Source>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SOURCE} FROM dev_git_sources ORDER BY lower(name), id"
    )))
    .fetch_all(conn)
    .await?)
}

pub async fn source(conn: &mut PgConnection, id: Uuid) -> DevResult<Source> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SOURCE} FROM dev_git_sources WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(DevError::NotFound)
}

/// The source with this URL token, and its sealed secret.
pub async fn by_token(
    conn: &mut PgConnection,
    token: &str,
) -> DevResult<Option<(Source, Vec<u8>)>> {
    let id: Option<(Uuid, Vec<u8>)> =
        sqlx::query_as("SELECT id, secret_sealed FROM dev_git_sources WHERE token = $1")
            .bind(token)
            .fetch_optional(&mut *conn)
            .await?;
    match id {
        None => Ok(None),
        Some((id, sealed)) => Ok(Some((source(conn, id).await?, sealed))),
    }
}

/// Adds a source with its URL token and (sealed) secret, made by the caller.
pub async fn create_source(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &SourceInput,
    token: &str,
    secret_sealed: &[u8],
) -> DevResult<Source> {
    let n = name("name", &input.name, 100)?;
    sqlx::query(
        "INSERT INTO dev_git_sources (id, name, provider, token, secret_sealed, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(n)
    .bind(input.provider)
    .bind(token)
    .bind(secret_sealed)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.git_source.created")
            .target("dev_git_source", id)
            .details(json!({ "name": n, "provider": input.provider })),
    )
    .await?;
    source(conn, id).await
}

/// Renames a source.
pub async fn update_source(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &SourceInput,
) -> DevResult<Source> {
    let n = name("name", &input.name, 100)?;
    let done =
        sqlx::query("UPDATE dev_git_sources SET name = $2, version = version + 1 WHERE id = $1")
            .bind(id)
            .bind(n)
            .execute(&mut *conn)
            .await?;
    if done.rows_affected() == 0 {
        return Err(DevError::NotFound);
    }
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.git_source.updated")
            .target("dev_git_source", id)
            .details(json!({ "name": n })),
    )
    .await?;
    source(conn, id).await
}

/// Gives a source a new secret (sealed by the caller).
pub async fn rotate_secret(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    secret_sealed: &[u8],
) -> DevResult<()> {
    let done = sqlx::query("UPDATE dev_git_sources SET secret_sealed = $2 WHERE id = $1")
        .bind(id)
        .bind(secret_sealed)
        .execute(&mut *conn)
        .await?;
    if done.rows_affected() == 0 {
        return Err(DevError::NotFound);
    }
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.git_source.secret_rotated").target("dev_git_source", id),
    )
    .await
}

/// Deletes a source; the links it made stay.
pub async fn delete_source(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> DevResult<()> {
    let gone: Option<String> =
        sqlx::query_scalar("DELETE FROM dev_git_sources WHERE id = $1 RETURNING name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let gone = gone.ok_or(DevError::NotFound)?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.git_source.deleted")
            .target("dev_git_source", id)
            .details(json!({ "name": gone })),
    )
    .await
}

/// Notes how the last delivery went.
pub async fn delivered(conn: &mut PgConnection, id: Uuid, error: Option<&str>) -> DevResult<()> {
    sqlx::query(
        "UPDATE dev_git_sources SET last_delivery_at = now(), last_error = $2 WHERE id = $1",
    )
    .bind(id)
    .bind(error)
    .execute(conn)
    .await?;
    Ok(())
}

// ---------- reading deliveries ----------

/// One branch, pull request or commit in a delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub repository: String,
    /// The branch name, the pull request's number or the commit's SHA.
    pub reference: String,
    pub title: Option<String>,
    pub url: Option<String>,
    /// Pull requests: `open`, `merged` or `closed`.
    pub state: Option<String>,
    pub author: Option<String>,
    /// The stories it mentions.
    pub stories: Vec<i64>,
}

/// The story numbers `text` mentions as `dev-<n>` (any case), in order.
pub fn mentions(text: &str) -> Vec<i64> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i + 4 < bytes.len() {
        let starts = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if starts && bytes[i..i + 4].eq_ignore_ascii_case(b"dev-") {
            let digits = bytes[i + 4..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            let after = bytes.get(i + 4 + digits);
            if digits > 0 && digits <= 12 && !after.is_some_and(u8::is_ascii_alphanumeric) {
                let n: i64 = text[i + 4..i + 4 + digits].parse().unwrap_or(0);
                if n > 0 && !found.contains(&n) {
                    found.push(n);
                }
            }
            i += 4 + digits;
        } else {
            i += 1;
        }
    }
    found
}

fn s(v: &Json, path: &[&str]) -> Option<String> {
    let mut at = v;
    for p in path {
        at = at.get(p)?;
    }
    match at {
        Json::String(s) => Some(s.clone()),
        Json::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn all_of(texts: &[Option<&str>]) -> Vec<i64> {
    let mut found = Vec::new();
    for t in texts.iter().flatten() {
        for n in mentions(t) {
            if !found.contains(&n) {
                found.push(n);
            }
        }
    }
    found
}

fn branch_of(git_ref: &str) -> Option<&str> {
    git_ref.strip_prefix("refs/heads/")
}

/// What a delivery says: `event` is GitHub's `X-GitHub-Event` or GitLab's
/// `X-Gitlab-Event`. Deliveries of other kinds give nothing.
pub fn parse(provider: Provider, event: &str, body: &Json) -> Vec<Item> {
    match (provider, event) {
        (Provider::Github, "pull_request") => github_pull(body).into_iter().collect(),
        (Provider::Github, "push") => push(body, &["repository", "full_name"], "url"),
        (Provider::Github, "create") if s(body, &["ref_type"]).as_deref() == Some("branch") => {
            let (Some(repo), Some(branch)) =
                (s(body, &["repository", "full_name"]), s(body, &["ref"]))
            else {
                return Vec::new();
            };
            branch_item(
                &repo,
                &branch,
                s(body, &["repository", "html_url"]),
                s(body, &["sender", "login"]),
            )
            .into_iter()
            .collect()
        }
        (Provider::Gitlab, "Merge Request Hook") => gitlab_merge(body).into_iter().collect(),
        (Provider::Gitlab, "Push Hook") => push(body, &["project", "path_with_namespace"], "url"),
        _ => Vec::new(),
    }
}

fn branch_item(
    repo: &str,
    branch: &str,
    base: Option<String>,
    author: Option<String>,
) -> Option<Item> {
    let stories = mentions(branch);
    (!stories.is_empty()).then(|| Item {
        kind: Kind::Branch,
        repository: repo.to_owned(),
        reference: branch.to_owned(),
        title: None,
        url: base.map(|b| format!("{b}/tree/{branch}")),
        state: None,
        author,
        stories,
    })
}

fn github_pull(body: &Json) -> Option<Item> {
    let pr = body.get("pull_request")?;
    let repo = s(body, &["repository", "full_name"])?;
    let title = s(pr, &["title"]);
    let text = s(pr, &["body"]);
    let branch = s(pr, &["head", "ref"]);
    let stories = all_of(&[title.as_deref(), text.as_deref(), branch.as_deref()]);
    if stories.is_empty() {
        return None;
    }
    let merged = pr.get("merged").and_then(Json::as_bool) == Some(true);
    let state = match (s(pr, &["state"]).as_deref(), merged) {
        (_, true) => "merged",
        (Some("closed"), false) => "closed",
        _ => "open",
    };
    Some(Item {
        kind: Kind::PullRequest,
        repository: repo,
        reference: s(pr, &["number"])?,
        title,
        url: s(pr, &["html_url"]),
        state: Some(state.into()),
        author: s(pr, &["user", "login"]),
        stories,
    })
}

fn gitlab_merge(body: &Json) -> Option<Item> {
    let mr = body.get("object_attributes")?;
    let repo = s(body, &["project", "path_with_namespace"])?;
    let title = s(mr, &["title"]);
    let text = s(mr, &["description"]);
    let branch = s(mr, &["source_branch"]);
    let stories = all_of(&[title.as_deref(), text.as_deref(), branch.as_deref()]);
    if stories.is_empty() {
        return None;
    }
    let state = match s(mr, &["state"]).as_deref() {
        Some("merged") => "merged",
        Some("closed") => "closed",
        _ => "open",
    };
    Some(Item {
        kind: Kind::PullRequest,
        repository: repo,
        reference: s(mr, &["iid"])?,
        title,
        url: s(mr, &["url"]),
        state: Some(state.into()),
        author: s(body, &["user", "username"]),
        stories,
    })
}

/// A push: its branch (if it mentions a story) and its commits.
fn push(body: &Json, repo_path: &[&str], url_key: &str) -> Vec<Item> {
    let Some(repo) = s(body, repo_path) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let branch = s(body, &["ref"]).and_then(|r| branch_of(&r).map(str::to_owned));
    let base = s(body, &["repository", "html_url"]).or_else(|| s(body, &["project", "web_url"]));
    let pusher = s(body, &["pusher", "name"]).or_else(|| s(body, &["user_username"]));
    let deleted = body.get("deleted").and_then(Json::as_bool) == Some(true);
    if let Some(b) = &branch
        && !deleted
        && let Some(item) = branch_item(&repo, b, base, pusher)
    {
        items.push(item);
    }
    let branch_stories = branch.as_deref().map_or_default(mentions);
    for c in body
        .get("commits")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let Some(sha) = s(c, &["id"]) else { continue };
        let message = s(c, &["message"]);
        let mut stories = all_of(&[message.as_deref()]);
        for n in &branch_stories {
            if !stories.contains(n) {
                stories.push(*n);
            }
        }
        if stories.is_empty() {
            continue;
        }
        items.push(Item {
            kind: Kind::Commit,
            repository: repo.clone(),
            reference: sha,
            title: message.map(|m| {
                m.lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(1000)
                    .collect()
            }),
            url: s(c, &[url_key]),
            state: None,
            author: s(c, &["author", "name"]),
            stories,
        });
    }
    items
}

// ---------- recording ----------

/// A story's branches, pull requests and commits.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevGitLink)]
pub struct GitLink {
    pub id: Uuid,
    pub kind: Kind,
    pub repository: String,
    #[sqlx(rename = "ref")]
    #[serde(rename = "ref")]
    pub reference: String,
    pub title: Option<String>,
    pub url: Option<String>,
    pub state: Option<String>,
    pub author: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A story's Git links: pull requests, then branches, then commits; newest
/// first.
pub async fn links(conn: &mut PgConnection, story: Uuid) -> DevResult<Vec<GitLink>> {
    Ok(sqlx::query_as(
        "SELECT id, kind, repository, ref, title, url, state, author, updated_at \
           FROM dev_git_links WHERE story_id = $1 \
          ORDER BY CASE kind WHEN 'pull_request' THEN 0 WHEN 'branch' THEN 1 ELSE 2 END, \
                   updated_at DESC, id",
    )
    .bind(story)
    .fetch_all(conn)
    .await?)
}

/// What a delivery did.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevGitDelivery)]
pub struct Delivered {
    /// Links made or brought up to date.
    pub linked: usize,
}

/// Records what a delivery says (in system scope): links each item to the
/// stories it mentions. A new link, or one whose state changed (a pull
/// request opened, merged or closed), raises `story.git_link_changed`;
/// what follows (the built-in Development Git pack moves the story to done
/// on a merge) is up to workflows (ADR-011, sc-333).
pub async fn record(
    conn: &mut PgConnection,
    source: &Source,
    items: &[Item],
) -> DevResult<Delivered> {
    let mut out = Delivered::default();
    for item in items {
        for &number in &item.stories {
            let Some(story) = stories::by_number(conn, number).await? else {
                continue;
            };
            let s = stories::get(conn, story).await?;
            let before: Option<Option<String>> = sqlx::query_scalar(
                "SELECT state FROM dev_git_links \
                  WHERE story_id = $1 AND kind = $2 AND repository = $3 AND ref = $4",
            )
            .bind(story)
            .bind(item.kind)
            .bind(&item.repository)
            .bind(&item.reference)
            .fetch_optional(&mut *conn)
            .await?;
            let (fresh, state): (bool, Option<String>) = sqlx::query_as(
                "INSERT INTO dev_git_links (id, org_id, story_id, source_id, kind, repository, ref, title, url, state, author) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
                 ON CONFLICT (story_id, kind, repository, ref) DO UPDATE SET \
                    title = coalesce(EXCLUDED.title, dev_git_links.title), \
                    url = coalesce(EXCLUDED.url, dev_git_links.url), \
                    state = coalesce(EXCLUDED.state, dev_git_links.state), \
                    author = coalesce(EXCLUDED.author, dev_git_links.author), \
                    source_id = EXCLUDED.source_id, updated_at = now() \
                 RETURNING xmax = 0, state",
            )
            .bind(Uuid::now_v7())
            .bind(s.org_id)
            .bind(story)
            .bind(source.id)
            .bind(item.kind)
            .bind(&item.repository)
            .bind(&item.reference)
            .bind(&item.title)
            .bind(&item.url)
            .bind(&item.state)
            .bind(&item.author)
            .fetch_one(&mut *conn)
            .await?;
            out.linked += 1;
            if fresh {
                outbox::emit(
                    conn,
                    DomainEvent {
                        event_type: "story.git_linked",
                        org_id: Some(s.org_id),
                        subject_type: "dev_story",
                        subject_id: story,
                        payload: json!({ "reference": s.reference, "title": s.title,
                                         "kind": item.kind, "repository": item.repository,
                                         "ref": item.reference, "url": item.url }),
                    },
                )
                .await?;
            }
            let from = before.flatten();
            if fresh || from != state {
                outbox::emit(
                    conn,
                    DomainEvent {
                        event_type: "story.git_link_changed",
                        org_id: Some(s.org_id),
                        subject_type: "dev_story",
                        subject_id: story,
                        payload: json!({ "reference": s.reference, "title": s.title,
                                         "stateId": s.state_id, "stateName": s.state_name,
                                         "stateCategory": s.state_category,
                                         "kind": item.kind, "repository": item.repository,
                                         "ref": item.reference, "linkTitle": item.title,
                                         "url": item.url, "author": item.author,
                                         "new": fresh, "from": from, "state": state }),
                    },
                )
                .await?;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_are_found_in_branches_titles_and_messages() {
        assert_eq!(mentions("dev-42/fix-login"), [42]);
        assert_eq!(mentions("Fix login [DEV-42] and Dev-7"), [42, 7]);
        assert_eq!(mentions("dev-42 again dev-42"), [42]);
        assert_eq!(mentions("mydev-42").len(), 0);
        assert_eq!(mentions("dev-42a").len(), 0);
        assert_eq!(mentions("dev-").len(), 0);
        assert_eq!(mentions("dev-0").len(), 0);
    }

    #[test]
    fn github_pull_requests_pushes_and_branches_are_read() {
        let pr = json!({
            "action": "closed",
            "pull_request": { "number": 17, "title": "Faster sign-in", "body": "Fixes DEV-3",
                "html_url": "https://github.com/acme/app/pull/17", "state": "closed", "merged": true,
                "head": { "ref": "dev-2/sign-in" }, "user": { "login": "ada" } },
            "repository": { "full_name": "acme/app" }
        });
        let items = parse(Provider::Github, "pull_request", &pr);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::PullRequest);
        assert_eq!(items[0].reference, "17");
        assert_eq!(items[0].state.as_deref(), Some("merged"));
        assert_eq!(items[0].stories, [3, 2]);

        let push = json!({
            "ref": "refs/heads/dev-5/cache",
            "repository": { "full_name": "acme/app", "html_url": "https://github.com/acme/app" },
            "pusher": { "name": "ada" },
            "commits": [
                { "id": "abc123", "message": "Cache it\n\nMore", "url": "https://github.com/acme/app/commit/abc123",
                  "author": { "name": "Ada" } },
                { "id": "def456", "message": "Also DEV-9", "author": { "name": "Ada" } }
            ]
        });
        let items = parse(Provider::Github, "push", &push);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].kind, Kind::Branch);
        assert_eq!(
            items[0].url.as_deref(),
            Some("https://github.com/acme/app/tree/dev-5/cache")
        );
        assert_eq!(items[1].title.as_deref(), Some("Cache it"));
        assert_eq!(items[1].stories, [5]);
        assert_eq!(items[2].stories, [9, 5]);

        let ping = json!({ "zen": "Keep it simple." });
        assert_eq!(parse(Provider::Github, "ping", &ping).len(), 0);
        let untouched = json!({ "pull_request": { "number": 1, "title": "No story", "head": { "ref": "main" } },
                                "repository": { "full_name": "acme/app" } });
        assert_eq!(parse(Provider::Github, "pull_request", &untouched).len(), 0);
    }

    #[test]
    fn gitlab_merge_requests_and_pushes_are_read() {
        let mr = json!({
            "object_kind": "merge_request",
            "user": { "username": "ada" },
            "project": { "path_with_namespace": "acme/app", "web_url": "https://gitlab.com/acme/app" },
            "object_attributes": { "iid": 4, "title": "DEV-8: billing", "description": "",
                "url": "https://gitlab.com/acme/app/-/merge_requests/4", "state": "opened",
                "source_branch": "billing" }
        });
        let items = parse(Provider::Gitlab, "Merge Request Hook", &mr);
        assert_eq!(items[0].reference, "4");
        assert_eq!(items[0].state.as_deref(), Some("open"));
        assert_eq!(items[0].stories, [8]);
        let push = json!({
            "ref": "refs/heads/main", "user_username": "ada",
            "project": { "path_with_namespace": "acme/app", "web_url": "https://gitlab.com/acme/app" },
            "commits": [ { "id": "aaa", "message": "Refs dev-8", "url": "https://gitlab.com/c/aaa",
                           "author": { "name": "Ada" } } ]
        });
        let items = parse(Provider::Gitlab, "Push Hook", &push);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::Commit);
    }
}
