//! Stories: the pieces of work, `DEV-<n>`. Each is in a workflow state (a
//! column on the board, ordered by `position`), optionally in an epic and
//! an iteration, with owners, labels and an estimate in points. A client's
//! story can be billable.

use huxley_core::RequestContext;
use huxley_db::audit::AuditRecord;
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::config::{StateCategory, audit};
use crate::{DevError, DevResult, PREFIX, date, invalid, name};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "dev_story_type", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum StoryType {
    Feature,
    Bug,
    Chore,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevStory)]
pub struct Story {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    /// It's for a client (not internal work), so it can be billed.
    pub for_client: bool,
    pub number: i64,
    /// `DEV-<number>`.
    pub reference: String,
    pub story_type: StoryType,
    pub title: String,
    /// Markdown.
    pub description: String,
    /// The description as HTML (one story only, not in lists).
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_html: Option<String>,
    pub state_id: Uuid,
    pub state_name: String,
    pub state_category: StateCategory,
    pub epic_id: Option<Uuid>,
    pub epic_name: Option<String>,
    pub iteration_id: Option<Uuid>,
    pub iteration_name: Option<String>,
    pub owner_ids: Vec<Uuid>,
    pub label_ids: Vec<Uuid>,
    pub requester_user_id: Option<Uuid>,
    pub estimate: Option<i32>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub deadline: Option<Date>,
    pub billable: bool,
    /// Its place in its state's column (lower first).
    pub position: f64,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    pub archived: bool,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl Story {
    /// The branch name Git linking suggests: `dev-<n>/<slug of the title>`.
    pub fn branch(&self) -> String {
        let mut slug = String::new();
        for c in self.title.chars() {
            if c.is_ascii_alphanumeric() {
                slug.push(c.to_ascii_lowercase());
            } else if !slug.ends_with('-') && !slug.is_empty() {
                slug.push('-');
            }
            if slug.len() >= 40 {
                break;
            }
        }
        let slug = slug.trim_end_matches('-');
        format!("{}-{}/{slug}", PREFIX.to_ascii_lowercase(), self.number)
    }
}

const SELECT: &str = "SELECT s.id, s.org_id, o.name AS org_name, o.kind = 'client' AS for_client, \
        s.number, 'DEV-' || s.number AS reference, s.story_type, s.title, s.description, \
        s.state_id, st.name AS state_name, st.category AS state_category, \
        s.epic_id, ep.name AS epic_name, s.iteration_id, it.name AS iteration_name, \
        s.owner_ids, s.label_ids, s.requester_user_id, s.estimate, s.deadline, s.billable, \
        s.position, s.completed_at, s.archived_at IS NOT NULL AS archived, s.version, \
        s.created_at, s.updated_at \
   FROM dev_stories s \
   JOIN organizations o ON o.id = s.org_id \
   JOIN dev_states st ON st.id = s.state_id \
   LEFT JOIN dev_epics ep ON ep.id = s.epic_id \
   LEFT JOIN dev_iterations it ON it.id = s.iteration_id";

/// What to list (all optional; archived stories only when asked for).
#[derive(Debug, Clone, Default, Deserialize, ToSchema, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct StoryFilter {
    pub org_id: Option<Uuid>,
    pub state_id: Option<Uuid>,
    pub epic_id: Option<Uuid>,
    pub iteration_id: Option<Uuid>,
    /// A user id, or `me` (the API fills it in).
    pub owner_id: Option<String>,
    pub label_id: Option<Uuid>,
    pub story_type: Option<StoryType>,
    /// Words in the title, or a number (`42`, `DEV-42`).
    pub search: Option<String>,
    #[serde(default)]
    pub archived: bool,
    /// Up to 1000 (default 500).
    pub limit: Option<i64>,
}

/// The number in `42` or `DEV-42` (any case).
pub fn number_of(text: &str) -> Option<i64> {
    let t = text.trim();
    let t = t
        .get(..4)
        .filter(|p| p.eq_ignore_ascii_case("dev-"))
        .map_or(t, |_| &t[4..]);
    t.parse().ok().filter(|n| *n > 0)
}

/// Stories in scope matching `filter`, in board order (state, then
/// position).
pub async fn list(conn: &mut PgConnection, filter: &StoryFilter) -> DevResult<Vec<Story>> {
    let owner = match filter.owner_id.as_deref() {
        None => None,
        Some(o) => Some(
            o.parse::<Uuid>()
                .map_err(|_| DevError::Invalid("ownerId", "a user id or me".into()))?,
        ),
    };
    let search = filter
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let number = search.and_then(number_of);
    let pattern = search.map(|s| {
        format!(
            "%{}%",
            s.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        )
    });
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE (s.archived_at IS NOT NULL) = $1 \
           AND ($2::uuid IS NULL OR s.org_id = $2) \
           AND ($3::uuid IS NULL OR s.state_id = $3) \
           AND ($4::uuid IS NULL OR s.epic_id = $4) \
           AND ($5::uuid IS NULL OR s.iteration_id = $5) \
           AND ($6::uuid IS NULL OR $6 = ANY (s.owner_ids)) \
           AND ($7::uuid IS NULL OR $7 = ANY (s.label_ids)) \
           AND ($8::dev_story_type IS NULL OR s.story_type = $8) \
           AND ($9::text IS NULL OR s.title ILIKE $9 OR s.number = $10) \
         ORDER BY st.position, s.position, s.number LIMIT $11"
    )))
    .bind(filter.archived)
    .bind(filter.org_id)
    .bind(filter.state_id)
    .bind(filter.epic_id)
    .bind(filter.iteration_id)
    .bind(owner)
    .bind(filter.label_id)
    .bind(filter.story_type)
    .bind(pattern)
    .bind(number)
    .bind(filter.limit.unwrap_or(500).clamp(1, 1000))
    .fetch_all(conn)
    .await?)
}

/// One story, with its description as HTML.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> DevResult<Story> {
    let mut story: Story = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE s.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(DevError::NotFound)?;
    story.description_html = Some(huxley_knowledge::markdown::render(&story.description));
    Ok(story)
}

/// A story by its number, if it's in scope.
pub async fn by_number(conn: &mut PgConnection, number: i64) -> DevResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM dev_stories WHERE number = $1")
            .bind(number)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DevStoryInput)]
pub struct StoryInput {
    #[serde(default)]
    pub story_type: Option<StoryType>,
    pub title: String,
    /// Markdown.
    #[serde(default)]
    pub description: String,
    /// Default: the first not-started state.
    #[serde(default)]
    pub state_id: Option<Uuid>,
    #[serde(default)]
    pub epic_id: Option<Uuid>,
    #[serde(default)]
    pub iteration_id: Option<Uuid>,
    #[serde(default)]
    pub owner_ids: Vec<Uuid>,
    #[serde(default)]
    pub label_ids: Vec<Uuid>,
    /// Default (on creating): you.
    #[serde(default)]
    pub requester_user_id: Option<Uuid>,
    /// Points, 0 to 1000.
    #[serde(default)]
    pub estimate: Option<i32>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub deadline: Option<Date>,
    /// Bill time logged on it (a client's story only). Default: yes for a
    /// client's story.
    #[serde(default)]
    pub billable: Option<bool>,
    /// Archive it (or bring it back). Changing only.
    #[serde(default)]
    pub archived: Option<bool>,
    /// The version you read (changing only), to not overwrite someone
    /// else's change.
    #[serde(default)]
    pub version: Option<i32>,
}

/// Every one of `ids` is an active person.
pub(crate) async fn check_people(
    conn: &mut PgConnection,
    field: &'static str,
    ids: &[Uuid],
) -> DevResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let found: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT id) FROM users WHERE id = ANY ($1) AND status = 'active'",
    )
    .bind(ids)
    .fetch_one(conn)
    .await?;
    if usize::try_from(found).unwrap_or(0) != dedup(ids).len() {
        return invalid(field, "pick active people");
    }
    Ok(())
}

fn dedup(ids: &[Uuid]) -> Vec<Uuid> {
    let mut v = ids.to_vec();
    v.sort_unstable();
    v.dedup();
    v
}

/// The input checked against the organization it's for: its state.
struct Checked<'a> {
    title: &'a str,
    state: Uuid,
    billable: bool,
}

async fn check<'a>(
    conn: &mut PgConnection,
    org_id: Uuid,
    input: &'a StoryInput,
    current_state: Option<Uuid>,
    current_billable: Option<bool>,
) -> DevResult<Checked<'a>> {
    let title = name("title", &input.title, 300)?;
    if input.description.chars().count() > 100_000 {
        return invalid("description", "up to 100,000 characters");
    }
    if input.estimate.is_some_and(|e| !(0..=1000).contains(&e)) {
        return invalid("estimate", "0 to 1000 points");
    }
    let state = match input.state_id.or(current_state) {
        Some(s) => {
            let known: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM dev_states WHERE id = $1)")
                    .bind(s)
                    .fetch_one(&mut *conn)
                    .await?;
            if !known {
                return invalid("stateId", "no such state");
            }
            s
        }
        None => {
            sqlx::query_scalar(
                "SELECT id FROM dev_states ORDER BY category <> 'unstarted', position LIMIT 1",
            )
            .fetch_one(&mut *conn)
            .await?
        }
    };
    if let Some(epic) = input.epic_id {
        let org: Option<Uuid> = sqlx::query_scalar("SELECT org_id FROM dev_epics WHERE id = $1")
            .bind(epic)
            .fetch_optional(&mut *conn)
            .await?;
        if org != Some(org_id) {
            return invalid("epicId", "pick an epic of the same organization");
        }
    }
    if let Some(it) = input.iteration_id {
        let known: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM dev_iterations WHERE id = $1)")
                .bind(it)
                .fetch_one(&mut *conn)
                .await?;
        if !known {
            return invalid("iterationId", "no such iteration");
        }
    }
    if !input.label_ids.is_empty() {
        let labels = dedup(&input.label_ids);
        let found: i64 = sqlx::query_scalar("SELECT count(*) FROM dev_labels WHERE id = ANY ($1)")
            .bind(&labels)
            .fetch_one(&mut *conn)
            .await?;
        if usize::try_from(found).unwrap_or(0) != labels.len() {
            return invalid("labelIds", "no such label");
        }
    }
    check_people(conn, "ownerIds", &input.owner_ids).await?;
    if let Some(r) = input.requester_user_id {
        check_people(conn, "requesterUserId", &[r]).await?;
    }
    let for_client: bool =
        sqlx::query_scalar("SELECT kind = 'client' FROM organizations WHERE id = $1")
            .bind(org_id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or(DevError::Invalid("orgId", "no such organization".into()))?;
    let billable = input.billable.or(current_billable).unwrap_or(for_client);
    if billable && !for_client {
        return invalid("billable", "only a client's story can be billed");
    }
    Ok(Checked {
        title,
        state,
        billable,
    })
}

async fn category(conn: &mut PgConnection, state: Uuid) -> DevResult<StateCategory> {
    Ok(
        sqlx::query_scalar("SELECT category FROM dev_states WHERE id = $1")
            .bind(state)
            .fetch_one(conn)
            .await?,
    )
}

/// The end of a state's column.
async fn last_position(conn: &mut PgConnection, state: Uuid) -> DevResult<f64> {
    let max: Option<f64> =
        sqlx::query_scalar("SELECT max(position) FROM dev_stories WHERE state_id = $1")
            .bind(state)
            .fetch_one(conn)
            .await?;
    Ok(max.map_or(0.0, |m| m + 1.0))
}

async fn emit(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    event: &str,
    story: &Story,
    change: Json,
) -> DevResult<()> {
    outbox::emit(
        conn,
        DomainEvent {
            event_type: event,
            org_id: Some(story.org_id),
            subject_type: "dev_story",
            subject_id: story.id,
            payload: json!({
                "reference": story.reference,
                "title": story.title,
                "storyType": story.story_type,
                "stateId": story.state_id,
                "state": story.state_name,
                "category": story.state_category,
                "epicId": story.epic_id,
                "iterationId": story.iteration_id,
                "ownerIds": story.owner_ids,
                "estimate": story.estimate,
                "billable": story.billable,
                "actorId": ctx.actor.id(),
                "change": change,
            }),
        },
    )
    .await?;
    Ok(())
}

/// Creates a story at the end of its state's column.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &StoryInput,
) -> DevResult<Story> {
    let c = check(conn, org_id, input, None, None).await?;
    let done = category(conn, c.state).await? == StateCategory::Done;
    let position = last_position(conn, c.state).await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO dev_stories (id, org_id, story_type, title, description, state_id, epic_id, \
                iteration_id, owner_ids, label_ids, requester_user_id, estimate, deadline, billable, \
                position, completed_at, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, \
                 CASE WHEN $16 THEN now() END, $17)",
    )
    .bind(id)
    .bind(org_id)
    .bind(input.story_type.unwrap_or(StoryType::Feature))
    .bind(c.title)
    .bind(&input.description)
    .bind(c.state)
    .bind(input.epic_id)
    .bind(input.iteration_id)
    .bind(dedup(&input.owner_ids))
    .bind(dedup(&input.label_ids))
    .bind(input.requester_user_id.or(ctx.actor.id()))
    .bind(input.estimate)
    .bind(input.deadline)
    .bind(c.billable)
    .bind(position)
    .bind(done)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    let story = get(conn, id).await?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.story.created")
            .org(org_id)
            .target("dev_story", id)
            .details(json!({ "reference": story.reference, "title": story.title })),
    )
    .await?;
    emit(conn, ctx, "story.created", &story, Json::Null).await?;
    Ok(story)
}

/// Replaces a story's fields (send the version you read).
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &StoryInput,
) -> DevResult<Story> {
    let before = get(conn, id).await?;
    if input.version.is_some_and(|v| v != before.version) {
        return Err(DevError::VersionConflict);
    }
    let c = check(
        conn,
        before.org_id,
        input,
        Some(before.state_id),
        Some(before.billable),
    )
    .await?;
    let moved = c.state != before.state_id;
    let position = if moved {
        last_position(conn, c.state).await?
    } else {
        before.position
    };
    let done = category(conn, c.state).await? == StateCategory::Done;
    let archived = input.archived.unwrap_or(before.archived);
    let changed = sqlx::query(
        "UPDATE dev_stories SET story_type = $2, title = $3, description = $4, state_id = $5, \
                epic_id = $6, iteration_id = $7, owner_ids = $8, label_ids = $9, \
                requester_user_id = $10, estimate = $11, deadline = $12, billable = $13, \
                position = $14, \
                completed_at = CASE WHEN NOT $15 THEN NULL ELSE coalesce(completed_at, now()) END, \
                archived_at = CASE WHEN $16 THEN coalesce(archived_at, now()) END, \
                version = version + 1, updated_at = now() \
          WHERE id = $1 AND version = $17",
    )
    .bind(id)
    .bind(input.story_type.unwrap_or(before.story_type))
    .bind(c.title)
    .bind(&input.description)
    .bind(c.state)
    .bind(input.epic_id)
    .bind(input.iteration_id)
    .bind(dedup(&input.owner_ids))
    .bind(dedup(&input.label_ids))
    .bind(input.requester_user_id)
    .bind(input.estimate)
    .bind(input.deadline)
    .bind(c.billable)
    .bind(position)
    .bind(done)
    .bind(archived)
    .bind(before.version)
    .execute(&mut *conn)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DevError::VersionConflict);
    }
    let story = get(conn, id).await?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.story.updated")
            .org(story.org_id)
            .target("dev_story", id)
            .details(json!({ "reference": story.reference, "title": story.title })),
    )
    .await?;
    changed_events(conn, ctx, &before, &story).await?;
    Ok(story)
}

/// `story.updated`, and `story.state_changed` when it moved state.
async fn changed_events(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    before: &Story,
    after: &Story,
) -> DevResult<()> {
    if before.state_id != after.state_id {
        emit(
            conn,
            ctx,
            "story.state_changed",
            after,
            json!({ "from": { "stateId": before.state_id, "state": before.state_name,
                              "category": before.state_category } }),
        )
        .await?;
    }
    emit(conn, ctx, "story.updated", after, Json::Null).await
}

/// Where a story goes on the board: a state, between two of its stories.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DevStoryMove)]
pub struct Move {
    pub state_id: Uuid,
    /// The story it goes after (none: the top).
    #[serde(default)]
    pub after_id: Option<Uuid>,
    /// The story it goes before (none: the bottom).
    #[serde(default)]
    pub before_id: Option<Uuid>,
}

/// The position of `other` (if given), a story in `state`.
async fn position_in(
    conn: &mut PgConnection,
    state: Uuid,
    other: Option<Uuid>,
    field: &'static str,
) -> DevResult<Option<f64>> {
    let Some(other) = other else { return Ok(None) };
    let at: Option<f64> =
        sqlx::query_scalar("SELECT position FROM dev_stories WHERE id = $1 AND state_id = $2")
            .bind(other)
            .bind(state)
            .fetch_optional(conn)
            .await?;
    at.map(Some)
        .ok_or_else(|| DevError::Invalid(field, "not a story in that state".into()))
}

/// Moves a story on the board (by the actor, or `by` a Git source).
pub async fn move_to(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    to: &Move,
) -> DevResult<Story> {
    let before = get(conn, id).await?;
    let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM dev_states WHERE id = $1)")
        .bind(to.state_id)
        .fetch_one(&mut *conn)
        .await?;
    if !known {
        return invalid("stateId", "no such state");
    }
    let above = position_in(conn, to.state_id, to.after_id, "afterId").await?;
    let below = position_in(conn, to.state_id, to.before_id, "beforeId").await?;
    let position = match (above, below) {
        (Some(a), Some(b)) => a.midpoint(b),
        (Some(a), None) => a + 1.0,
        (None, Some(b)) => b - 1.0,
        (None, None) => last_position(conn, to.state_id).await?,
    };
    let done = category(conn, to.state_id).await? == StateCategory::Done;
    sqlx::query(
        "UPDATE dev_stories SET state_id = $2, position = $3, \
                completed_at = CASE WHEN NOT $4 THEN NULL ELSE coalesce(completed_at, now()) END, \
                version = version + 1, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(to.state_id)
    .bind(position)
    .bind(done)
    .execute(&mut *conn)
    .await?;
    let story = get(conn, id).await?;
    if before.state_id != story.state_id {
        audit(
            conn,
            ctx,
            AuditRecord::new("dev.story.moved")
                .org(story.org_id)
                .target("dev_story", id)
                .details(
                    json!({ "reference": story.reference, "from": before.state_name,
                                 "to": story.state_name }),
                ),
        )
        .await?;
        changed_events(conn, ctx, &before, &story).await?;
    }
    Ok(story)
}

/// Deletes a story for good (archiving keeps it).
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> DevResult<()> {
    let gone: Option<(Uuid, i64, String)> =
        sqlx::query_as("DELETE FROM dev_stories WHERE id = $1 RETURNING org_id, number, title")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| match &e {
                // RESTRICT (23001), or a foreign key check (23503).
                sqlx::Error::Database(d)
                    if d.is_foreign_key_violation() || d.code().as_deref() == Some("23001") =>
                {
                    DevError::InUse("Time is logged on this story: archive it instead.".into())
                }
                _ => DevError::Sqlx(e),
            })?;
    let (org, number, title) = gone.ok_or(DevError::NotFound)?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.story.deleted")
            .org(org)
            .target("dev_story", id)
            .details(json!({ "reference": format!("{PREFIX}-{number}"), "title": title })),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_with_or_without_the_prefix() {
        assert_eq!(number_of("42"), Some(42));
        assert_eq!(number_of("DEV-42"), Some(42));
        assert_eq!(number_of("dev-7"), Some(7));
        assert_eq!(number_of("login"), None);
        assert_eq!(number_of("-3"), None);
    }
}
