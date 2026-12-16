//! Deleting the engine's library items (workflows, forms, scripts and
//! snippets): what every kind checks before it goes, and what it tidies up
//! after. An item something still uses is refused, naming what uses it;
//! built-in items come back with their pack, so they stay.

use http::StatusCode;
use huxley_workflows::dependencies::Kind;
use huxley_workflows::usage::{self, ItemUse};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::workflow_routes::map_workflow;
use crate::{ApiError, ApiResult};

/// The item to delete.
pub(crate) struct Target<'a> {
    pub kind: Kind,
    /// e.g. "workflow", for messages.
    pub noun: &'static str,
    pub id: Uuid,
    pub org_id: Uuid,
    pub key: &'a str,
    pub system: bool,
}

/// Refuses a built-in item, or one something uses (`also`: what else the
/// kind found that stops it, e.g. the forms that start a workflow).
pub(crate) async fn check(
    conn: &mut PgConnection,
    target: &Target<'_>,
    also: Vec<ItemUse>,
) -> ApiResult<()> {
    if target.system {
        return Err(ApiError::conflict(format!(
            "Built-in {}s can't be deleted: they come with a built-in pack.",
            target.noun
        )));
    }
    let mut used = also;
    used.extend(
        usage::uses(conn, target.kind, target.org_id, target.key, target.id)
            .await
            .map_err(map_workflow)?,
    );
    if used.is_empty() {
        return Ok(());
    }
    Err(ApiError::new(StatusCode::CONFLICT, "in-use", "In use")
        .with_detail(format!(
            "This {} can't be deleted while it's used. {}",
            target.noun,
            usage::describe(&used)
        ))
        .with_used_by(used))
}

/// After deleting: the packs that installed it forget it.
pub(crate) async fn forget(conn: &mut PgConnection, target: &Target<'_>) -> ApiResult<()> {
    huxley_db::origin::forget_installed(
        conn,
        target.org_id,
        target.kind.pack_kind(),
        target.key,
        target.id,
    )
    .await
    .map_err(|e| ApiError::internal(&e))
}
