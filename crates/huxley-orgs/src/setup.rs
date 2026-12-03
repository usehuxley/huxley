//! First-run setup (ADR-119). A new instance's first owner is taken through
//! a wizard: their name and a new password (the account step), then the
//! company name, modules and packs. Setup is complete once they finish it;
//! instances set up before the wizard existed count as complete. Run in
//! system scope after the caller's permission check.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::Serialize;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::OrgResult;

/// Where first-run setup is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SetupState {
    /// When the account step was done: the owner set their name and
    /// changed the password they were given.
    #[serde(with = "time::serde::rfc3339::option")]
    pub account_done_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
}

impl SetupState {
    pub fn is_complete(&self) -> bool {
        self.completed_at.is_some()
    }
}

/// The instance's setup state (none yet: nothing done).
pub async fn state(conn: &mut PgConnection) -> OrgResult<SetupState> {
    Ok(
        sqlx::query_as("SELECT account_done_at, completed_at FROM instance_setup")
            .fetch_optional(conn)
            .await?
            .unwrap_or_default(),
    )
}

/// Records the account step, done by `user`.
pub async fn account_done(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    user: Uuid,
) -> OrgResult<()> {
    sqlx::query(
        "INSERT INTO instance_setup (account_done_by, account_done_at) VALUES ($1, now()) \
         ON CONFLICT (id) DO UPDATE SET account_done_by = $1, account_done_at = now()",
    )
    .bind(user)
    .execute(&mut *conn)
    .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("instance.setup_account").target("user", user),
    )
    .await?;
    Ok(())
}

/// Marks setup complete, by `user` (none: done from the command line).
pub async fn complete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    user: Option<Uuid>,
) -> OrgResult<()> {
    sqlx::query(
        "INSERT INTO instance_setup (completed_by, completed_at) VALUES ($1, now()) \
         ON CONFLICT (id) DO UPDATE SET completed_by = $1, completed_at = now()",
    )
    .bind(user)
    .execute(&mut *conn)
    .await?;
    let mut record = AuditRecord::new("instance.setup_completed");
    if let Some(user) = user {
        record = record.target("user", user);
    }
    audit::record(conn, ctx, record).await?;
    Ok(())
}
