//! Folders to organize workflows, forms, scripts, datasets, snippets,
//! reports, report blocks, widgets and dashboards: per organization and
//! kind, nestable. An item is in one folder of its kind and organization,
//! or none (unfiled). Personal dashboards stay unfiled.
//!
//! An organization's **System folder** (one per kind) holds the items
//! installed from Huxley's built-in packs (the item's `system` column), each
//! pack's in a subfolder named after it (System / <pack name>). They're made
//! when the first such item is installed. The System folder and its pack
//! subfolders are all system folders: they can't be renamed, moved or
//! deleted, hold nothing but built-in items, and those items can't leave
//! them.

use huxley_core::RequestContext;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::audit::{self, AuditRecord};

pub const SYSTEM_NAME: &str = "System";

/// What a folder holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum FolderKind {
    Workflow,
    Form,
    Script,
    Dataset,
    Snippet,
    Report,
    #[serde(rename = "report_block")]
    ReportBlock,
    Widget,
    Dashboard,
}

impl FolderKind {
    pub const ALL: [Self; 9] = [
        Self::Workflow,
        Self::Form,
        Self::Script,
        Self::Dataset,
        Self::Snippet,
        Self::Report,
        Self::ReportBlock,
        Self::Widget,
        Self::Dashboard,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Workflow => "workflow",
            Self::Form => "form",
            Self::Script => "script",
            Self::Dataset => "dataset",
            Self::Snippet => "snippet",
            Self::Report => "report",
            Self::ReportBlock => "report_block",
            Self::Widget => "widget",
            Self::Dashboard => "dashboard",
        }
    }

    /// The table of the items it holds (each has `org_id`, `folder_id` and
    /// `system`).
    pub(crate) fn table(self) -> &'static str {
        match self {
            Self::Workflow => "workflows",
            Self::Form => "forms",
            Self::Script => "scripts",
            Self::Dataset => "datasets",
            Self::Snippet => "snippets",
            Self::Report => "reports",
            Self::ReportBlock => "report_blocks",
            Self::Widget => "widgets",
            Self::Dashboard => "dashboards",
        }
    }

    /// The items, in messages: "workflows", "forms", ...
    pub fn plural(self) -> &'static str {
        match self {
            Self::ReportBlock => "report blocks",
            other => other.table(),
        }
    }
}

impl TryFrom<String> for FolderKind {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|k| k.as_str() == value)
            .ok_or_else(|| format!("unknown folder kind {value:?}"))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FolderError {
    #[error("folder not found")]
    NotFound,
    /// The workflow, form, script, dataset or snippet to move doesn't exist (here).
    #[error("not found")]
    ItemNotFound,
    #[error("there's already a folder named {0:?} here")]
    Taken(String),
    /// A folder name that's empty or too long.
    #[error("{0}")]
    Invalid(String),
    /// Something a system folder (or its items) can't do, a folder of
    /// another kind or organization, or a move that would loop.
    #[error("{0}")]
    Rule(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl From<crate::DbError> for FolderError {
    fn from(e: crate::DbError) -> Self {
        match e {
            crate::DbError::Sqlx(e) => Self::Db(e),
            other => Self::Db(sqlx::Error::Protocol(other.to_string())),
        }
    }
}

pub type FolderResult<T> = Result<T, FolderError>;

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: Uuid,
    pub org_id: Uuid,
    #[sqlx(try_from = "String")]
    pub kind: FolderKind,
    pub parent_id: Option<Uuid>,
    pub name: String,
    /// The System folder, or a built-in pack's folder inside it: built-in
    /// items, fixed in place.
    pub system: bool,
    /// Items directly in it.
    pub items: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// A folder to make, or a folder's new name and place.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderInput {
    pub name: String,
    /// The folder it's in (none: the top level).
    #[serde(default)]
    pub parent_id: Option<Uuid>,
}

/// The `SELECT` of folders, counting the items directly in each.
const SELECT: &str = "SELECT f.id, f.org_id, f.kind, f.parent_id, f.name, f.system, \
        (CASE f.kind \
            WHEN 'workflow' THEN (SELECT count(*) FROM workflows i WHERE i.folder_id = f.id) \
            WHEN 'form' THEN (SELECT count(*) FROM forms i WHERE i.folder_id = f.id) \
            WHEN 'script' THEN (SELECT count(*) FROM scripts i WHERE i.folder_id = f.id) \
            WHEN 'snippet' THEN (SELECT count(*) FROM snippets i WHERE i.folder_id = f.id) \
            WHEN 'report' THEN (SELECT count(*) FROM reports i WHERE i.folder_id = f.id) \
            WHEN 'report_block' THEN (SELECT count(*) FROM report_blocks i WHERE i.folder_id = f.id) \
            WHEN 'widget' THEN (SELECT count(*) FROM widgets i WHERE i.folder_id = f.id) \
            WHEN 'dashboard' THEN (SELECT count(*) FROM dashboards i WHERE i.folder_id = f.id) \
            ELSE (SELECT count(*) FROM datasets i WHERE i.folder_id = f.id) END) AS items, \
        f.created_at \
   FROM folders f";

fn rule(message: impl Into<String>) -> FolderError {
    FolderError::Rule(message.into())
}

/// Every folder of `kind` visible here (RLS), by organization and name.
pub async fn list(conn: &mut PgConnection, kind: FolderKind) -> FolderResult<Vec<Folder>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE f.kind = $1 ORDER BY f.org_id, f.system DESC, lower(f.name), f.id"
    )))
    .bind(kind.as_str())
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> FolderResult<Folder> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE f.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(FolderError::NotFound)
}

fn clean_name(name: &str) -> FolderResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(FolderError::Invalid(
            "a folder's name is 1 to 100 characters".into(),
        ));
    }
    Ok(name.to_owned())
}

fn taken(name: &str) -> impl FnOnce(sqlx::Error) -> FolderError + '_ {
    move |e| match &e {
        sqlx::Error::Database(d) if d.constraint() == Some("folders_name") => {
            FolderError::Taken(name.to_owned())
        }
        _ => FolderError::Db(e),
    }
}

/// `parent`, checked as a place for a folder or item of `kind` and `org_id`.
async fn place(
    conn: &mut PgConnection,
    kind: FolderKind,
    org_id: Uuid,
    parent: Option<Uuid>,
) -> FolderResult<Option<Folder>> {
    let Some(id) = parent else { return Ok(None) };
    let folder = get(conn, id).await?;
    if folder.kind != kind {
        return Err(rule(format!(
            "that's a folder of {}, not {}",
            folder.kind.plural(),
            kind.plural()
        )));
    }
    if folder.org_id != org_id {
        return Err(rule(
            "a folder can only hold its own organization's folders and items",
        ));
    }
    Ok(Some(folder))
}

fn system_only(kind: FolderKind) -> FolderError {
    rule(format!(
        "the System folder holds only built-in {}",
        kind.plural()
    ))
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    kind: FolderKind,
    org_id: Uuid,
    input: &FolderInput,
) -> FolderResult<Folder> {
    let name = clean_name(&input.name)?;
    if place(&mut *conn, kind, org_id, input.parent_id)
        .await?
        .is_some_and(|p| p.system)
    {
        return Err(system_only(kind));
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO folders (id, org_id, kind, parent_id, name, created_by) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(org_id)
    .bind(kind.as_str())
    .bind(input.parent_id)
    .bind(&name)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await
    .map_err(taken(&name))?;
    let action = format!("{}_folder.created", kind.as_str());
    let target = format!("{}_folder", kind.as_str());
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(&action)
            .org(org_id)
            .target(&target, id)
            .details(json!({ "name": name, "parentId": input.parent_id })),
    )
    .await?;
    get(conn, id).await
}

/// Renames or moves a folder (not a system folder, and not into itself or a
/// folder inside it).
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &FolderInput,
) -> FolderResult<Folder> {
    let current = get(&mut *conn, id).await?;
    if current.system {
        return Err(rule("system folders can't be renamed or moved"));
    }
    let name = clean_name(&input.name)?;
    if let Some(parent) = place(&mut *conn, current.kind, current.org_id, input.parent_id).await? {
        if parent.system {
            return Err(system_only(current.kind));
        }
        let loops: bool = sqlx::query_scalar(
            "WITH RECURSIVE up AS ( \
                 SELECT id, parent_id FROM folders WHERE id = $1 \
                 UNION ALL \
                 SELECT f.id, f.parent_id FROM folders f JOIN up ON f.id = up.parent_id) \
             SELECT EXISTS (SELECT 1 FROM up WHERE id = $2)",
        )
        .bind(parent.id)
        .bind(id)
        .fetch_one(&mut *conn)
        .await?;
        if loops {
            return Err(rule("a folder can't go inside itself"));
        }
    }
    sqlx::query("UPDATE folders SET name = $2, parent_id = $3 WHERE id = $1")
        .bind(id)
        .bind(&name)
        .bind(input.parent_id)
        .execute(&mut *conn)
        .await
        .map_err(taken(&name))?;
    let action = format!("{}_folder.updated", current.kind.as_str());
    let target = format!("{}_folder", current.kind.as_str());
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(&action)
            .org(current.org_id)
            .target(&target, id)
            .details(json!({
                "name": name, "previousName": current.name,
                "parentId": input.parent_id, "previousParentId": current.parent_id,
            })),
    )
    .await?;
    get(conn, id).await
}

/// Deletes a folder (not a system folder). What was in it moves up to its
/// parent; no item is deleted.
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> FolderResult<()> {
    let current = get(&mut *conn, id).await?;
    if current.system {
        return Err(rule("system folders can't be deleted"));
    }
    // A subfolder whose name its new siblings already have gets a suffix.
    let children: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM folders WHERE parent_id = $1 ORDER BY name")
            .bind(id)
            .fetch_all(&mut *conn)
            .await?;
    for (child, name) in children {
        let mut candidate = name.clone();
        for n in 2.. {
            let clash: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM folders WHERE org_id = $1 AND kind = $2 \
                    AND parent_id IS NOT DISTINCT FROM $3 AND lower(name) = lower($4) AND id <> $5)",
            )
            .bind(current.org_id)
            .bind(current.kind.as_str())
            .bind(current.parent_id)
            .bind(&candidate)
            .bind(child)
            .fetch_one(&mut *conn)
            .await?;
            if !clash {
                break;
            }
            candidate = format!("{name} ({n})");
        }
        sqlx::query("UPDATE folders SET parent_id = $2, name = $3 WHERE id = $1")
            .bind(child)
            .bind(current.parent_id)
            .bind(&candidate)
            .execute(&mut *conn)
            .await?;
    }
    let moved = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {} SET folder_id = $2 WHERE folder_id = $1",
        current.kind.table()
    )))
    .bind(id)
    .bind(current.parent_id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    sqlx::query("DELETE FROM folders WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    let action = format!("{}_folder.deleted", current.kind.as_str());
    let target = format!("{}_folder", current.kind.as_str());
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(&action)
            .org(current.org_id)
            .target(&target, id)
            .details(json!({ "name": current.name, "moved": moved })),
    )
    .await?;
    Ok(())
}

/// An item's organization, folder and whether it's built in.
#[derive(Debug, Clone, Copy, sqlx::FromRow)]
pub struct Placement {
    pub org_id: Uuid,
    pub folder_id: Option<Uuid>,
    pub system: bool,
}

/// Where item `id` of `kind` is (RLS applies).
pub async fn placement(
    conn: &mut PgConnection,
    kind: FolderKind,
    id: Uuid,
) -> FolderResult<Placement> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT org_id, folder_id, system FROM {} WHERE id = $1",
        kind.table()
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(FolderError::ItemNotFound)
}

/// Whether item `id` of `kind` is a personal dashboard (its owner's alone:
/// it stays out of folders and engine projects).
pub async fn personal(conn: &mut PgConnection, kind: FolderKind, id: Uuid) -> FolderResult<bool> {
    if kind != FolderKind::Dashboard {
        return Ok(false);
    }
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM dashboards WHERE id = $1 AND owner_user_id IS NOT NULL)",
    )
    .bind(id)
    .fetch_one(conn)
    .await?)
}

/// Moves an item into `folder` (none: unfiled). Built-in items stay in
/// their System folder, which holds nothing else.
pub async fn move_item(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    kind: FolderKind,
    id: Uuid,
    folder: Option<Uuid>,
) -> FolderResult<()> {
    let item = placement(&mut *conn, kind, id).await?;
    if item.folder_id == folder {
        return Ok(());
    }
    let target = place(&mut *conn, kind, item.org_id, folder).await?;
    if item.system {
        return Err(rule(format!(
            "built-in {} stay in their System folder",
            kind.plural()
        )));
    }
    if target.as_ref().is_some_and(|f| f.system) {
        return Err(system_only(kind));
    }
    if personal(&mut *conn, kind, id).await? {
        return Err(rule(
            "personal dashboards stay out of folders: share one first",
        ));
    }
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {} SET folder_id = $2 WHERE id = $1",
        kind.table()
    )))
    .bind(id)
    .bind(folder)
    .execute(&mut *conn)
    .await?;
    let action = format!("{}.moved", kind.as_str());
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(&action)
            .org(item.org_id)
            .target(kind.as_str(), id)
            .details(json!({ "folderId": folder, "previousFolderId": item.folder_id })),
    )
    .await?;
    Ok(())
}

/// The organization's System folder of `kind`, made if it hasn't one.
pub async fn system_folder(
    conn: &mut PgConnection,
    kind: FolderKind,
    org_id: Uuid,
) -> FolderResult<Uuid> {
    sqlx::query(
        "INSERT INTO folders (id, org_id, kind, name, system) VALUES ($1, $2, $3, $4, true) \
         ON CONFLICT (org_id, kind) WHERE system AND parent_id IS NULL DO NOTHING",
    )
    .bind(huxley_core::new_id())
    .bind(org_id)
    .bind(kind.as_str())
    .bind(SYSTEM_NAME)
    .execute(&mut *conn)
    .await?;
    Ok(sqlx::query_scalar(
        "SELECT id FROM folders WHERE org_id = $1 AND kind = $2 AND system AND parent_id IS NULL",
    )
    .bind(org_id)
    .bind(kind.as_str())
    .fetch_one(conn)
    .await?)
}

/// A folder's name from a pack's name: trimmed, at most 100 characters.
fn pack_folder_name(pack_name: &str) -> String {
    clean_name(pack_name).unwrap_or_else(|_| {
        let name: String = pack_name.trim().chars().take(100).collect();
        let name = name.trim();
        if name.is_empty() {
            "Pack".to_owned()
        } else {
            name.to_owned()
        }
    })
}

/// The folder named `name` in `parent` (none: the top level), made if there
/// isn't one; `system` for a built-in pack's folder in System.
async fn folder_named(
    conn: &mut PgConnection,
    kind: FolderKind,
    org_id: Uuid,
    parent: Option<Uuid>,
    name: &str,
    system: bool,
) -> FolderResult<Uuid> {
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM folders WHERE org_id = $1 AND kind = $2 \
            AND parent_id IS NOT DISTINCT FROM $3 AND system = $4 AND lower(name) = lower($5)",
    )
    .bind(org_id)
    .bind(kind.as_str())
    .bind(parent)
    .bind(system)
    .bind(name)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO folders (id, org_id, kind, parent_id, name, system) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(org_id)
    .bind(kind.as_str())
    .bind(parent)
    .bind(name)
    .bind(system)
    .execute(conn)
    .await
    .map_err(taken(name))?;
    Ok(id)
}

/// The top-level folder other packs' items go into (each in a folder named
/// after its pack), so they don't crowd the top level.
pub const PACKS_FOLDER: &str = "Packs";

/// Files an item a pack installed: a built-in pack's in System / <pack name>
/// (for good); another pack's, when it's new, in Packs / <pack name>, made if
/// needed.
pub async fn file_installed(
    conn: &mut PgConnection,
    kind: FolderKind,
    id: Uuid,
    org_id: Uuid,
    built_in: bool,
    pack_name: &str,
    new: bool,
) -> FolderResult<()> {
    let name = pack_folder_name(pack_name);
    let folder = if built_in {
        let system = system_folder(&mut *conn, kind, org_id).await?;
        folder_named(&mut *conn, kind, org_id, Some(system), &name, true).await?
    } else if new {
        let packs = folder_named(&mut *conn, kind, org_id, None, PACKS_FOLDER, false).await?;
        folder_named(&mut *conn, kind, org_id, Some(packs), &name, false).await?
    } else {
        return Ok(());
    };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {} SET folder_id = $2, system = $3 WHERE id = $1",
        kind.table()
    )))
    .bind(id)
    .bind(folder)
    .bind(built_in)
    .execute(conn)
    .await?;
    Ok(())
}
