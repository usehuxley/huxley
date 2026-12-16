//! Generated asset tags: each organization counts its own, and a tag is
//! its prefix (the `numbering.asset_tag_prefix` setting) and the next
//! number, e.g. `ACME-00042`. Numbers a person already typed in are
//! skipped, and a number is never handed out twice, even if its asset's tag
//! is later changed or the asset deleted.

use huxley_core::RequestContext;
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::CmdbResult;
use crate::assets::{self, Asset};

/// A tag as `PREFIX-00042` (at least five digits).
#[must_use]
pub fn format(prefix: &str, number: i64) -> String {
    format!("{prefix}-{number:05}")
}

/// Gives the asset the next tag of its organization's sequence, unless it
/// already has one; `prefix` is the setting's value at its organization.
/// Audited and announced as `asset.updated`.
pub async fn assign(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    prefix: &str,
) -> CmdbResult<Asset> {
    // Lock the row so two printings can't both tag it.
    let current: Option<(Uuid, String)> =
        sqlx::query_as("SELECT org_id, asset_tag FROM assets WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some((org_id, tag)) = current else {
        return Err(crate::CmdbError::NotFound);
    };
    if !tag.is_empty() {
        return assets::get(conn, id).await;
    }
    let tag = loop {
        let number: i64 = sqlx::query_scalar(
            "INSERT INTO asset_tag_counters (org_id, last_number) VALUES ($1, 1) \
             ON CONFLICT (org_id) DO UPDATE SET last_number = asset_tag_counters.last_number + 1 \
             RETURNING last_number",
        )
        .bind(org_id)
        .fetch_one(&mut *conn)
        .await?;
        let candidate = format(prefix, number);
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM assets WHERE org_id = $1 AND lower(asset_tag) = lower($2))",
        )
        .bind(org_id)
        .bind(&candidate)
        .fetch_one(&mut *conn)
        .await?;
        if !taken {
            break candidate;
        }
    };
    sqlx::query(
        "UPDATE assets SET asset_tag = $2, updated_by = $3, updated_at = now(), version = version + 1 \
          WHERE id = $1",
    )
    .bind(id)
    .bind(&tag)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await
    .map_err(assets::tag_taken)?;
    let asset = assets::get(conn, id).await?;
    assets::record(
        conn,
        ctx,
        &asset,
        "asset.updated",
        json!({ "assetTag": tag, "generated": true }),
    )
    .await?;
    Ok(asset)
}

#[cfg(test)]
mod tests {
    #[test]
    fn tags_are_padded_to_five_digits() {
        assert_eq!(super::format("ACME", 42), "ACME-00042");
        assert_eq!(super::format("A", 123_456), "A-123456");
    }
}
