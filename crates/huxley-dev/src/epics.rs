//! Epics: bigger pieces of work, made of stories. Each belongs to an
//! organization, like its stories, and shows their progress.

use huxley_core::RequestContext;
use huxley_db::audit::AuditRecord;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::config::audit;
use crate::{DevError, DevResult, date, invalid, name};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "dev_epic_state", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum EpicState {
    Todo,
    InProgress,
    Done,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevEpic)]
pub struct Epic {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub name: String,
    /// Markdown.
    pub description: String,
    /// The description as HTML (one epic only, not in lists).
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_html: Option<String>,
    pub state: EpicState,
    pub owner_user_id: Option<Uuid>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub deadline: Option<Date>,
    /// Its stories (not archived), how many are done, and their points.
    pub stories: i64,
    pub stories_done: i64,
    pub points: i64,
    pub points_done: i64,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DevEpicInput)]
pub struct EpicInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub state: Option<EpicState>,
    #[serde(default)]
    pub owner_user_id: Option<Uuid>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub deadline: Option<Date>,
    #[serde(default)]
    pub version: Option<i32>,
}

const SELECT: &str = "SELECT e.id, e.org_id, o.name AS org_name, e.name, e.description, e.state, \
        e.owner_user_id, e.deadline, e.version, e.updated_at, \
        count(s.id) AS stories, \
        count(s.id) FILTER (WHERE st.category = 'done') AS stories_done, \
        coalesce(sum(s.estimate), 0)::bigint AS points, \
        coalesce(sum(s.estimate) FILTER (WHERE st.category = 'done'), 0)::bigint AS points_done \
   FROM dev_epics e JOIN organizations o ON o.id = e.org_id \
   LEFT JOIN dev_stories s ON s.epic_id = e.id AND s.archived_at IS NULL \
   LEFT JOIN dev_states st ON st.id = s.state_id";

const GROUP: &str = "GROUP BY e.id, o.name";

/// Epics in scope, unfinished first, then by deadline and name.
pub async fn list(conn: &mut PgConnection) -> DevResult<Vec<Epic>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} {GROUP} ORDER BY e.state = 'done', e.deadline NULLS LAST, lower(e.name), e.id"
    )))
    .fetch_all(conn)
    .await?)
}

/// One epic, with its description as HTML.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> DevResult<Epic> {
    let mut epic: Epic = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE e.id = $1 {GROUP}"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(DevError::NotFound)?;
    epic.description_html = Some(huxley_knowledge::markdown::render(&epic.description));
    Ok(epic)
}

async fn check<'a>(conn: &mut PgConnection, input: &'a EpicInput) -> DevResult<&'a str> {
    let n = name("name", &input.name, 200)?;
    if input.description.chars().count() > 100_000 {
        return invalid("description", "up to 100,000 characters");
    }
    if let Some(owner) = input.owner_user_id {
        crate::stories::check_people(conn, "ownerUserId", &[owner]).await?;
    }
    Ok(n)
}

/// Raises an epic event for workflows (sc-333).
async fn announce(conn: &mut PgConnection, event: &'static str, e: &Epic) -> DevResult<()> {
    huxley_db::outbox::emit(
        conn,
        huxley_db::outbox::DomainEvent {
            event_type: event,
            org_id: Some(e.org_id),
            subject_type: "dev_epic",
            subject_id: e.id,
            payload: json!({
                "epicId": e.id, "name": e.name, "state": e.state, "ownerUserId": e.owner_user_id,
                "deadline": e.deadline.map(|d| d.to_string()), "stories": e.stories,
                "storiesDone": e.stories_done, "link": format!("/dev/epics/{}", e.id),
            }),
        },
    )
    .await?;
    Ok(())
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &EpicInput,
) -> DevResult<Epic> {
    let n = check(conn, input).await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO dev_epics (id, org_id, name, description, state, owner_user_id, deadline, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(org_id)
    .bind(n)
    .bind(&input.description)
    .bind(input.state.unwrap_or(EpicState::Todo))
    .bind(input.owner_user_id)
    .bind(input.deadline)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit(
        &mut *conn,
        ctx,
        AuditRecord::new("dev.epic.created")
            .org(org_id)
            .target("dev_epic", id)
            .details(json!({ "name": n })),
    )
    .await?;
    let e = get(&mut *conn, id).await?;
    announce(conn, "epic.created", &e).await?;
    Ok(e)
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &EpicInput,
) -> DevResult<Epic> {
    let n = check(conn, input).await?;
    let org: Option<Uuid> = sqlx::query_scalar(
        "UPDATE dev_epics SET name = $2, description = $3, state = coalesce($4, state), \
                owner_user_id = $5, deadline = $6, version = version + 1, updated_at = now() \
          WHERE id = $1 AND ($7::integer IS NULL OR version = $7) RETURNING org_id",
    )
    .bind(id)
    .bind(n)
    .bind(&input.description)
    .bind(input.state)
    .bind(input.owner_user_id)
    .bind(input.deadline)
    .bind(input.version)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(org) = org else {
        get(conn, id).await?;
        return Err(DevError::VersionConflict);
    };
    audit(
        &mut *conn,
        ctx,
        AuditRecord::new("dev.epic.updated")
            .org(org)
            .target("dev_epic", id)
            .details(json!({ "name": n })),
    )
    .await?;
    let e = get(&mut *conn, id).await?;
    announce(conn, "epic.updated", &e).await?;
    Ok(e)
}

/// Deletes an epic; its stories stay, in no epic.
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> DevResult<()> {
    let gone: Option<(Uuid, String)> =
        sqlx::query_as("DELETE FROM dev_epics WHERE id = $1 RETURNING org_id, name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org, n) = gone.ok_or(DevError::NotFound)?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.epic.deleted")
            .org(org)
            .target("dev_epic", id)
            .details(json!({ "name": n })),
    )
    .await
}
