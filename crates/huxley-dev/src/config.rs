//! The development team's setup, instance-wide: workflow states (the board's
//! columns), labels and iterations; and the people stories can go to.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::Date;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{DevError, DevResult, date, invalid, name, text};

pub(crate) async fn audit(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    record: AuditRecord<'_>,
) -> DevResult<()> {
    audit::record(conn, ctx, record).await?;
    Ok(())
}

// ---------- states ----------

/// Where a state is in the work: stories in a `done` state are finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "dev_state_category", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum StateCategory {
    Unstarted,
    Started,
    Done,
}

/// A workflow state: a column on the board.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevState)]
pub struct State {
    pub id: Uuid,
    pub name: String,
    pub category: StateCategory,
    pub position: i32,
    pub version: i32,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DevStateInput)]
pub struct StateInput {
    pub name: String,
    pub category: StateCategory,
}

/// The states, in board order.
pub async fn states(conn: &mut PgConnection) -> DevResult<Vec<State>> {
    Ok(sqlx::query_as(
        "SELECT id, name, category, position, version FROM dev_states ORDER BY position, id",
    )
    .fetch_all(conn)
    .await?)
}

fn unique(e: sqlx::Error, field: &'static str, what: &str) -> DevError {
    if let sqlx::Error::Database(d) = &e
        && d.is_unique_violation()
    {
        return DevError::Invalid(field, format!("there's already a {what} called that"));
    }
    DevError::Sqlx(e)
}

/// Adds a state at the end.
pub async fn create_state(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &StateInput,
) -> DevResult<State> {
    let n = name("name", &input.name, 40)?;
    let state: State = sqlx::query_as(
        "INSERT INTO dev_states (id, name, category, position) \
         VALUES ($1, $2, $3, (SELECT coalesce(max(position), 0) + 1 FROM dev_states)) \
         RETURNING id, name, category, position, version",
    )
    .bind(Uuid::now_v7())
    .bind(n)
    .bind(input.category)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| unique(e, "name", "state"))?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.state.created")
            .target("dev_state", state.id)
            .details(json!({ "name": n })),
    )
    .await?;
    Ok(state)
}

/// Renames a state or changes its category.
pub async fn update_state(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &StateInput,
) -> DevResult<State> {
    let n = name("name", &input.name, 40)?;
    let state: State = sqlx::query_as(
        "UPDATE dev_states SET name = $2, category = $3, version = version + 1 WHERE id = $1 \
         RETURNING id, name, category, position, version",
    )
    .bind(id)
    .bind(n)
    .bind(input.category)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| unique(e, "name", "state"))?
    .ok_or(DevError::NotFound)?;
    check_categories(conn).await?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.state.updated")
            .target("dev_state", id)
            .details(json!({ "name": n, "category": input.category })),
    )
    .await?;
    Ok(state)
}

/// The board needs somewhere to start and somewhere to finish.
async fn check_categories(conn: &mut PgConnection) -> DevResult<()> {
    let (unstarted, done): (bool, bool) = sqlx::query_as(
        "SELECT bool_or(category = 'unstarted'), bool_or(category = 'done') FROM dev_states",
    )
    .fetch_one(conn)
    .await?;
    if !unstarted || !done {
        return invalid(
            "category",
            "keep at least one not-started state and one done state",
        );
    }
    Ok(())
}

/// Puts the states in this order (every state, once).
pub async fn order_states(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    ids: &[Uuid],
) -> DevResult<Vec<State>> {
    let all = states(conn).await?;
    let mut want = ids.to_vec();
    want.sort_unstable();
    want.dedup();
    let mut have: Vec<Uuid> = all.iter().map(|s| s.id).collect();
    have.sort_unstable();
    if want != have || want.len() != ids.len() {
        return invalid("ids", "list every state once");
    }
    sqlx::query(
        "UPDATE dev_states s SET position = o.n, version = version + 1 \
           FROM unnest($1::uuid[]) WITH ORDINALITY AS o(id, n) WHERE s.id = o.id",
    )
    .bind(ids)
    .execute(&mut *conn)
    .await?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.states.ordered").details(json!({ "ids": ids })),
    )
    .await?;
    states(conn).await
}

/// Deletes a state no story is in.
pub async fn delete_state(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> DevResult<()> {
    let used: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM dev_stories WHERE state_id = $1)")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
    if used {
        return Err(DevError::InUse(
            "Stories are in this state: move them first.".into(),
        ));
    }
    let gone: Option<String> =
        sqlx::query_scalar("DELETE FROM dev_states WHERE id = $1 RETURNING name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let gone = gone.ok_or(DevError::NotFound)?;
    check_categories(conn).await?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.state.deleted")
            .target("dev_state", id)
            .details(json!({ "name": gone })),
    )
    .await
}

// ---------- labels ----------

/// The categorical colours labels can have.
pub const COLORS: &[&str] = &[
    "blue", "indigo", "violet", "pink", "orange", "amber", "green", "teal", "slate",
];

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevLabel)]
pub struct Label {
    pub id: Uuid,
    pub name: String,
    pub color: String,
    pub version: i32,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DevLabelInput)]
pub struct LabelInput {
    pub name: String,
    /// One of blue, indigo, violet, pink, orange, amber, green, teal, slate.
    #[serde(default)]
    pub color: Option<String>,
}

fn color(input: &LabelInput) -> DevResult<&str> {
    let c = text(input.color.as_deref()).unwrap_or("slate");
    if !COLORS.contains(&c) {
        return invalid("color", format!("one of {}", COLORS.join(", ")));
    }
    Ok(c)
}

pub async fn labels(conn: &mut PgConnection) -> DevResult<Vec<Label>> {
    Ok(
        sqlx::query_as("SELECT id, name, color, version FROM dev_labels ORDER BY lower(name), id")
            .fetch_all(conn)
            .await?,
    )
}

pub async fn create_label(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &LabelInput,
) -> DevResult<Label> {
    let n = name("name", &input.name, 40)?;
    let label: Label = sqlx::query_as(
        "INSERT INTO dev_labels (id, name, color) VALUES ($1, $2, $3) \
         RETURNING id, name, color, version",
    )
    .bind(Uuid::now_v7())
    .bind(n)
    .bind(color(input)?)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| unique(e, "name", "label"))?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.label.created")
            .target("dev_label", label.id)
            .details(json!({ "name": n })),
    )
    .await?;
    Ok(label)
}

pub async fn update_label(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &LabelInput,
) -> DevResult<Label> {
    let n = name("name", &input.name, 40)?;
    let label: Label = sqlx::query_as(
        "UPDATE dev_labels SET name = $2, color = $3, version = version + 1 WHERE id = $1 \
         RETURNING id, name, color, version",
    )
    .bind(id)
    .bind(n)
    .bind(color(input)?)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| unique(e, "name", "label"))?
    .ok_or(DevError::NotFound)?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.label.updated")
            .target("dev_label", id)
            .details(json!({ "name": n })),
    )
    .await?;
    Ok(label)
}

/// Deletes a label, taking it off the stories that have it.
pub async fn delete_label(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> DevResult<()> {
    let gone: Option<String> =
        sqlx::query_scalar("DELETE FROM dev_labels WHERE id = $1 RETURNING name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let gone = gone.ok_or(DevError::NotFound)?;
    // Stories everywhere (the caller's scope is the whole instance).
    sqlx::query(
        "UPDATE dev_stories SET label_ids = array_remove(label_ids, $1) WHERE $1 = ANY (label_ids)",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.label.deleted")
            .target("dev_label", id)
            .details(json!({ "name": gone })),
    )
    .await
}

// ---------- iterations ----------

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevIteration)]
pub struct Iteration {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub starts_on: Date,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub ends_on: Date,
    pub version: i32,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DevIterationInput)]
pub struct IterationInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub starts_on: Date,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub ends_on: Date,
    #[serde(default)]
    pub version: Option<i32>,
}

const ITERATION: &str = "id, name, description, starts_on, ends_on, version";

fn check_iteration(input: &IterationInput) -> DevResult<(&str, Option<&str>)> {
    let n = name("name", &input.name, 100)?;
    let d = text(input.description.as_deref());
    if d.is_some_and(|d| d.chars().count() > 2000) {
        return invalid("description", "up to 2000 characters");
    }
    if input.ends_on < input.starts_on {
        return invalid("endsOn", "it ends on or after it starts");
    }
    Ok((n, d))
}

/// Iterations, latest first.
pub async fn iterations(conn: &mut PgConnection) -> DevResult<Vec<Iteration>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {ITERATION} FROM dev_iterations ORDER BY starts_on DESC, id"
    )))
    .fetch_all(conn)
    .await?)
}

pub async fn iteration(conn: &mut PgConnection, id: Uuid) -> DevResult<Iteration> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {ITERATION} FROM dev_iterations WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(DevError::NotFound)
}

pub async fn create_iteration(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &IterationInput,
) -> DevResult<Iteration> {
    let (n, d) = check_iteration(input)?;
    let it: Iteration = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO dev_iterations (id, name, description, starts_on, ends_on) \
         VALUES ($1, $2, $3, $4, $5) RETURNING {ITERATION}"
    )))
    .bind(Uuid::now_v7())
    .bind(n)
    .bind(d)
    .bind(input.starts_on)
    .bind(input.ends_on)
    .fetch_one(&mut *conn)
    .await?;
    audit(
        &mut *conn,
        ctx,
        AuditRecord::new("dev.iteration.created")
            .target("dev_iteration", it.id)
            .details(json!({ "name": n })),
    )
    .await?;
    // For workflows (sc-333). Iterations belong to the instance.
    huxley_db::outbox::emit(
        conn,
        huxley_db::outbox::DomainEvent {
            event_type: "iteration.created",
            org_id: None,
            subject_type: "dev_iteration",
            subject_id: it.id,
            payload: json!({
                "iterationId": it.id, "name": it.name, "startsOn": it.starts_on.to_string(),
                "endsOn": it.ends_on.to_string(),
            }),
        },
    )
    .await?;
    Ok(it)
}

pub async fn update_iteration(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &IterationInput,
) -> DevResult<Iteration> {
    let (n, d) = check_iteration(input)?;
    let it: Option<Iteration> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "UPDATE dev_iterations SET name = $2, description = $3, starts_on = $4, ends_on = $5, \
                version = version + 1, updated_at = now() \
          WHERE id = $1 AND ($6::integer IS NULL OR version = $6) RETURNING {ITERATION}"
    )))
    .bind(id)
    .bind(n)
    .bind(d)
    .bind(input.starts_on)
    .bind(input.ends_on)
    .bind(input.version)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(it) = it else {
        iteration(conn, id).await?;
        return Err(DevError::VersionConflict);
    };
    audit(
        &mut *conn,
        ctx,
        AuditRecord::new("dev.iteration.updated")
            .target("dev_iteration", id)
            .details(json!({ "name": n })),
    )
    .await?;
    // For workflows (sc-333). Iterations belong to the instance.
    huxley_db::outbox::emit(
        conn,
        huxley_db::outbox::DomainEvent {
            event_type: "iteration.updated",
            org_id: None,
            subject_type: "dev_iteration",
            subject_id: it.id,
            payload: json!({
                "iterationId": it.id, "name": it.name, "startsOn": it.starts_on.to_string(),
                "endsOn": it.ends_on.to_string(),
            }),
        },
    )
    .await?;
    Ok(it)
}

/// Deletes an iteration; its stories stay, in no iteration.
pub async fn delete_iteration(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> DevResult<()> {
    let gone: Option<String> =
        sqlx::query_scalar("DELETE FROM dev_iterations WHERE id = $1 RETURNING name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let gone = gone.ok_or(DevError::NotFound)?;
    audit(
        conn,
        ctx,
        AuditRecord::new("dev.iteration.deleted")
            .target("dev_iteration", id)
            .details(json!({ "name": gone })),
    )
    .await
}

// ---------- people ----------

/// Someone a story can be owned or requested by.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DevPerson)]
pub struct Person {
    pub id: Uuid,
    pub name: String,
}

/// Active people (not service accounts), by name.
pub async fn people(conn: &mut PgConnection) -> DevResult<Vec<Person>> {
    Ok(sqlx::query_as(
        "SELECT id, display_name AS name FROM users \
          WHERE status = 'active' AND kind = 'human' ORDER BY lower(display_name), id",
    )
    .fetch_all(conn)
    .await?)
}
