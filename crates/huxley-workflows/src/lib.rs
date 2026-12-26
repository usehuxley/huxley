//! Workflow definitions (design doc §6.1): a draft people edit, and
//! immutable published versions that runs pin to.
//!
//! Drafts may be saved in any state, so the canvas can save work in
//! progress; every read reports the draft's problems as diagnostics.
//! Publishing requires none: structure (`huxley-hwf`) and expressions
//! (`huxley-expr`) both have to check out.

pub mod dependencies;
pub mod integration_usage;
pub mod interface;
pub mod overview;
pub mod triggers;
pub mod usage;
pub mod variable_usage;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::origin::PackOrigin;
use huxley_hwf::Diagnostic;
use serde::Serialize;
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum WorkflowError {
    #[error("workflow not found")]
    NotFound,
    #[error("version not found")]
    VersionNotFound,
    #[error("another workflow in this organization already has the key {0:?}")]
    KeyTaken(String),
    #[error("{0}")]
    InvalidDocument(String),
    /// Publishing (or running) needs a valid document.
    #[error("the workflow has problems")]
    Invalid(Vec<Diagnostic>),
    #[error("the draft changed since revision {0}; reload it and try again")]
    RevisionConflict(i32),
    #[error("the workflow is archived")]
    Archived,
    #[error("the inputs don't match the workflow's input schema")]
    InvalidInputs(Vec<String>),
    /// A run-as identity must be an active service account.
    #[error("runs can only act as an active service account")]
    InvalidRunAs,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub type WorkflowResult<T> = Result<T, WorkflowError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "workflow_status", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum WorkflowStatus {
    Active,
    Archived,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSummary {
    pub id: Uuid,
    pub org_id: Uuid,
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    pub status: WorkflowStatus,
    /// The latest published version, if any.
    pub current_version: Option<i32>,
    /// Increases with every draft save.
    pub revision: i32,
    /// The service account that runs started by a schedule, webhook or
    /// event act as. Manual runs act as whoever started them.
    pub run_as: Option<Uuid>,
    /// That service account's name.
    pub run_as_name: Option<String>,
    /// The folder it's in (none: unfiled).
    pub folder_id: Option<Uuid>,
    /// Its engine project (none: in no project).
    pub project_id: Option<Uuid>,
    /// Installed from a built-in pack: it stays in the System folder.
    pub system: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A workflow with its draft and the draft's problems.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDetail {
    #[serde(flatten)]
    pub summary: WorkflowSummary,
    /// The HWF document being edited.
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub draft: Json,
    /// Problems that would stop the draft being published. Empty when it's ready.
    #[schema(value_type = Vec<DiagnosticView>)]
    pub diagnostics: Vec<Diagnostic>,
    /// The pack the draft came from, if it did.
    pub draft_pack: Option<PackOrigin>,
}

/// A problem with a workflow document, and where it is.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DiagnosticView {
    /// e.g. `spec.steps[2].then[0].id`
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct VersionSummary {
    pub version: i32,
    pub notes: Option<String>,
    pub published_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub published_at: OffsetDateTime,
    /// What changed in the inputs and outputs since the version before.
    #[sqlx(json)]
    pub changes: Vec<interface::Change>,
    /// Some change could break callers that worked with the version before.
    pub breaking: bool,
    /// The pack the published draft came from.
    #[sqlx(json(nullable))]
    pub pack: Option<PackOrigin>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    #[serde(flatten)]
    pub summary: VersionSummary,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub document: Json,
}

/// Every problem with a document: whether it reads as HWF at all, its
/// structure, and its expressions.
pub fn diagnose(expr: &huxley_expr::Engine, document: &Json) -> Vec<Diagnostic> {
    match huxley_hwf::from_value(document.clone()) {
        Ok(workflow) => huxley_expr::check_workflow(expr, &workflow),
        Err(huxley_hwf::HwfError::Invalid(diagnostics)) => diagnostics,
        Err(other) => vec![Diagnostic {
            path: String::new(),
            message: other.to_string(),
        }],
    }
}

/// The key and name a document declares: needed even for a rough draft.
fn identity(document: &Json) -> WorkflowResult<(String, String, Option<String>)> {
    let meta = &document["metadata"];
    let key = meta["key"].as_str().unwrap_or_default().to_owned();
    if !huxley_hwf::is_valid_key(&key) {
        return Err(WorkflowError::InvalidDocument(
            "metadata.key: use lowercase letters, digits and hyphens, starting with a letter"
                .into(),
        ));
    }
    let name = meta["name"].as_str().unwrap_or_default().trim().to_owned();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(WorkflowError::InvalidDocument(
            "metadata.name: 1 to 200 characters".into(),
        ));
    }
    let description = meta["description"].as_str().map(str::to_owned);
    Ok((key, name, description))
}

fn detail(expr: &huxley_expr::Engine, summary: WorkflowSummary, draft: Json) -> WorkflowDetail {
    let diagnostics = diagnose(expr, &draft);
    WorkflowDetail {
        summary,
        draft,
        diagnostics,
        draft_pack: None,
    }
}

/// Workflows visible in the caller's scope, by name.
pub async fn list(conn: &mut PgConnection) -> WorkflowResult<Vec<WorkflowSummary>> {
    Ok(sqlx::query_as(
        "SELECT w.id, w.org_id, w.key, w.name, w.description, w.status, w.current_version, \
                w.revision, w.run_as, u.display_name AS run_as_name, w.folder_id, w.project_id, w.system, w.created_at, w.updated_at \
           FROM workflows w LEFT JOIN users u ON u.id = w.run_as \
          ORDER BY lower(w.name), w.id",
    )
    .fetch_all(conn)
    .await?)
}

pub async fn summary(conn: &mut PgConnection, id: Uuid) -> WorkflowResult<WorkflowSummary> {
    sqlx::query_as(
        "SELECT w.id, w.org_id, w.key, w.name, w.description, w.status, w.current_version, \
                w.revision, w.run_as, u.display_name AS run_as_name, w.folder_id, w.project_id, w.system, w.created_at, w.updated_at \
           FROM workflows w LEFT JOIN users u ON u.id = w.run_as WHERE w.id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(WorkflowError::NotFound)
}

pub async fn get(
    conn: &mut PgConnection,
    expr: &huxley_expr::Engine,
    id: Uuid,
) -> WorkflowResult<WorkflowDetail> {
    let summary = summary(&mut *conn, id).await?;
    let (draft, pack): (Json, Option<sqlx::types::Json<PackOrigin>>) =
        sqlx::query_as("SELECT draft, draft_pack FROM workflows WHERE id = $1")
            .bind(id)
            .fetch_one(conn)
            .await?;
    let mut detail = detail(expr, summary, draft);
    detail.draft_pack = pack.map(|p| p.0);
    Ok(detail)
}

/// Creates a workflow from a (possibly incomplete) draft.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    expr: &huxley_expr::Engine,
    org_id: Uuid,
    document: Json,
) -> WorkflowResult<WorkflowDetail> {
    let (key, name, description) = identity(&document)?;
    let id = huxley_core::new_id();
    let inserted = sqlx::query(
        "INSERT INTO workflows (id, org_id, key, name, description, draft, created_by, updated_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $7) ON CONFLICT (org_id, key) DO NOTHING",
    )
    .bind(id)
    .bind(org_id)
    .bind(&key)
    .bind(&name)
    .bind(&description)
    .bind(&document)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(WorkflowError::KeyTaken(key));
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("workflow.created")
            .org(org_id)
            .target("workflow", id)
            .details(json!({ "key": key, "name": name })),
    )
    .await
    .map_err(db)?;
    get(conn, expr, id).await
}

pub(crate) fn db(e: huxley_db::DbError) -> WorkflowError {
    match e {
        huxley_db::DbError::Sqlx(e) => WorkflowError::Db(e),
        other => WorkflowError::Db(sqlx::Error::Protocol(other.to_string())),
    }
}

/// Replaces the draft, if it is still at `revision`. The key can't change.
pub async fn save_draft(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    expr: &huxley_expr::Engine,
    id: Uuid,
    revision: i32,
    document: Json,
) -> WorkflowResult<WorkflowDetail> {
    let current = summary(&mut *conn, id).await?;
    if current.status == WorkflowStatus::Archived {
        return Err(WorkflowError::Archived);
    }
    let (key, name, description) = identity(&document)?;
    if key != current.key {
        return Err(WorkflowError::InvalidDocument(format!(
            "metadata.key can't change (it is {:?})",
            current.key
        )));
    }
    let updated = sqlx::query(
        "UPDATE workflows SET draft = $3, name = $4, description = $5, updated_by = $6, \
                updated_at = now(), revision = revision + 1, \
                draft_pack = CASE WHEN draft IS DISTINCT FROM $3 \
                                  THEN draft_pack || '{\"edited\": true}' ELSE draft_pack END \
          WHERE id = $1 AND revision = $2",
    )
    .bind(id)
    .bind(revision)
    .bind(&document)
    .bind(&name)
    .bind(&description)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(WorkflowError::RevisionConflict(revision));
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("workflow.draft_saved")
            .org(current.org_id)
            .target("workflow", id)
            .details(json!({ "revision": revision + 1 })),
    )
    .await
    .map_err(db)?;
    get(conn, expr, id).await
}

/// Publishes the draft as the next version. It must have no problems.
pub async fn publish(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    expr: &huxley_expr::Engine,
    id: Uuid,
    notes: Option<&str>,
) -> WorkflowResult<Version> {
    let (org_id, status, draft, current, pack): (
        Uuid,
        WorkflowStatus,
        Json,
        Option<i32>,
        Option<Json>,
    ) = sqlx::query_as(
        "SELECT org_id, status, draft, current_version, draft_pack FROM workflows \
          WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(WorkflowError::NotFound)?;
    if status == WorkflowStatus::Archived {
        return Err(WorkflowError::Archived);
    }
    let diagnostics = diagnose(expr, &draft);
    if !diagnostics.is_empty() {
        return Err(WorkflowError::Invalid(diagnostics));
    }
    let changes = match current {
        Some(v) => interface::compare(&self::version(&mut *conn, id, v).await?.document, &draft),
        None => Vec::new(),
    };
    let breaking = interface::breaking(&changes);
    let version = current.unwrap_or(0) + 1;
    let notes = notes.map(str::trim).filter(|n| !n.is_empty());
    sqlx::query(
        "INSERT INTO workflow_versions (workflow_id, version, org_id, document, notes, published_by, \
                changes, breaking, pack) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(version)
    .bind(org_id)
    .bind(&draft)
    .bind(notes)
    .bind(ctx.actor.id())
    .bind(sqlx::types::Json(&changes))
    .bind(breaking)
    .bind(pack)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE workflows SET current_version = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(version)
        .execute(&mut *conn)
        .await?;
    triggers::sync(&mut *conn, id, org_id, &draft).await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("workflow.published")
            .org(org_id)
            .target("workflow", id)
            .details(json!({ "version": version, "breaking": breaking })),
    )
    .await
    .map_err(db)?;
    self::version(conn, id, version).await
}

/// A published workflow that calls another as a subworkflow, and what a
/// new version of that one would break in it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Caller {
    pub workflow_id: Uuid,
    pub key: String,
    pub name: String,
    pub org_id: Uuid,
    pub org_name: String,
    /// Its published version that makes the call.
    pub version: i32,
    /// What would go wrong in it with the draft published. Only breaking
    /// changes are checked.
    pub problems: Vec<String>,
}

/// What publishing the draft would change for those who use the workflow.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Impact {
    /// The published version the draft is compared with (none: nothing is
    /// published yet, so nothing can break).
    pub against: Option<i32>,
    pub changes: Vec<interface::Change>,
    pub breaking: bool,
    /// Published workflows that call this one by key, in its organization
    /// or one above or below it, that the caller can see.
    pub callers: Vec<Caller>,
}

/// What publishing the draft of `id` would change, and for whom.
pub async fn impact(conn: &mut PgConnection, id: Uuid) -> WorkflowResult<Impact> {
    let draft: Json = sqlx::query_scalar("SELECT draft FROM workflows WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(WorkflowError::NotFound)?;
    impact_of(conn, id, &draft).await
}

/// What publishing `document` as the workflow's next version would change
/// in its inputs and outputs, and whom it breaks (a pack upgrade's review
/// asks this of the pack's document).
pub async fn impact_of(
    conn: &mut PgConnection,
    id: Uuid,
    document: &Json,
) -> WorkflowResult<Impact> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        key: String,
        name: String,
        org_id: Uuid,
        org_name: String,
        version: i32,
        document: Json,
    }
    let draft = document;
    let (org_id, key, current): (Uuid, String, Option<i32>) =
        sqlx::query_as("SELECT org_id, key, current_version FROM workflows WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or(WorkflowError::NotFound)?;
    let changes = match current {
        Some(v) => interface::compare(&version(&mut *conn, id, v).await?.document, draft),
        None => Vec::new(),
    };
    let breaking = interface::breaking(&changes);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT w.id, w.key, w.name, w.org_id, o.name AS org_name, v.version, v.document \
           FROM workflows w \
           JOIN organizations o ON o.id = w.org_id \
           JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version \
          CROSS JOIN (SELECT path FROM organizations WHERE id = $3) t \
          WHERE w.status = 'active' AND w.id <> $1 \
            AND (o.path @> t.path OR o.path <@ t.path) \
            AND jsonb_path_exists(v.document, \
                  '$.** ? (@.type == \"subworkflow\" && @.workflow == $k)', \
                  jsonb_build_object('k', $2::text)) \
          ORDER BY lower(w.name), w.id",
    )
    .bind(id)
    .bind(&key)
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    let breaking_changes: Vec<interface::Change> =
        changes.iter().filter(|c| c.breaking).cloned().collect();
    let callers = rows
        .into_iter()
        .filter(|r| !interface::calls(&r.document, &key).is_empty())
        .map(|r| Caller {
            problems: if breaking {
                interface::problems(&r.document, &key, &breaking_changes, draft)
            } else {
                Vec::new()
            },
            workflow_id: r.id,
            key: r.key,
            name: r.name,
            org_id: r.org_id,
            org_name: r.org_name,
            version: r.version,
        })
        .collect();
    Ok(Impact {
        against: current,
        changes,
        breaking,
        callers,
    })
}

/// Deletes a workflow with its versions and triggers. Its runs stay, no
/// longer linked to it. The caller checks first that nothing uses it
/// (`usage`) and that no run of it is still going (`unfinished_runs`).
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> WorkflowResult<()> {
    let workflow = summary(&mut *conn, id).await?;
    sqlx::query("DELETE FROM workflows WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("workflow.deleted")
            .org(workflow.org_id)
            .target("workflow", id)
            .details(json!({ "key": workflow.key, "name": workflow.name })),
    )
    .await
    .map_err(db)?;
    Ok(())
}

/// How many of the workflow's runs are queued or running.
pub async fn unfinished_runs(conn: &mut PgConnection, id: Uuid) -> WorkflowResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM runs WHERE workflow_id = $1 AND status IN ('queued', 'running')",
    )
    .bind(id)
    .fetch_one(conn)
    .await?)
}

pub async fn versions(conn: &mut PgConnection, id: Uuid) -> WorkflowResult<Vec<VersionSummary>> {
    summary(&mut *conn, id).await?;
    Ok(sqlx::query_as(
        "SELECT version, notes, published_by, published_at, changes, breaking, pack \
           FROM workflow_versions \
          WHERE workflow_id = $1 ORDER BY version DESC",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

pub async fn version(conn: &mut PgConnection, id: Uuid, version: i32) -> WorkflowResult<Version> {
    #[derive(sqlx::FromRow)]
    struct Row {
        #[sqlx(flatten)]
        summary: VersionSummary,
        document: Json,
    }
    let row: Row = sqlx::query_as(
        "SELECT version, notes, published_by, published_at, changes, breaking, pack, document \
           FROM workflow_versions \
          WHERE workflow_id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .fetch_optional(conn)
    .await?
    .ok_or(WorkflowError::VersionNotFound)?;
    Ok(Version {
        summary: row.summary,
        document: row.document,
    })
}

/// Archives (or restores) a workflow. Archived workflows can't be edited,
/// published or run; their history stays.
pub async fn set_archived(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    archived: bool,
) -> WorkflowResult<WorkflowSummary> {
    let status = if archived {
        WorkflowStatus::Archived
    } else {
        WorkflowStatus::Active
    };
    let org: Option<(Uuid,)> = sqlx::query_as(
        "UPDATE workflows SET status = $2, updated_at = now() WHERE id = $1 RETURNING org_id",
    )
    .bind(id)
    .bind(status)
    .fetch_optional(&mut *conn)
    .await?;
    let (org_id,) = org.ok_or(WorkflowError::NotFound)?;
    // Archived workflows don't trigger; restoring brings the published
    // version's triggers back.
    if archived {
        triggers::clear(&mut *conn, id).await?;
    } else {
        let published: Option<(Json,)> = sqlx::query_as(
            "SELECT v.document FROM workflows w \
               JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version \
              WHERE w.id = $1",
        )
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
        if let Some((document,)) = published {
            triggers::sync(&mut *conn, id, org_id, &document).await?;
        }
    }
    let action = if archived {
        "workflow.archived"
    } else {
        "workflow.restored"
    };
    audit::record(
        conn,
        ctx,
        AuditRecord::new(action).org(org_id).target("workflow", id),
    )
    .await
    .map_err(db)?;
    summary(conn, id).await
}

/// Checks run inputs against the document's input schema (if it has one).
pub fn check_inputs(document: &Json, inputs: &Json) -> WorkflowResult<()> {
    let Some(schema) = document["spec"].get("inputs").filter(|s| !s.is_null()) else {
        return Ok(());
    };
    let validator = jsonschema::validator_for(schema).map_err(|e| {
        WorkflowError::InvalidDocument(format!("spec.inputs isn't a valid JSON Schema: {e}"))
    })?;
    let problems: Vec<String> = validator
        .iter_errors(inputs)
        .map(|e| {
            let at = e.instance_path().to_string();
            if at.is_empty() {
                e.to_string()
            } else {
                format!("{at}: {e}")
            }
        })
        .take(20)
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(WorkflowError::InvalidInputs(problems))
    }
}

/// `inputs` with the default of each top-level input the workflow declares
/// (`spec.inputs.properties.*.default`) that they don't give, for runs that
/// start on their own (schedules), as a run started by hand gets them.
pub fn with_input_defaults(document: &Json, inputs: Json) -> Json {
    let Some(properties) = document["spec"]["inputs"]["properties"].as_object() else {
        return inputs;
    };
    let mut inputs = match inputs {
        Json::Object(map) => map,
        Json::Null => serde_json::Map::new(),
        other => return other,
    };
    for (name, property) in properties {
        if let Some(default) = property.get("default")
            && !inputs.contains_key(name)
        {
            inputs.insert(name.clone(), default.clone());
        }
    }
    Json::Object(inputs)
}

/// Sets (or clears) the service account that triggered runs act as. The
/// caller checks the actor may hand out that identity.
pub async fn set_run_as(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    account: Option<Uuid>,
) -> WorkflowResult<WorkflowSummary> {
    if let Some(account) = account {
        let ok: Option<(bool,)> = sqlx::query_as(
            "SELECT status = 'active' FROM users WHERE id = $1 AND kind = 'service'",
        )
        .bind(account)
        .fetch_optional(&mut *conn)
        .await?;
        if !matches!(ok, Some((true,))) {
            return Err(WorkflowError::InvalidRunAs);
        }
    }
    let before: Option<(Uuid, Option<Uuid>)> =
        sqlx::query_as("SELECT org_id, run_as FROM workflows WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org_id, previous) = before.ok_or(WorkflowError::NotFound)?;
    sqlx::query("UPDATE workflows SET run_as = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(account)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("workflow.run_as_changed")
            .org(org_id)
            .target("workflow", id)
            .details(json!({ "before": { "runAs": previous }, "after": { "runAs": account } })),
    )
    .await
    .map_err(db)?;
    summary(conn, id).await
}

/// Who a run started by one of the workflow's triggers acts as: `Ok(None)`
/// when no run-as account is set, `Err` with a reason when the account set
/// can't be used (it was disabled), in which case no run should start.
pub async fn trigger_actor(
    conn: &mut PgConnection,
    workflow_id: Uuid,
) -> WorkflowResult<Result<Option<Uuid>, String>> {
    let row: Option<(Option<Uuid>, Option<bool>)> = sqlx::query_as(
        "SELECT w.run_as, u.status = 'active' \
           FROM workflows w LEFT JOIN users u ON u.id = w.run_as WHERE w.id = $1",
    )
    .bind(workflow_id)
    .fetch_optional(conn)
    .await?;
    Ok(match row.ok_or(WorkflowError::NotFound)? {
        (None, _) => Ok(None),
        (Some(account), Some(true)) => Ok(Some(account)),
        (Some(account), _) => Err(format!(
            "the workflow's run-as service account {account} is disabled"
        )),
    })
}

#[cfg(test)]
mod input_default_tests {
    use super::with_input_defaults;
    use serde_json::json;

    #[test]
    fn defaults_fill_what_isnt_given() {
        let document = json!({ "spec": { "inputs": { "type": "object", "properties": {
            "days": { "type": "integer", "default": 30 },
            "team": { "type": "string" },
            "kind": { "type": "string", "default": "all" },
        } } } });
        assert_eq!(
            with_input_defaults(&document, json!({ "kind": "some" })),
            json!({ "days": 30, "kind": "some" })
        );
        assert_eq!(
            with_input_defaults(&document, json!(null)),
            json!({ "days": 30, "kind": "all" })
        );
        assert_eq!(
            with_input_defaults(&json!({ "spec": {} }), json!({ "a": 1 })),
            json!({ "a": 1 })
        );
    }
}
