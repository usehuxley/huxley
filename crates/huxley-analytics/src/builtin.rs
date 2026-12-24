//! Built-in dashboards as designer dashboards (ADR-134, sc-165).
//!
//! Huxley ships its prebuilt dashboards ([`crate::dashboards::builtin`]) as
//! ordinary items at the root organization: each one-off widget becomes a
//! built-in library widget (`<dashboard>-<cell>`, e.g.
//! `service-desk-open`), and each dashboard a shared dashboard placing them
//! by key. Being stored, they open in the dashboard designer and keep
//! drafts and versions; those who may change dashboards at the root edit
//! them for everyone, and "Reset to Built-In" publishes what Huxley ships
//! again. An organization below the root can have its own version of one
//! (sc-170, `override_of`): whoever looks at a built-in by its key gets the
//! nearest version at or above their organization ([`effective`]). The
//! installing is `huxley_reports::builtin_dashboards`; this is what ships,
//! and how the stored ones are found.

use std::collections::BTreeMap;

use sqlx::PgConnection;
use uuid::Uuid;

use crate::AnalyticsResult;
use crate::dashboards::{self, Cell, Dashboard, DashboardSpec};
use crate::widgets::{Size, WidgetSpec};

/// A library widget Huxley ships.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltinWidget {
    pub key: String,
    pub name: String,
    pub spec: WidgetSpec,
}

/// A dashboard Huxley ships, placing built-in widgets by key.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltinDashboard {
    pub key: String,
    pub name: String,
    pub description: String,
    /// Listed only while this module is on.
    pub module: Option<String>,
    pub spec: DashboardSpec,
}

/// What Huxley ships: the widgets, then the dashboards placing them.
pub fn catalog() -> (Vec<BuiltinWidget>, Vec<BuiltinDashboard>) {
    let mut widgets = Vec::new();
    let mut boards = Vec::new();
    for d in dashboards::builtin() {
        let key = d.key.clone().unwrap_or_else(|| d.id.clone());
        let cells = d
            .spec
            .cells
            .iter()
            .map(|c| {
                let Some(inline) = &c.inline else {
                    return c.clone();
                };
                let widget = format!("{key}-{}", c.id);
                let mut spec = inline.clone();
                spec.size = Some(Size { w: c.w, h: c.h });
                widgets.push(BuiltinWidget {
                    key: widget.clone(),
                    name: c.title.clone().unwrap_or_else(|| c.id.clone()),
                    spec,
                });
                Cell {
                    title: None,
                    widget: Some(widget),
                    inline: None,
                    ..c.clone()
                }
            })
            .collect();
        boards.push(BuiltinDashboard {
            key,
            name: d.name,
            description: d.description.unwrap_or_default(),
            module: d.module,
            spec: DashboardSpec {
                range: d.spec.range,
                cells,
            },
        });
    }
    (widgets, boards)
}

/// The built-in dashboard shipped as `key`.
pub fn dashboard(key: &str) -> Option<BuiltinDashboard> {
    catalog().1.into_iter().find(|d| d.key == key)
}

/// The built-in widget shipped as `key`.
pub fn widget(key: &str) -> Option<BuiltinWidget> {
    catalog().0.into_iter().find(|w| w.key == key)
}

/// The stored built-in dashboards, by name, whoever's scope the
/// transaction has (they're for every dashboard reader). Not resolved.
pub async fn stored(conn: &mut PgConnection) -> AnalyticsResult<Vec<Dashboard>> {
    let prev = dashboards::widen(&mut *conn).await?;
    let found = dashboards::where_(&mut *conn, "d.builtin IS NOT NULL").await;
    dashboards::restore(&mut *conn, prev).await?;
    found
}

/// One stored built-in dashboard, by its id or its built-in key (e.g.
/// `service-desk`), whoever's scope the transaction has. Not resolved.
pub async fn find(conn: &mut PgConnection, id_or_key: &str) -> AnalyticsResult<Option<Dashboard>> {
    let all = stored(conn).await?;
    Ok(all
        .into_iter()
        .find(|d| d.id == id_or_key || d.builtin_key.as_deref() == Some(id_or_key)))
}

/// Built-in dashboards and organizations' versions of them (sc-170), as
/// `{SELECT} … WHERE` continues: `o` is the dashboard's organization.
fn family(clause: &str) -> String {
    format!(
        "{} JOIN organizations o ON o.id = d.org_id \
          WHERE coalesce(d.builtin, d.override_of) IS NOT NULL AND {clause}",
        dashboards::SELECT
    )
}

/// The version of the built-in dashboard `key` that `org_id` sees: the
/// nearest organization's own version at or above it, else the built-in
/// itself (sc-170). Read across organizations. Not resolved.
pub async fn effective(
    conn: &mut PgConnection,
    key: &str,
    org_id: Uuid,
) -> AnalyticsResult<Option<Dashboard>> {
    let prev = dashboards::widen(&mut *conn).await?;
    let found: Result<Option<dashboards::Row>, _> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{} ORDER BY nlevel(o.path) DESC LIMIT 1",
        family(
            "coalesce(d.builtin, d.override_of) = $1 \
             AND o.path @> (SELECT path FROM organizations WHERE id = $2)"
        )
    )))
    .bind(key)
    .bind(org_id)
    .fetch_optional(&mut *conn)
    .await;
    dashboards::restore(&mut *conn, prev).await?;
    Ok(found?.map(Dashboard::from))
}

/// Every built-in dashboard as `org_id` sees it ([`effective`]), by name.
/// Read across organizations. Not resolved.
pub async fn effective_all(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> AnalyticsResult<Vec<Dashboard>> {
    let prev = dashboards::widen(&mut *conn).await?;
    let rows: Result<Vec<dashboards::Row>, _> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{} ORDER BY coalesce(d.builtin, d.override_of), nlevel(o.path) DESC",
        family("o.path @> (SELECT path FROM organizations WHERE id = $1)")
    )))
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await;
    dashboards::restore(&mut *conn, prev).await?;
    let mut seen = std::collections::BTreeSet::new();
    let mut out: Vec<Dashboard> = rows?
        .into_iter()
        .map(Dashboard::from)
        .filter(|d| seen.insert(d.builtin_key.clone().unwrap_or_default()))
        .collect();
    out.sort_by(|a, b| (a.name.to_lowercase(), &a.id).cmp(&(b.name.to_lowercase(), &b.id)));
    Ok(out)
}

/// A built-in dashboard or an organization's version of one, by id,
/// whoever's scope the transaction has. Not resolved.
pub async fn by_id(conn: &mut PgConnection, id: Uuid) -> AnalyticsResult<Option<Dashboard>> {
    let prev = dashboards::widen(&mut *conn).await?;
    let found: Result<Option<dashboards::Row>, _> =
        sqlx::query_as(sqlx::AssertSqlSafe(family("d.id = $1")))
            .bind(id)
            .fetch_optional(&mut *conn)
            .await;
    dashboards::restore(&mut *conn, prev).await?;
    Ok(found?.map(Dashboard::from))
}

/// Organizations' versions of the built-in dashboard `key` in the
/// transaction's scope, by organization name. Not resolved.
pub async fn overrides(conn: &mut PgConnection, key: &str) -> AnalyticsResult<Vec<Dashboard>> {
    let rows: Vec<dashboards::Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{} ORDER BY lower(o.name), d.id",
        family("d.override_of = $1")
    )))
    .bind(key)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(Dashboard::from).collect())
}

/// Every organization's version of a built-in dashboard in the
/// transaction's scope, by name. Not resolved.
pub async fn all_overrides(conn: &mut PgConnection) -> AnalyticsResult<Vec<Dashboard>> {
    dashboards::where_(conn, "d.override_of IS NOT NULL").await
}

/// What a stored built-in has: its id, the spec Huxley last installed, and
/// what's published and drafted now.
#[derive(Debug, Clone)]
pub struct Installed {
    pub id: Uuid,
    pub shipped: Option<serde_json::Value>,
    pub published: Option<serde_json::Value>,
    pub draft: serde_json::Value,
}

impl Installed {
    /// Nobody has changed it since Huxley last installed it.
    pub fn unchanged(&self) -> bool {
        self.shipped.is_some()
            && self.published == self.shipped
            && self.published.as_ref() == Some(&self.draft)
    }
}

/// The stored built-in widgets (`widgets`) or dashboards, by built-in key
/// (read across organizations).
pub async fn installed(
    conn: &mut PgConnection,
    widgets: bool,
) -> AnalyticsResult<BTreeMap<String, Installed>> {
    let query = if widgets {
        "SELECT x.builtin, x.id, x.builtin_spec, v.spec, x.draft FROM widgets x \
           LEFT JOIN widget_versions v ON v.widget_id = x.id AND v.version = x.current_version \
          WHERE x.builtin IS NOT NULL"
    } else {
        "SELECT x.builtin, x.id, x.builtin_spec, v.spec, x.draft FROM dashboards x \
           LEFT JOIN dashboard_versions v ON v.dashboard_id = x.id AND v.version = x.current_version \
          WHERE x.builtin IS NOT NULL"
    };
    let prev = dashboards::widen(&mut *conn).await?;
    #[allow(clippy::type_complexity)]
    let rows: Result<
        Vec<(
            String,
            Uuid,
            Option<serde_json::Value>,
            Option<serde_json::Value>,
            serde_json::Value,
        )>,
        _,
    > = sqlx::query_as(query).fetch_all(&mut *conn).await;
    dashboards::restore(&mut *conn, prev).await?;
    Ok(rows?
        .into_iter()
        .map(|(key, id, shipped, published, draft)| {
            (
                key,
                Installed {
                    id,
                    shipped,
                    published,
                    draft,
                },
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_dashboards_place_built_in_widgets() {
        let (widgets, boards) = catalog();
        let keys: Vec<&str> = widgets.iter().map(|w| w.key.as_str()).collect();
        let mut unique = keys.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), keys.len(), "widget keys are unique");
        assert!(keys.iter().all(|k| dashboards::valid_key(k)), "{keys:?}");
        for d in &boards {
            dashboards::check(&d.spec).unwrap();
            for c in &d.spec.cells {
                if c.panel.is_some() {
                    continue;
                }
                let key = c.widget.as_deref().expect("a library widget");
                let w = widgets.iter().find(|w| w.key == key).expect("shipped");
                assert_eq!(w.spec.size, Some(Size { w: c.w, h: c.h }));
                crate::widgets::check(&w.spec).unwrap();
            }
        }
        let sd = dashboard("service-desk").unwrap();
        assert_eq!(
            sd.spec.cells[0].widget.as_deref(),
            Some("service-desk-open")
        );
        assert_eq!(widget("service-desk-open").unwrap().name, "Open tickets");
    }
}
