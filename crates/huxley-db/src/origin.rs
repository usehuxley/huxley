//! Where a version of something came from: the pack that installed it
//! (ADR-114). Versions record it in a nullable `pack` column.

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

/// The pack a version came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackOrigin {
    /// The pack's key, e.g. `usehuxley/m365-onboarding`.
    pub key: String,
    pub name: String,
    /// The pack's version (semver).
    pub version: String,
    /// Changed here after the pack installed it (workflow drafts only).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edited: bool,
}

/// The kinds of versioned things a pack installs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Versioned {
    Form,
    Script,
    Snippet,
    Integration,
    Report,
    ReportBlock,
    Widget,
    Dashboard,
}

impl Versioned {
    fn tables(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Form => ("forms", "form_versions", "form_id"),
            Self::Script => ("scripts", "script_versions", "script_id"),
            Self::Snippet => ("snippets", "snippet_versions", "snippet_id"),
            Self::Integration => ("integrations", "integration_versions", "integration_id"),
            Self::Report => ("reports", "report_versions", "report_id"),
            Self::ReportBlock => ("report_blocks", "report_block_versions", "block_id"),
            Self::Widget => ("widgets", "widget_versions", "widget_id"),
            Self::Dashboard => ("dashboards", "dashboard_versions", "dashboard_id"),
        }
    }

    /// The item's current version.
    pub async fn current(self, conn: &mut PgConnection, id: Uuid) -> sqlx::Result<Option<i32>> {
        let (items, _, _) = self.tables();
        // None also when nothing is published yet.
        let found: Option<Option<i32>> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT current_version FROM {items} WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(conn)
        .await?;
        Ok(found.flatten())
    }

    /// Records that the item's current version came from `origin`.
    pub async fn stamp(
        self,
        conn: &mut PgConnection,
        id: Uuid,
        origin: &PackOrigin,
    ) -> sqlx::Result<()> {
        let (items, versions, fk) = self.tables();
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {versions} v SET pack = $2 FROM {items} i \
              WHERE i.id = $1 AND v.{fk} = i.id AND v.version = i.current_version"
        )))
        .bind(id)
        .bind(sqlx::types::Json(origin))
        .execute(conn)
        .await?;
        Ok(())
    }

    /// Where the item's current version came from, if a pack.
    pub async fn origin(
        self,
        conn: &mut PgConnection,
        id: Uuid,
    ) -> sqlx::Result<Option<PackOrigin>> {
        let (items, versions, fk) = self.tables();
        let pack: Option<Option<sqlx::types::Json<PackOrigin>>> =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT v.pack FROM {items} i JOIN {versions} v \
                   ON v.{fk} = i.id AND v.version = i.current_version WHERE i.id = $1"
            )))
            .bind(id)
            .fetch_optional(conn)
            .await?;
        Ok(pack.flatten().map(|p| p.0))
    }
}

impl Versioned {
    /// Someone saved a version of the item after `pack_key` last installed
    /// one: some version came from the pack, but the current one didn't.
    /// Items installed before versions recorded their pack say no.
    pub async fn changed_since_install(
        self,
        conn: &mut PgConnection,
        id: Uuid,
        pack_key: &str,
    ) -> sqlx::Result<bool> {
        let (items, versions, fk) = self.tables();
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT EXISTS (SELECT 1 FROM {versions} WHERE {fk} = $1 AND pack->>'key' = $2) \
                AND NOT EXISTS (SELECT 1 FROM {items} i JOIN {versions} v \
                                  ON v.{fk} = i.id AND v.version = i.current_version \
                                 WHERE i.id = $1 AND v.pack->>'key' = $2)"
        )))
        .bind(id)
        .bind(pack_key)
        .fetch_one(conn)
        .await
    }
}

/// Someone changed the workflow's draft after `pack_key` installed it.
pub async fn workflow_changed_since_install(
    conn: &mut PgConnection,
    id: Uuid,
    pack_key: &str,
) -> sqlx::Result<bool> {
    let changed: Option<bool> = sqlx::query_scalar(
        "SELECT draft_pack->>'key' = $2 AND coalesce((draft_pack->>'edited')::boolean, false) \
           FROM workflows WHERE id = $1",
    )
    .bind(id)
    .bind(pack_key)
    .fetch_optional(conn)
    .await?
    .flatten();
    Ok(changed.unwrap_or(false))
}

/// Forgets a deleted item in the records of the packs that installed it
/// (`kind` as packs name it, e.g. `workflows`), so installing the pack again
/// makes it anew and upgrading it doesn't look for it.
pub async fn forget_installed(
    conn: &mut PgConnection,
    org_id: Uuid,
    kind: &str,
    key: &str,
    id: Uuid,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE pack_installs \
            SET items = jsonb_set(items, ARRAY[$2], (items -> $2) - $3), \
                item_tags = item_tags - ($2 || '/' || $3) \
          WHERE org_id = $1 AND items -> $2 ->> $3 = $4::text",
    )
    .bind(org_id)
    .bind(kind)
    .bind(key)
    .bind(id)
    .execute(conn)
    .await?;
    Ok(())
}
