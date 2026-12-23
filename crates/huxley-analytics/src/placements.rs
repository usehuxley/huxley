//! Widgets on other pages (ADR-134): a page layout is a grid like a
//! dashboard's, set for a place (client pages, the client portal) at an
//! organization, and found from an organization up. A portal layout places
//! only library widgets published for the portal. The staff home page
//! shows a Home dashboard instead (sc-263, [`crate::home`]).

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dashboards::{self, DashboardSpec};
use crate::{AnalyticsError, AnalyticsResult};

/// Where a layout shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = WidgetPlace)]
pub enum Place {
    /// A client's (company's) page, its widgets limited to that company.
    Company,
    /// The client portal's home page, for the portal account's company.
    Portal,
}

impl Place {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Company => "company",
            Self::Portal => "portal",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "company" => Some(Self::Company),
            "portal" => Some(Self::Portal),
            _ => None,
        }
    }
}

/// A place's layout at an organization.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = WidgetLayout)]
pub struct Layout {
    /// Where it's set (the organization asked about, or one above it).
    pub org_id: Uuid,
    pub org_name: String,
    #[sqlx(try_from = "String")]
    pub place: PlaceText,
    #[sqlx(json)]
    pub spec: DashboardSpec,
    pub updated_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A place read from its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(transparent)]
#[schema(value_type = Place)]
pub struct PlaceText(pub Place);

impl TryFrom<String> for PlaceText {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Place::parse(&value)
            .map(Self)
            .ok_or_else(|| format!("no such place {value:?}"))
    }
}

fn bad(at: impl Into<String>, message: impl Into<String>) -> AnalyticsError {
    AnalyticsError::Invalid(at.into(), message.into())
}

const SELECT: &str = "SELECT l.org_id, o.name AS org_name, l.place, l.spec, l.updated_by, l.updated_at \
       FROM widget_layouts l JOIN organizations o ON o.id = l.org_id";

/// `place`'s layout for `org_id`: its own, or the nearest organization's
/// above it.
pub async fn find(
    conn: &mut PgConnection,
    org_id: Uuid,
    place: Place,
) -> AnalyticsResult<Option<Layout>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE l.place = $2 AND o.path @> (SELECT path FROM organizations WHERE id = $1) \
          ORDER BY nlevel(o.path) DESC LIMIT 1"
    )))
    .bind(org_id)
    .bind(place.as_str())
    .fetch_optional(conn)
    .await?)
}

/// Checks a layout for its place: a dashboard's checks, and for the portal,
/// only library widgets published for it (and text).
///
/// # Errors
/// The first problem, at its path.
pub async fn check(
    conn: &mut PgConnection,
    org_id: Uuid,
    place: Place,
    spec: &DashboardSpec,
) -> AnalyticsResult<()> {
    dashboards::check(spec)?;
    if let Some(i) = spec.cells.iter().position(|c| c.panel.is_some()) {
        return Err(bad(
            format!("cells/{i}/panel"),
            "panels go on dashboards (and Home dashboards), not page layouts",
        ));
    }
    if place == Place::Portal {
        for (i, c) in spec.cells.iter().enumerate() {
            if c.inline.is_some() {
                return Err(bad(
                    format!("cells/{i}/inline"),
                    "the client portal shows only library widgets published for it",
                ));
            }
        }
        let library = dashboards::library(conn, Some(org_id), &spec.widget_keys()).await?;
        dashboards::check_portal(&spec.cells, &library)?;
    }
    Ok(())
}

/// Sets `place`'s layout at `org_id` (for it and the organizations below
/// that set none).
pub async fn set(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    place: Place,
    spec: &DashboardSpec,
) -> AnalyticsResult<()> {
    check(&mut *conn, org_id, place, spec).await?;
    sqlx::query(
        "INSERT INTO widget_layouts (org_id, place, spec, updated_by) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (org_id, place) DO UPDATE SET spec = $3, updated_by = $4, updated_at = now()",
    )
    .bind(org_id)
    .bind(place.as_str())
    .bind(sqlx::types::Json(spec))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("widget_layout.set")
            .org(org_id)
            .details(json!({ "place": place.as_str(), "cells": spec.cells.len() })),
    )
    .await
    .map_err(|e| AnalyticsError::Db(sqlx::Error::Protocol(e.to_string())))?;
    Ok(())
}

/// Takes `place`'s layout at `org_id` away (the one above applies again).
pub async fn clear(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    place: Place,
) -> AnalyticsResult<bool> {
    let gone = sqlx::query("DELETE FROM widget_layouts WHERE org_id = $1 AND place = $2")
        .bind(org_id)
        .bind(place.as_str())
        .execute(&mut *conn)
        .await?
        .rows_affected()
        > 0;
    if gone {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("widget_layout.cleared")
                .org(org_id)
                .details(json!({ "place": place.as_str() })),
        )
        .await
        .map_err(|e| AnalyticsError::Db(sqlx::Error::Protocol(e.to_string())))?;
    }
    Ok(gone)
}

/// The page layouts at `org_id` or below that place the widget `key`:
/// (organization id, organization name, place).
pub async fn widget_uses(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
) -> AnalyticsResult<Vec<(Uuid, String, Place)>> {
    let rows: Vec<(Uuid, String, String, sqlx::types::Json<DashboardSpec>)> = sqlx::query_as(
        "SELECT l.org_id, o.name, l.place, l.spec FROM widget_layouts l \
           JOIN organizations o ON o.id = l.org_id \
          CROSS JOIN (SELECT path FROM organizations WHERE id = $1) p \
          WHERE o.path <@ p.path AND strpos(l.spec::text, $2) > 0 \
          ORDER BY lower(o.name), l.place",
    )
    .bind(org_id)
    .bind(key)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|(_, _, _, spec)| spec.cells.iter().any(|c| c.widget.as_deref() == Some(key)))
        .filter_map(|(id, name, place, _)| Some((id, name, Place::parse(&place)?)))
        .collect())
}
