//! Dashboards (design doc §8.12, ADR-134): a grid of cells (library widgets
//! by key, one-off widgets and text) with the range it opens with, kept as
//! a draft and published versions. Shared dashboards belong to an
//! organization (for it and those below); personal ones to their owner.
//! Prebuilt dashboards are defined here, in code, and can be copied to
//! change them.

use std::collections::BTreeMap;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::query::{QuerySpec, ranges};
use crate::widgets::{self, Chart, Visual, WidgetSpec};
use crate::{AnalyticsError, AnalyticsResult};

/// Most widget and text cells a dashboard (or a page layout) may have.
pub const MAX_CELLS: usize = 40;
/// Most panel cells a dashboard may have, on top of [`MAX_CELLS`]
/// (sc-284): a home layout that already had 40 cells became a Home
/// dashboard with the panels added (migration 371).
pub const MAX_PANELS: usize = 12;
/// Grid columns.
pub const COLUMNS: u8 = 12;
/// The lowest row a cell may start at.
pub const MAX_ROW: u16 = 400;

/// How a widget shows its numbers (a placed widget's chart, for exports).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Viz {
    /// One number.
    Number,
    Table,
    Bar,
    Line,
    Area,
    Pie,
    Code,
}

impl From<Chart> for Viz {
    fn from(c: Chart) -> Self {
        match c {
            Chart::Number => Self::Number,
            Chart::Table => Self::Table,
            Chart::Bar => Self::Bar,
            Chart::Line => Self::Line,
            Chart::Area => Self::Area,
            Chart::Pie => Self::Pie,
            Chart::Code => Self::Code,
        }
    }
}

/// A placed widget, resolved: what exports, emails and the portal run, in
/// reading order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Widget {
    /// The cell's id.
    pub id: String,
    pub title: String,
    pub viz: Viz,
    pub spec: QuerySpec,
    /// Grid columns, 1 to 12.
    pub width: u8,
    /// Ignore the page's range (e.g. "open now").
    pub fixed_range: bool,
    /// The whole widget (visual and all).
    #[serde(skip)]
    pub widget: Option<WidgetSpec>,
}

/// Text on a dashboard: a heading and plain paragraphs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextCell {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    /// Paragraphs, separated by blank lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

/// A live panel of the web app (sc-263): each person's own work, drawn by
/// the page, not an analytics query. Home dashboards are made of them (the
/// built-in `home` dashboard), and any staff dashboard can place them.
/// They don't show in the client portal, and exports leave them out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[schema(as = DashboardPanel)]
pub enum Panel {
    /// Four numbers: tickets needing you, assigned to you, unassigned in
    /// your queues and teams, and approvals waiting on you (service desk).
    WorkSummary,
    /// Your open tickets, what needs you first (service desk).
    NeedsYou,
    /// Workflow approvals waiting on you.
    Approvals,
    /// Workflow runs you started lately.
    MyRuns,
    /// Where to go first: shown to those without the service desk.
    GetStarted,
    /// Links (bookmarks) meant for your teams.
    Links,
}

/// A cell of the grid: at column `x` (0 to 11) and row `y`, `w` columns
/// wide and `h` rows high, holding exactly one of a library widget (by
/// key), a one-off widget, text, or a panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DashboardCell)]
pub struct Cell {
    /// Unique in the layout.
    pub id: String,
    pub x: u8,
    pub y: u16,
    pub w: u8,
    pub h: u8,
    /// The widget's title here (a one-off widget's, or a library widget's
    /// instead of its name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A library widget's key, found from the dashboard's organization up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget: Option<String>,
    /// A one-off widget, saved with the dashboard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline: Option<WidgetSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<TextCell>,
    /// A live panel of the web app (each viewer's own work).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<Panel>,
}

fn default_range() -> String {
    "last_30_days".into()
}

/// A dashboard's spec: the range it opens with and its grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DashboardSpec {
    #[serde(default = "default_range")]
    pub range: String,
    #[serde(default)]
    pub cells: Vec<Cell>,
}

impl Default for DashboardSpec {
    fn default() -> Self {
        Self {
            range: default_range(),
            cells: Vec::new(),
        }
    }
}

impl DashboardSpec {
    /// The library widgets its cells place.
    pub fn widget_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.cells.iter().filter_map(|c| c.widget.clone()).collect();
        keys.sort();
        keys.dedup();
        keys
    }

    /// Its cells in reading order (row, then column).
    pub fn reading_order(&self) -> Vec<&Cell> {
        let mut cells: Vec<&Cell> = self.cells.iter().collect();
        cells.sort_by_key(|c| (c.y, c.x));
        cells
    }
}

/// A library widget a layout places: its published version.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryWidget {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub version: i32,
    pub spec: WidgetSpec,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)] // flags people see
pub struct Dashboard {
    /// A uuid (a built-in dashboard in code, before it's stored: its key).
    pub id: String,
    /// How packs and Git sync name it (stored dashboards).
    pub key: Option<String>,
    pub org_id: Option<Uuid>,
    pub owner_user_id: Option<Uuid>,
    pub name: String,
    pub description: Option<String>,
    /// What people see: the published version.
    pub spec: DashboardSpec,
    /// The draft, for those who may change it.
    pub draft: Option<DashboardSpec>,
    pub current_version: Option<i32>,
    /// The draft's revision (send it back when saving the draft).
    pub revision: i32,
    /// The draft differs from the published version.
    pub draft_changed: bool,
    /// The library widgets the published spec and the draft place, by key
    /// (those not found are left out: their cells show as unavailable).
    pub library: BTreeMap<String, LibraryWidget>,
    /// Shipped with Huxley (stored at the root organization, ADR-134):
    /// it can't be deleted, and can be reset to what Huxley ships.
    pub builtin: bool,
    /// A built-in dashboard's key as Huxley ships it (e.g. `service-desk`),
    /// on the built-in itself and on organizations' versions of it.
    pub builtin_key: Option<String>,
    /// A built-in dashboard's published version differs from what Huxley
    /// ships (set by the API).
    pub builtin_changed: bool,
    /// An organization's own version of a built-in dashboard (sc-170): it
    /// shows instead of the built-in at its organization and below.
    pub customized: bool,
    /// An organization's version made from an older built-in: Huxley ships
    /// a newer one (set by the API). Resetting it takes the newer one.
    pub builtin_update: bool,
    /// Its organization's name.
    pub org_name: Option<String>,
    /// A built-in dashboard's versions for organizations that you can see
    /// (set by the API when one dashboard is asked for).
    pub overrides: Vec<DashboardOverride>,
    /// Shown in the client portal (shared dashboards only).
    pub portal: bool,
    /// Who sees a shared dashboard: members of these teams or holders of
    /// these roles (both empty: everyone who can see dashboards there).
    pub audience_teams: Vec<Uuid>,
    pub audience_roles: Vec<Uuid>,
    /// The folder it's in (shared dashboards only).
    pub folder_id: Option<Uuid>,
    /// The engine project it's in (shared dashboards only).
    pub project_id: Option<Uuid>,
    /// Kept in its System folder: a built-in dashboard, or one from a
    /// built-in pack. It doesn't join projects.
    pub system: bool,
    pub created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
    /// The published spec's widgets, resolved ([`resolve`]), in reading
    /// order: what exports and emails run.
    #[serde(skip)]
    pub widgets: Vec<Widget>,
    /// A built-in dashboard's module: it's listed only while that's on.
    #[serde(skip)]
    pub module: Option<String>,
    /// What Huxley shipped when it was installed (a built-in) or made (an
    /// organization's version).
    #[serde(skip)]
    pub installed_spec: Option<Json>,
}

/// An organization's own version of a built-in dashboard.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DashboardOverride {
    /// The version's dashboard id.
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
}

impl Dashboard {
    /// The range it opens with.
    pub fn range(&self) -> &str {
        &self.spec.range
    }
}

/// A new dashboard: its name and description, and maybe a spec (else an
/// empty grid). It's published as version 1 at once.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DashboardInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub spec: Option<DashboardSpec>,
}

/// A dashboard's name, description and where it shows (not versioned).
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DashboardDetails {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Show it in the client portal (a shared dashboard only).
    #[serde(default)]
    pub portal: Option<bool>,
    /// Share a personal dashboard with its organization (changing it then
    /// needs `dashboard:manage`).
    #[serde(default)]
    pub shared: Option<bool>,
}

/// A draft to save.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DashboardDraft {
    /// The revision the edit started from: if the draft has been saved
    /// since, nothing is saved (409).
    pub revision: i32,
    pub spec: DashboardSpec,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DashboardVersion {
    pub version: i32,
    pub notes: Option<String>,
    pub created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[sqlx(json(nullable))]
    pub pack: Option<huxley_db::origin::PackOrigin>,
}

fn bad(at: impl Into<String>, message: impl Into<String>) -> AnalyticsError {
    AnalyticsError::Invalid(at.into(), message.into())
}

fn audit_err(e: impl std::fmt::Display) -> AnalyticsError {
    AnalyticsError::Db(sqlx::Error::Protocol(e.to_string()))
}

/// Whether `key` is a library key: lowercase letters, digits and hyphens,
/// starting with a letter.
pub fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn check_name(name: &str, description: Option<&str>) -> AnalyticsResult<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(bad("name", "1 to 100 characters"));
    }
    if description.is_some_and(|d| d.chars().count() > 500) {
        return Err(bad("description", "at most 500 characters"));
    }
    Ok(())
}

/// Checks a grid's cells: ids, places (inside the 12 columns, not
/// overlapping), and what each holds. Paths start `cells/<i>`.
///
/// # Errors
/// The first problem, at its path.
pub fn check_cells(cells: &[Cell]) -> AnalyticsResult<()> {
    let panels = cells.iter().filter(|c| c.panel.is_some()).count();
    if cells.len() - panels > MAX_CELLS {
        return Err(bad(
            "cells",
            format!("at most {MAX_CELLS} widget and text cells"),
        ));
    }
    if panels > MAX_PANELS {
        return Err(bad("cells", format!("at most {MAX_PANELS} panels")));
    }
    let mut ids: Vec<&str> = Vec::new();
    for (i, c) in cells.iter().enumerate() {
        let at = format!("cells/{i}");
        if c.id.is_empty() || c.id.len() > 40 || ids.contains(&c.id.as_str()) {
            return Err(bad(
                format!("{at}/id"),
                "a unique id of up to 40 characters",
            ));
        }
        ids.push(&c.id);
        if !(1..=COLUMNS).contains(&c.w) || c.x >= COLUMNS || c.x + c.w > COLUMNS {
            return Err(bad(
                format!("{at}/w"),
                "inside the grid's 12 columns (x from 0, x + w at most 12)",
            ));
        }
        if !(1..=12).contains(&c.h) || c.y > MAX_ROW {
            return Err(bad(
                format!("{at}/h"),
                "1 to 12 rows high, starting by row 400",
            ));
        }
        if let Some(o) = cells[..i].iter().position(|o| {
            c.x < o.x + o.w
                && o.x < c.x + c.w
                && c.y < o.y + u16::from(o.h)
                && o.y < c.y + u16::from(c.h)
        }) {
            return Err(bad(
                format!("{at}/x"),
                format!("it overlaps cell {o} ({})", cells[o].id),
            ));
        }
        let held = [
            c.widget.is_some(),
            c.inline.is_some(),
            c.text.is_some(),
            c.panel.is_some(),
        ]
        .into_iter()
        .filter(|b| *b)
        .count();
        if held != 1 {
            return Err(bad(
                at,
                "a cell holds one of: a library widget, a one-off widget, text or a panel",
            ));
        }
        if let Some(t) = &c.title
            && (t.trim().is_empty() || t.chars().count() > 100)
        {
            return Err(bad(format!("{at}/title"), "1 to 100 characters"));
        }
        if let Some(key) = &c.widget
            && !valid_key(key)
        {
            return Err(bad(format!("{at}/widget"), "a widget's key"));
        }
        if let Some(spec) = &c.inline {
            if c.title.is_none() {
                return Err(bad(format!("{at}/title"), "a one-off widget needs a title"));
            }
            widgets::check(spec).map_err(|e| match e {
                AnalyticsError::Invalid(field, message) => {
                    bad(format!("{at}/inline/{field}"), message)
                }
                other => other,
            })?;
        }
        if let Some(t) = &c.text {
            if t.heading.as_ref().is_some_and(|h| h.chars().count() > 200) {
                return Err(bad(format!("{at}/text/heading"), "at most 200 characters"));
            }
            if t.body.as_ref().is_some_and(|b| b.chars().count() > 4000) {
                return Err(bad(format!("{at}/text/body"), "at most 4,000 characters"));
            }
        }
    }
    Ok(())
}

/// Checks a dashboard's spec: its range and its cells.
///
/// # Errors
/// The first problem, at its path.
pub fn check(spec: &DashboardSpec) -> AnalyticsResult<()> {
    if !ranges().any(|r| r == spec.range) {
        return Err(bad(
            "range",
            format!("one of {}", ranges().collect::<Vec<_>>().join(", ")),
        ));
    }
    check_cells(&spec.cells)
}

/// Checks the cells can show in the client portal: library widgets
/// published for it (`library`: what they resolve to), and one-off widgets
/// over the portal's sources.
///
/// # Errors
/// The first cell that can't, at its path.
pub fn check_portal(
    cells: &[Cell],
    library: &BTreeMap<String, LibraryWidget>,
) -> AnalyticsResult<()> {
    for (i, c) in cells.iter().enumerate() {
        if c.panel.is_some() {
            return Err(bad(
                format!("cells/{i}/panel"),
                "panels show only on staff pages, not in the client portal",
            ));
        }
        if let Some(key) = &c.widget {
            match library.get(key) {
                Some(w) if w.spec.portal && widgets::check_portal(&w.spec.query.source).is_ok() => {
                }
                Some(_) => {
                    return Err(bad(
                        format!("cells/{i}/widget"),
                        format!("the widget {key} isn't published for the client portal"),
                    ));
                }
                None => {
                    return Err(bad(
                        format!("cells/{i}/widget"),
                        format!("there's no published widget {key} here"),
                    ));
                }
            }
        }
        if let Some(spec) = &c.inline {
            widgets::check_portal(&spec.query.source)
                .map_err(|m| bad(format!("cells/{i}/inline/query/source"), m))?;
        }
    }
    Ok(())
}

/// Widens the transaction's scope to every organization, returning the
/// scope it had: a library at an organization is placed by those below it,
/// which may not see it (the published versions are read, nothing else).
pub async fn widen(conn: &mut PgConnection) -> AnalyticsResult<Option<String>> {
    let prev: Option<String> =
        sqlx::query_scalar("SELECT current_setting('huxley.org_scope', true)")
            .fetch_one(&mut *conn)
            .await?;
    sqlx::query("SELECT set_config('huxley.org_scope', '*', true)")
        .execute(conn)
        .await?;
    Ok(prev)
}

/// Puts back the scope [`widen`] returned.
pub async fn restore(conn: &mut PgConnection, prev: Option<String>) -> AnalyticsResult<()> {
    sqlx::query("SELECT set_config('huxley.org_scope', $1, true)")
        .bind(prev.unwrap_or_default())
        .execute(conn)
        .await?;
    Ok(())
}

/// The library widgets `keys` refer to from `org_id`: each the published
/// version of the nearest at the organization or above it (not archived).
pub async fn library(
    conn: &mut PgConnection,
    org_id: Option<Uuid>,
    keys: &[String],
) -> AnalyticsResult<BTreeMap<String, LibraryWidget>> {
    let mut out = BTreeMap::new();
    let Some(org_id) = org_id else {
        return Ok(out);
    };
    if keys.is_empty() {
        return Ok(out);
    }
    let prev = widen(&mut *conn).await?;
    let rows: Vec<(String, Uuid, String, i32, Json)> = sqlx::query_as(
        "SELECT DISTINCT ON (w.key) w.key, w.id, w.name, w.current_version, v.spec \
           FROM widgets w JOIN organizations o ON o.id = w.org_id \
           JOIN widget_versions v ON v.widget_id = w.id AND v.version = w.current_version \
          WHERE w.key = ANY($1) AND NOT w.archived \
            AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
          ORDER BY w.key, nlevel(o.path) DESC",
    )
    .bind(keys)
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    restore(conn, prev).await?;
    for (key, id, name, version, spec) in rows {
        if let Ok(spec) = serde_json::from_value::<WidgetSpec>(spec) {
            out.insert(
                key.clone(),
                LibraryWidget {
                    id,
                    key,
                    name,
                    version,
                    spec,
                },
            );
        }
    }
    Ok(out)
}

/// Every library widget `org_id` can place: the published version of the
/// nearest of each key at the organization or above it, by name.
pub async fn available(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> AnalyticsResult<Vec<LibraryWidget>> {
    let prev = widen(&mut *conn).await?;
    let rows: Vec<(String, Uuid, String, i32, Json)> = sqlx::query_as(
        "SELECT DISTINCT ON (w.key) w.key, w.id, w.name, w.current_version, v.spec \
           FROM widgets w JOIN organizations o ON o.id = w.org_id \
           JOIN widget_versions v ON v.widget_id = w.id AND v.version = w.current_version \
          WHERE NOT w.archived AND o.path @> (SELECT path FROM organizations WHERE id = $1) \
          ORDER BY w.key, nlevel(o.path) DESC",
    )
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    restore(conn, prev).await?;
    let mut out: Vec<LibraryWidget> = rows
        .into_iter()
        .filter_map(|(key, id, name, version, spec)| {
            Some(LibraryWidget {
                id,
                key,
                name,
                version,
                spec: serde_json::from_value(spec).ok()?,
            })
        })
        .collect();
    out.sort_by_key(|w| w.name.to_lowercase());
    Ok(out)
}

/// A layout's widgets, resolved against `library`, in reading order (text
/// and widgets not found are left out).
pub fn placed(cells: &[Cell], library: &BTreeMap<String, LibraryWidget>) -> Vec<Widget> {
    let mut sorted: Vec<&Cell> = cells.iter().collect();
    sorted.sort_by_key(|c| (c.y, c.x));
    sorted
        .into_iter()
        .filter_map(|c| {
            let (title, spec) = match (&c.widget, &c.inline) {
                (Some(key), _) => {
                    let w = library.get(key)?;
                    (
                        c.title.clone().unwrap_or_else(|| w.name.clone()),
                        w.spec.clone(),
                    )
                }
                (None, Some(spec)) => (c.title.clone().unwrap_or_default(), spec.clone()),
                _ => return None,
            };
            Some(Widget {
                id: c.id.clone(),
                title,
                viz: spec.visual.chart.into(),
                spec: spec.query.clone(),
                width: c.w,
                fixed_range: spec.fixed_range,
                widget: Some(spec),
            })
        })
        .collect()
}

/// Finds the library widgets a dashboard's published spec and draft place,
/// and resolves its widgets for exports.
pub async fn resolve(conn: &mut PgConnection, d: &mut Dashboard) -> AnalyticsResult<()> {
    let mut keys = d.spec.widget_keys();
    if let Some(draft) = &d.draft {
        keys.extend(draft.widget_keys());
        keys.sort();
        keys.dedup();
    }
    d.library = library(conn, d.org_id, &keys).await?;
    d.widgets = placed(&d.spec.cells, &d.library);
    Ok(())
}

#[derive(sqlx::FromRow)]
pub(crate) struct Row {
    id: Uuid,
    key: String,
    org_id: Uuid,
    owner_user_id: Option<Uuid>,
    name: String,
    description: Option<String>,
    published: Option<sqlx::types::Json<DashboardSpec>>,
    draft: sqlx::types::Json<DashboardSpec>,
    current_version: Option<i32>,
    revision: i32,
    draft_changed: bool,
    portal: bool,
    audience_teams: Vec<Uuid>,
    audience_roles: Vec<Uuid>,
    folder_id: Option<Uuid>,
    project_id: Option<Uuid>,
    system: bool,
    created_by: Option<Uuid>,
    updated_at: OffsetDateTime,
    builtin: Option<String>,
    module: Option<String>,
    override_of: Option<String>,
    builtin_spec: Option<Json>,
    org_name: Option<String>,
}

impl From<Row> for Dashboard {
    fn from(r: Row) -> Self {
        let draft = r.draft.0;
        Self {
            id: r.id.to_string(),
            key: Some(r.key),
            org_id: Some(r.org_id),
            owner_user_id: r.owner_user_id,
            name: r.name,
            description: r.description,
            spec: r.published.map_or_else(|| draft.clone(), |p| p.0),
            draft: Some(draft),
            current_version: r.current_version,
            revision: r.revision,
            draft_changed: r.draft_changed,
            library: BTreeMap::new(),
            builtin: r.builtin.is_some(),
            customized: r.override_of.is_some(),
            builtin_key: r.builtin.or(r.override_of),
            builtin_changed: false,
            builtin_update: false,
            org_name: r.org_name,
            overrides: Vec::new(),
            installed_spec: r.builtin_spec,
            portal: r.portal,
            audience_teams: r.audience_teams,
            audience_roles: r.audience_roles,
            folder_id: r.folder_id,
            project_id: r.project_id,
            system: r.system,
            created_by: r.created_by,
            updated_at: Some(r.updated_at),
            widgets: Vec::new(),
            module: r.module,
        }
    }
}

pub(crate) const SELECT: &str = "SELECT d.id, d.key, d.org_id, d.owner_user_id, d.name, d.description, \
       v.spec AS published, d.draft, d.current_version, d.revision, \
       (d.current_version IS NULL OR d.draft IS DISTINCT FROM v.spec) AS draft_changed, \
       d.portal, d.audience_teams, d.audience_roles, d.folder_id, d.project_id, d.system, \
       d.created_by, d.updated_at, d.builtin, d.module, d.override_of, d.builtin_spec, \
       (SELECT name FROM organizations WHERE id = d.org_id) AS org_name \
  FROM dashboards d \
  LEFT JOIN dashboard_versions v ON v.dashboard_id = d.id AND v.version = d.current_version";

/// Who is looking: to show them shared dashboards meant for them.
#[derive(Debug, Clone, Default)]
pub struct Viewer {
    pub user: Uuid,
    /// Holds `dashboard:manage`: sees every shared dashboard in scope.
    pub manager: bool,
    pub teams: Vec<Uuid>,
    pub roles: Vec<Uuid>,
}

impl Viewer {
    /// `user`'s teams and roles (read across organizations).
    pub async fn load(conn: &mut PgConnection, user: Uuid, manager: bool) -> AnalyticsResult<Self> {
        let teams = sqlx::query_scalar("SELECT team_id FROM team_members WHERE user_id = $1")
            .bind(user)
            .fetch_all(&mut *conn)
            .await?;
        let roles =
            sqlx::query_scalar("SELECT DISTINCT role_id FROM role_assignments WHERE user_id = $1")
                .bind(user)
                .fetch_all(&mut *conn)
                .await?;
        Ok(Self {
            user,
            manager,
            teams,
            roles,
        })
    }
}

/// Your own, and shared ones meant for you (`$1` user, `$2` manager, `$3`
/// teams, `$4` roles).
const VISIBLE: &str = "(d.owner_user_id = $1 OR (d.owner_user_id IS NULL AND ($2 OR d.created_by = $1 \
     OR (cardinality(d.audience_teams) = 0 AND cardinality(d.audience_roles) = 0) \
     OR d.audience_teams && $3 OR d.audience_roles && $4)))";

/// Stored dashboards matching `clause` (over `d`), by name (not
/// resolved).
pub(crate) async fn where_(
    conn: &mut PgConnection,
    clause: &str,
) -> AnalyticsResult<Vec<Dashboard>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE {clause} ORDER BY lower(d.name), d.id"
    )))
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(Dashboard::from).collect())
}

/// Shared dashboards in the transaction's scope meant for `viewer`, and
/// their own, by name (not resolved). Built-in ones and organizations'
/// versions of them aren't here: they're for everyone
/// ([`crate::builtin::effective_all`]).
pub async fn list(conn: &mut PgConnection, viewer: &Viewer) -> AnalyticsResult<Vec<Dashboard>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE {VISIBLE} AND d.builtin IS NULL AND d.override_of IS NULL \
          ORDER BY lower(d.name), d.id"
    )))
    .bind(viewer.user)
    .bind(viewer.manager)
    .bind(&viewer.teams)
    .bind(&viewer.roles)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(Dashboard::from).collect())
}

/// One stored dashboard, if `viewer` may see it (not resolved).
pub async fn get(
    conn: &mut PgConnection,
    viewer: &Viewer,
    id: Uuid,
) -> AnalyticsResult<Option<Dashboard>> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE d.id = $5 AND {VISIBLE}"
    )))
    .bind(viewer.user)
    .bind(viewer.manager)
    .bind(&viewer.teams)
    .bind(&viewer.roles)
    .bind(id)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(Dashboard::from))
}

/// One stored dashboard, whoever it's for (not resolved).
pub async fn get_any(conn: &mut PgConnection, id: Uuid) -> AnalyticsResult<Option<Dashboard>> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE d.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?;
    Ok(row.map(Dashboard::from))
}

/// A shared dashboard of `org_id` by key (not resolved). An organization's
/// version of a built-in isn't found this way: packs and Git sync never
/// change one.
pub async fn by_key(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
) -> AnalyticsResult<Option<Dashboard>> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE d.org_id = $1 AND d.key = $2 AND d.override_of IS NULL"
    )))
    .bind(org_id)
    .bind(key)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(Dashboard::from))
}

/// A key for `name` that `org_id` hasn't used.
///
/// # Errors
/// The database's.
pub async fn free_key(
    conn: &mut PgConnection,
    org_id: Uuid,
    name: &str,
) -> AnalyticsResult<String> {
    let mut slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if !slug.starts_with(|c: char| c.is_ascii_lowercase()) {
        format!("d-{slug}")
            .trim_end_matches('-')
            .clone_into(&mut slug);
    }
    slug.truncate(48);
    let slug = slug.trim_end_matches('-').to_owned();
    let taken: Vec<String> =
        sqlx::query_scalar("SELECT key FROM dashboards WHERE org_id = $1 AND key LIKE $2 || '%'")
            .bind(org_id)
            .bind(&slug)
            .fetch_all(conn)
            .await?;
    if !taken.contains(&slug) {
        return Ok(slug);
    }
    // One of these is free: there are fewer taken keys than candidates.
    Ok((2..=taken.len() + 2)
        .map(|n| format!("{slug}-{n}"))
        .find(|k| !taken.contains(k))
        .unwrap_or(slug))
}

fn clean(description: Option<&str>) -> Option<&str> {
    description.map(str::trim).filter(|d| !d.is_empty())
}

/// Adds a dashboard at `org_id` (personal to `owner`, or shared) and
/// publishes it as version 1. `key` is given by packs (else made from the
/// name).
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    owner: Option<Uuid>,
    key: Option<&str>,
    input: &DashboardInput,
) -> AnalyticsResult<Dashboard> {
    check_name(&input.name, input.description.as_deref())?;
    let spec = input.spec.clone().unwrap_or_default();
    check(&spec)?;
    let key = match key {
        Some(k) if valid_key(k) => k.to_owned(),
        Some(_) => return Err(bad("key", "lowercase letters, digits and hyphens")),
        None => free_key(&mut *conn, org_id, &input.name).await?,
    };
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO dashboards (id, org_id, owner_user_id, key, name, description, draft, current_version, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, 1, $8)",
    )
    .bind(id)
    .bind(org_id)
    .bind(owner)
    .bind(&key)
    .bind(input.name.trim())
    .bind(clean(input.description.as_deref()))
    .bind(sqlx::types::Json(&spec))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.constraint() == Some("dashboards_org_key") => {
            bad("key", format!("another dashboard here has the key {key}"))
        }
        _ => AnalyticsError::Db(e),
    })?;
    sqlx::query(
        "INSERT INTO dashboard_versions (dashboard_id, version, org_id, spec, created_by) VALUES ($1, 1, $2, $3, $4)",
    )
    .bind(id)
    .bind(org_id)
    .bind(sqlx::types::Json(&spec))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("dashboard.created")
            .org(org_id)
            .target("dashboard", id)
            .details(json!({ "name": input.name.trim(), "personal": owner.is_some() })),
    )
    .await
    .map_err(audit_err)?;
    get_any(conn, id)
        .await?
        .ok_or_else(|| AnalyticsError::Db(sqlx::Error::RowNotFound))
}

/// Saves the draft, if it's still at `revision`. `Ok(None)`: someone saved
/// it meanwhile (or there's no such dashboard).
pub async fn save_draft(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &DashboardDraft,
) -> AnalyticsResult<Option<Dashboard>> {
    check(&input.spec)?;
    let org: Option<Uuid> = sqlx::query_scalar(
        "UPDATE dashboards SET draft = $3, revision = revision + 1, updated_at = now() \
          WHERE id = $1 AND revision = $2 RETURNING org_id",
    )
    .bind(id)
    .bind(input.revision)
    .bind(sqlx::types::Json(&input.spec))
    .fetch_optional(&mut *conn)
    .await?;
    let Some(org) = org else { return Ok(None) };
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("dashboard.draft_saved")
            .org(org)
            .target("dashboard", id)
            .details(json!({ "revision": input.revision + 1 })),
    )
    .await
    .map_err(audit_err)?;
    get_any(conn, id).await
}

/// Publishes the draft as the next version (refused when it's the
/// published version already). A dashboard in the client portal can only
/// publish what the portal may show.
pub async fn publish(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    notes: Option<&str>,
) -> AnalyticsResult<Option<Dashboard>> {
    let Some(mut d) = get_any(&mut *conn, id).await? else {
        return Ok(None);
    };
    let draft = d.draft.clone().unwrap_or_default();
    check(&draft)?;
    if !d.draft_changed {
        return Err(bad(
            "draft",
            format!(
                "nothing to publish: the draft is version {}",
                d.current_version.unwrap_or(0)
            ),
        ));
    }
    if d.portal {
        resolve(&mut *conn, &mut d).await?;
        check_portal(&draft.cells, &d.library)?;
    }
    let org_id = d
        .org_id
        .ok_or_else(|| bad("dashboard", "not a stored dashboard"))?;
    let version = d.current_version.unwrap_or(0) + 1;
    sqlx::query(
        "INSERT INTO dashboard_versions (dashboard_id, version, org_id, spec, notes, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(version)
    .bind(org_id)
    .bind(sqlx::types::Json(&draft))
    .bind(clean(notes))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE dashboards SET current_version = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(version)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("dashboard.version_published")
            .org(org_id)
            .target("dashboard", id)
            .details(json!({ "version": version })),
    )
    .await
    .map_err(audit_err)?;
    get_any(conn, id).await
}

/// Makes `spec` the draft and publishes it, unless it's the published
/// version already (packs and approvals carry whole specs).
pub async fn publish_spec(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    spec: &DashboardSpec,
    notes: Option<&str>,
) -> AnalyticsResult<Option<Dashboard>> {
    let Some(d) = get_any(&mut *conn, id).await? else {
        return Ok(None);
    };
    if d.current_version.is_some() && d.spec == *spec && !d.draft_changed {
        return Ok(Some(d));
    }
    let draft = DashboardDraft {
        revision: d.revision,
        spec: spec.clone(),
    };
    if save_draft(&mut *conn, ctx, id, &draft).await?.is_none() {
        return Ok(None);
    }
    let now = get_any(&mut *conn, id).await?;
    if now.as_ref().is_some_and(|d| !d.draft_changed) {
        return Ok(now);
    }
    publish(conn, ctx, id, notes).await
}

/// Renames it, describes it, and shows it in the client portal or not.
/// Turning the portal on checks the published version can show there.
pub async fn update_details(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &DashboardDetails,
) -> AnalyticsResult<Option<Dashboard>> {
    check_name(&input.name, input.description.as_deref())?;
    let Some(mut d) = get_any(&mut *conn, id).await? else {
        return Ok(None);
    };
    let portal = input.portal.unwrap_or(d.portal);
    if portal && !d.portal {
        if d.owner_user_id.is_some() && input.shared != Some(true) {
            return Err(bad(
                "portal",
                "only a shared dashboard can be shown in the client portal",
            ));
        }
        resolve(&mut *conn, &mut d).await?;
        check_portal(&d.spec.cells, &d.library)?;
    }
    sqlx::query(
        "UPDATE dashboards SET name = $2, description = $3, portal = $4, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(input.name.trim())
    .bind(clean(input.description.as_deref()))
    .bind(portal)
    .execute(&mut *conn)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.constraint() == Some("dashboards_portal_shared") => bad(
            "portal",
            "only a shared dashboard can be shown in the client portal",
        ),
        _ => AnalyticsError::Db(e),
    })?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("dashboard.updated")
            .org(d.org_id.unwrap_or_default())
            .target("dashboard", id),
    )
    .await
    .map_err(audit_err)?;
    get_any(conn, id).await
}

/// Every published version of a dashboard, newest first.
pub async fn versions(conn: &mut PgConnection, id: Uuid) -> AnalyticsResult<Vec<DashboardVersion>> {
    Ok(sqlx::query_as(
        "SELECT version, notes, created_by, created_at, pack FROM dashboard_versions \
          WHERE dashboard_id = $1 ORDER BY version DESC",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// One version's spec.
pub async fn version_spec(
    conn: &mut PgConnection,
    id: Uuid,
    version: i32,
) -> AnalyticsResult<Option<DashboardSpec>> {
    let spec: Option<sqlx::types::Json<DashboardSpec>> = sqlx::query_scalar(
        "SELECT spec FROM dashboard_versions WHERE dashboard_id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .fetch_optional(conn)
    .await?;
    Ok(spec.map(|s| s.0))
}

/// Makes a personal dashboard shared at its organization.
pub async fn share(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> AnalyticsResult<()> {
    let org: Option<Uuid> = sqlx::query_scalar(
        "UPDATE dashboards SET owner_user_id = NULL, updated_at = now() WHERE id = $1 AND owner_user_id IS NOT NULL \
         RETURNING org_id",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(org) = org {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("dashboard.shared")
                .org(org)
                .target("dashboard", id),
        )
        .await
        .map_err(audit_err)?;
    }
    Ok(())
}

pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> AnalyticsResult<bool> {
    let org: Option<Uuid> =
        sqlx::query_scalar("DELETE FROM dashboards WHERE id = $1 RETURNING org_id")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    if let Some(org) = org {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("dashboard.deleted")
                .org(org)
                .target("dashboard", id),
        )
        .await
        .map_err(audit_err)?;
    }
    Ok(org.is_some())
}

/// The dashboards and page layouts at `org_id` or below whose draft or
/// published spec places the widget `key`: (kind, id, key, name, org name,
/// published).
pub async fn widget_uses(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
) -> AnalyticsResult<Vec<(String, Uuid, String, String, String, bool)>> {
    #[derive(sqlx::FromRow)]
    struct Use {
        id: Uuid,
        key: String,
        name: String,
        org_name: String,
        draft: sqlx::types::Json<DashboardSpec>,
        published: Option<sqlx::types::Json<DashboardSpec>>,
    }
    let rows: Vec<Use> = sqlx::query_as(
        "SELECT d.id, d.key, d.name, o.name AS org_name, d.draft, v.spec AS published \
           FROM dashboards d JOIN organizations o ON o.id = d.org_id \
           LEFT JOIN dashboard_versions v ON v.dashboard_id = d.id AND v.version = d.current_version \
          CROSS JOIN (SELECT path FROM organizations WHERE id = $1) p \
          WHERE o.path <@ p.path AND (strpos(d.draft::text, $2) > 0 OR strpos(v.spec::text, $2) > 0) \
          ORDER BY lower(d.name), d.id",
    )
    .bind(org_id)
    .bind(key)
    .fetch_all(conn)
    .await?;
    let places = |s: &DashboardSpec| s.cells.iter().any(|c| c.widget.as_deref() == Some(key));
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            let published = r.published.as_ref().is_some_and(|p| places(&p.0));
            (published || places(&r.draft.0)).then(|| {
                (
                    "dashboard".to_owned(),
                    r.id,
                    r.key,
                    r.name,
                    r.org_name,
                    published,
                )
            })
        })
        .collect())
}

/// Cells laid out in rows by width, as the converted dashboards were:
/// numbers 2 rows high, the rest 4.
fn flow(widgets: &[Widget]) -> Vec<Cell> {
    let (mut x, mut y, mut row_h) = (0u8, 0u16, 0u8);
    widgets
        .iter()
        .map(|w| {
            let spec = w.widget.clone().expect("a prebuilt widget");
            let h = if w.viz == Viz::Number { 2 } else { 4 };
            if x + w.width > COLUMNS {
                y += u16::from(row_h);
                x = 0;
                row_h = 0;
            }
            let cell = Cell {
                id: w.id.clone(),
                x,
                y,
                w: w.width,
                h,
                title: Some(w.title.clone()),
                widget: None,
                inline: Some(spec),
                text: None,
                panel: None,
            };
            x += w.width;
            row_h = row_h.max(h);
            cell
        })
        .collect()
}

fn widget(
    id: &str,
    title: &str,
    viz: Viz,
    width: u8,
    fixed_range: bool,
    spec: serde_json::Value,
) -> Widget {
    let query: QuerySpec = serde_json::from_value(spec).expect("a valid prebuilt widget");
    let chart = match viz {
        Viz::Number => Chart::Number,
        Viz::Table => Chart::Table,
        Viz::Bar => Chart::Bar,
        Viz::Line => Chart::Line,
        Viz::Area => Chart::Area,
        Viz::Pie => Chart::Pie,
        Viz::Code => Chart::Code,
    };
    let full = WidgetSpec {
        query: query.clone(),
        fixed_range,
        visual: Visual::of(chart),
        size: None,
        portal: false,
    };
    Widget {
        id: id.into(),
        title: title.into(),
        viz,
        spec: query,
        width,
        fixed_range,
        widget: Some(full),
    }
}

fn prebuilt(key: &str, name: &str, description: &str, widgets: Vec<Widget>) -> Dashboard {
    let spec = DashboardSpec {
        range: default_range(),
        cells: flow(&widgets),
    };
    Dashboard {
        id: key.into(),
        key: Some(key.into()),
        org_id: None,
        owner_user_id: None,
        name: name.into(),
        description: Some(description.into()),
        spec,
        draft: None,
        current_version: Some(1),
        revision: 1,
        draft_changed: false,
        library: BTreeMap::new(),
        builtin: true,
        builtin_key: Some(key.into()),
        builtin_changed: false,
        customized: false,
        builtin_update: false,
        org_name: None,
        overrides: Vec::new(),
        portal: false,
        audience_teams: Vec::new(),
        audience_roles: Vec::new(),
        folder_id: None,
        project_id: None,
        system: true,
        created_by: None,
        updated_at: None,
        widgets,
        module: None,
        installed_spec: None,
    }
}

/// The prebuilt dashboards.
#[allow(clippy::too_many_lines)]
pub fn builtin() -> Vec<Dashboard> {
    let count = json!([{ "fn": "count" }]);
    let hours = json!([{ "fn": "sum", "field": "hours" }]);
    let open = json!([{ "field": "open", "op": "eq", "value": true }]);
    vec![
        prebuilt(
            "service-desk",
            "Service desk overview",
            "What's open, where it sits, and what's coming in.",
            vec![
                widget(
                    "open",
                    "Open tickets",
                    Viz::Number,
                    3,
                    true,
                    json!({ "source": "tickets", "measures": count, "filters": open }),
                ),
                widget(
                    "new",
                    "Tickets raised",
                    Viz::Number,
                    3,
                    false,
                    json!({ "source": "tickets", "measures": count }),
                ),
                widget(
                    "resolved",
                    "Tickets resolved",
                    Viz::Number,
                    3,
                    false,
                    json!({ "source": "tickets", "measures": count,
                "filters": [{ "field": "resolved_at", "op": "not_null" }] }),
                ),
                widget(
                    "response",
                    "Average minutes to first response",
                    Viz::Number,
                    3,
                    false,
                    json!({ "source": "tickets",
                "measures": [{ "fn": "avg", "field": "response_minutes" }] }),
                ),
                widget(
                    "per-day",
                    "Tickets raised per day",
                    Viz::Line,
                    12,
                    false,
                    json!({ "source": "tickets", "measures": count,
                "dimensions": [{ "field": "created_at", "granularity": "day" }], "limit": 400 }),
                ),
                widget(
                    "by-queue",
                    "Open by queue",
                    Viz::Bar,
                    6,
                    true,
                    json!({ "source": "tickets", "measures": count,
                "dimensions": [{ "field": "queue" }], "filters": open, "limit": 12 }),
                ),
                widget(
                    "by-priority",
                    "Open by priority",
                    Viz::Bar,
                    6,
                    true,
                    json!({ "source": "tickets", "measures": count,
                "dimensions": [{ "field": "priority" }], "filters": open, "sort": [{ "by": "priority" }] }),
                ),
                widget(
                    "by-assignee",
                    "Open by assignee",
                    Viz::Table,
                    12,
                    true,
                    json!({ "source": "tickets", "measures": count,
                "dimensions": [{ "field": "assignee" }], "filters": open, "limit": 25 }),
                ),
            ],
        ),
        prebuilt(
            "csat",
            "Customer satisfaction",
            "How requesters rate resolved tickets, and who's rated well.",
            vec![
                widget(
                    "score",
                    "Satisfaction %",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "csat",
                "measures": [{ "fn": "avg", "field": "satisfaction" }] }),
                ),
                widget(
                    "answers",
                    "Answers",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "csat", "measures": count,
                "filters": [{ "field": "answered", "op": "eq", "value": true }] }),
                ),
                widget(
                    "sent",
                    "Surveys sent",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "csat", "measures": count }),
                ),
                widget(
                    "by-week",
                    "Satisfaction % by week",
                    Viz::Line,
                    12,
                    false,
                    json!({ "source": "csat",
                "measures": [{ "fn": "avg", "field": "satisfaction" }],
                "dimensions": [{ "field": "responded_at", "granularity": "week" }],
                "filters": [{ "field": "answered", "op": "eq", "value": true }], "limit": 60 }),
                ),
                widget(
                    "by-tech",
                    "Satisfaction % by technician",
                    Viz::Bar,
                    6,
                    false,
                    json!({ "source": "csat",
                "measures": [{ "fn": "avg", "field": "satisfaction" }, { "fn": "count" }],
                "dimensions": [{ "field": "technician" }],
                "filters": [{ "field": "answered", "op": "eq", "value": true }], "limit": 20 }),
                ),
                widget(
                    "by-client",
                    "Satisfaction % by client",
                    Viz::Table,
                    6,
                    false,
                    json!({ "source": "csat",
                "measures": [{ "fn": "avg", "field": "satisfaction" }, { "fn": "count" }],
                "dimensions": [{ "field": "client" }],
                "filters": [{ "field": "answered", "op": "eq", "value": true }], "limit": 50 }),
                ),
            ],
        ),
        prebuilt(
            "nps",
            "Net promoter score",
            "How likely your clients' people are to recommend you, and who's unhappy.",
            vec![
                widget(
                    "score",
                    "NPS",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "nps", "measures": [{ "fn": "avg", "field": "nps" }] }),
                ),
                widget(
                    "answers",
                    "Answers",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "nps", "measures": count,
                "filters": [{ "field": "answered", "op": "eq", "value": true }] }),
                ),
                widget(
                    "asked",
                    "Asked",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "nps", "measures": count }),
                ),
                widget(
                    "mix",
                    "Promoters, passives and detractors",
                    Viz::Pie,
                    6,
                    false,
                    json!({ "source": "nps", "measures": count,
                "dimensions": [{ "field": "category" }], "filters": [{ "field": "answered", "op": "eq", "value": true }] }),
                ),
                widget(
                    "by-client",
                    "NPS by client",
                    Viz::Table,
                    6,
                    false,
                    json!({ "source": "nps",
                "measures": [{ "fn": "avg", "field": "nps" }, { "fn": "count" }], "dimensions": [{ "field": "client" }],
                "filters": [{ "field": "answered", "op": "eq", "value": true }], "limit": 50 }),
                ),
            ],
        ),
        prebuilt(
            "sla",
            "SLA performance",
            "Whether first responses and resolutions met their targets.",
            vec![
                widget(
                    "response-met",
                    "First responses on time",
                    Viz::Pie,
                    6,
                    false,
                    json!({ "source": "tickets", "measures": count,
                "dimensions": [{ "field": "response_met" }], "filters": [{ "field": "response_met", "op": "not_null" }] }),
                ),
                widget(
                    "resolution-met",
                    "Resolutions on time",
                    Viz::Pie,
                    6,
                    false,
                    json!({ "source": "tickets", "measures": count,
                "dimensions": [{ "field": "resolution_met" }], "filters": [{ "field": "resolution_met", "op": "not_null" }] }),
                ),
                widget(
                    "hours-by-priority",
                    "Average hours to resolve, by priority",
                    Viz::Bar,
                    6,
                    false,
                    json!({ "source": "tickets",
                "measures": [{ "fn": "avg", "field": "resolution_hours" }], "dimensions": [{ "field": "priority" }],
                "filters": [{ "field": "resolved_at", "op": "not_null" }], "sort": [{ "by": "priority" }] }),
                ),
                widget(
                    "missed-by-queue",
                    "Missed resolutions by queue",
                    Viz::Bar,
                    6,
                    false,
                    json!({ "source": "tickets", "measures": count,
                "dimensions": [{ "field": "queue" }], "filters": [{ "field": "resolution_met", "op": "eq", "value": false }], "limit": 12 }),
                ),
            ],
        ),
        prebuilt(
            "utilization",
            "Technician utilization",
            "Hours logged by each technician, and how much is billable.",
            vec![
                widget(
                    "hours",
                    "Hours logged",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "time_entries", "measures": hours }),
                ),
                widget(
                    "billable",
                    "Billable hours",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "time_entries", "measures": hours,
                "filters": [{ "field": "billable", "op": "eq", "value": true }] }),
                ),
                widget(
                    "people",
                    "Technicians logging time",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "time_entries",
                "measures": [{ "fn": "count_distinct", "field": "technician" }] }),
                ),
                widget(
                    "by-tech",
                    "Hours by technician, billable or not",
                    Viz::Bar,
                    12,
                    false,
                    json!({ "source": "time_entries", "measures": hours,
                "dimensions": [{ "field": "technician" }, { "field": "billable" }], "limit": 60 }),
                ),
                widget(
                    "per-week",
                    "Hours per week",
                    Viz::Area,
                    12,
                    false,
                    json!({ "source": "time_entries", "measures": hours,
                "dimensions": [{ "field": "worked_on", "granularity": "week" }], "limit": 60 }),
                ),
            ],
        ),
        prebuilt(
            "clients",
            "Client overview",
            "Tickets, time and assets across your clients.",
            vec![
                widget(
                    "open-by-client",
                    "Open tickets by client",
                    Viz::Bar,
                    6,
                    true,
                    json!({ "source": "tickets", "measures": count,
                "dimensions": [{ "field": "client" }], "filters": open, "limit": 15 }),
                ),
                widget(
                    "hours-by-client",
                    "Hours by client",
                    Viz::Bar,
                    6,
                    false,
                    json!({ "source": "time_entries", "measures": hours,
                "dimensions": [{ "field": "client" }], "limit": 15 }),
                ),
                widget(
                    "assets-by-client",
                    "Assets by client",
                    Viz::Table,
                    12,
                    true,
                    json!({ "source": "assets", "measures": count,
                "dimensions": [{ "field": "client" }], "filters": [{ "field": "status", "op": "not_in", "value": ["retired", "disposed"] }], "limit": 50 }),
                ),
            ],
        ),
        prebuilt(
            "time",
            "Time and utilization",
            "Billable and non-billable hours by client, work type and technician.",
            vec![
                widget(
                    "billable-split",
                    "Billable or not",
                    Viz::Pie,
                    4,
                    false,
                    json!({ "source": "time_entries", "measures": hours,
                "dimensions": [{ "field": "billable" }] }),
                ),
                widget(
                    "by-work-type",
                    "Hours by work type",
                    Viz::Bar,
                    8,
                    false,
                    json!({ "source": "time_entries", "measures": hours,
                "dimensions": [{ "field": "work_type" }], "limit": 12 }),
                ),
                widget(
                    "by-client",
                    "Hours by client, billable or not",
                    Viz::Bar,
                    12,
                    false,
                    json!({ "source": "time_entries", "measures": hours,
                "dimensions": [{ "field": "client" }, { "field": "billable" }], "limit": 60 }),
                ),
                widget(
                    "tech-week",
                    "Hours by technician and week",
                    Viz::Table,
                    12,
                    false,
                    json!({ "source": "time_entries", "measures": hours,
                "dimensions": [{ "field": "technician" }, { "field": "worked_on", "granularity": "week" }],
                "sort": [{ "by": "technician" }, { "by": "worked_on" }], "limit": 200 }),
                ),
            ],
        ),
        sales(),
        finance(),
        expenses(),
        home(),
    ]
}

/// The key of the built-in Home dashboard (sc-263): what the home page
/// shows to whoever has no Home dashboard assigned.
pub const HOME: &str = "home";

/// A panel cell.
fn panel(id: &str, panel: Panel, x: u8, y: u16, w: u8, h: u8) -> Cell {
    Cell {
        id: id.into(),
        x,
        y,
        w,
        h,
        title: None,
        widget: None,
        inline: None,
        text: None,
        panel: Some(panel),
    }
}

/// The built-in Home dashboard (sc-263): the home page as it was before
/// Home dashboards, made of panels. Panels a person can't use are left out
/// and the rest move up, so those without the service desk get Get Started
/// where their tickets would be.
fn home() -> Dashboard {
    let mut d = prebuilt(
        HOME,
        "Home",
        "Your day: what needs you, what waits on your approval, and the runs you started.",
        Vec::new(),
    );
    d.spec.cells = vec![
        panel("summary", Panel::WorkSummary, 0, 0, 12, 2),
        panel("needs-you", Panel::NeedsYou, 0, 2, 7, 6),
        panel("get-started", Panel::GetStarted, 0, 8, 7, 5),
        panel("runs", Panel::MyRuns, 7, 2, 5, 4),
        panel("approvals", Panel::Approvals, 7, 6, 5, 3),
    ];
    d
}

/// The prebuilt expenses dashboard (ADR-084): spent in the range, by
/// person, client, project and category, and what's to be billed and paid
/// back. Drafts are left out.
fn expenses() -> Dashboard {
    let filed = json!([{ "field": "status", "op": "neq", "value": "draft" }]);
    let amount = json!([{ "fn": "sum", "field": "amount" }]);
    Dashboard {
        module: Some("expenses".into()),
        ..prebuilt(
            "expenses",
            "Expenses",
            "Expenses submitted in the range: by person, client, project and category, and what's billable and paid back.",
            vec![
                widget(
                    "spent",
                    "Spent",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "expenses", "measures": amount, "filters": filed }),
                ),
                widget(
                    "billable",
                    "To bill (marked up)",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "expenses", "measures": [{ "fn": "sum", "field": "billed_amount" }],
                        "filters": filed }),
                ),
                widget(
                    "pay-back",
                    "To pay back",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "expenses", "measures": amount,
                        "filters": [{ "field": "reimbursable", "op": "eq", "value": true },
                                    { "field": "status", "op": "in", "value": ["submitted", "approved"] }] }),
                ),
                widget(
                    "by-person",
                    "By person",
                    Viz::Bar,
                    6,
                    false,
                    json!({ "source": "expenses", "measures": amount, "dimensions": [{ "field": "person" }],
                        "filters": filed, "limit": 20 }),
                ),
                widget(
                    "by-category",
                    "By category",
                    Viz::Bar,
                    6,
                    false,
                    json!({ "source": "expenses", "measures": amount, "dimensions": [{ "field": "category" }],
                        "filters": filed }),
                ),
                widget(
                    "by-client",
                    "By client",
                    Viz::Table,
                    6,
                    false,
                    json!({ "source": "expenses", "measures": amount, "dimensions": [{ "field": "client" }],
                        "filters": filed, "sort": [{ "by": "sum_amount", "dir": "desc" }], "limit": 25 }),
                ),
                widget(
                    "by-project",
                    "By project",
                    Viz::Table,
                    6,
                    false,
                    json!({ "source": "expenses", "measures": amount, "dimensions": [{ "field": "project" }],
                        "filters": filed, "sort": [{ "by": "sum_amount", "dir": "desc" }], "limit": 25 }),
                ),
            ],
        )
    }
}

/// The prebuilt finance dashboard (ADR-078): billed in the range, what's
/// owed and overdue now, aging, billed by kind and client, and billable
/// time billed or not.
fn finance() -> Dashboard {
    let sent = json!([{ "field": "sent", "op": "eq", "value": true }]);
    let total = json!([{ "fn": "sum", "field": "total" }]);
    let owed = json!([{ "fn": "sum", "field": "owed" }]);
    let amount = json!([{ "fn": "sum", "field": "amount" }]);
    Dashboard {
        module: Some("billing".into()),
        ..prebuilt(
            "finance",
            "Finance",
            "What was billed in the range, by kind and client; what's owed and overdue now, by age; and billable time, billed or not.",
            vec![
                widget(
                    "billed",
                    "Billed",
                    Viz::Number,
                    4,
                    false,
                    json!({ "source": "invoices", "measures": total, "filters": sent }),
                ),
                widget(
                    "owed",
                    "Still owed",
                    Viz::Number,
                    4,
                    true,
                    json!({ "source": "invoices", "measures": owed }),
                ),
                widget(
                    "overdue",
                    "Overdue",
                    Viz::Number,
                    4,
                    true,
                    json!({ "source": "invoices", "measures": owed,
                        "filters": [{ "field": "overdue", "op": "eq", "value": true }] }),
                ),
                widget(
                    "per-month",
                    "Billed per month",
                    Viz::Line,
                    12,
                    false,
                    json!({ "source": "invoices", "measures": total, "filters": sent,
                        "dimensions": [{ "field": "issued_on", "granularity": "month" }], "limit": 24 }),
                ),
                widget(
                    "aging",
                    "Owed by age",
                    Viz::Bar,
                    6,
                    true,
                    json!({ "source": "invoices", "measures": owed, "dimensions": [{ "field": "aging" }],
                        "filters": [{ "field": "aging", "op": "neq", "value": "Settled" }] }),
                ),
                widget(
                    "by-kind",
                    "Billed by kind",
                    Viz::Bar,
                    6,
                    false,
                    json!({ "source": "invoice_lines", "measures": amount, "dimensions": [{ "field": "kind" }],
                        "filters": sent }),
                ),
                widget(
                    "by-client",
                    "Billed by client",
                    Viz::Table,
                    6,
                    false,
                    json!({ "source": "invoices", "measures": total, "dimensions": [{ "field": "client" }],
                        "filters": sent, "sort": [{ "by": "sum_total", "dir": "desc" }], "limit": 25 }),
                ),
                widget(
                    "time-billed",
                    "Billable hours, billed or not",
                    Viz::Bar,
                    6,
                    false,
                    json!({ "source": "time_entries", "measures": [{ "fn": "sum", "field": "hours" }],
                        "dimensions": [{ "field": "billed" }],
                        "filters": [{ "field": "billable", "op": "eq", "value": true }] }),
                ),
            ],
        )
    }
}

/// The prebuilt sales dashboard: the open pipeline as it stands, and what
/// was won (and lost) in the range.
fn sales() -> Dashboard {
    Dashboard {
        module: Some("sales".into()),
        ..sales_widgets()
    }
}

fn sales_widgets() -> Dashboard {
    let open = json!([{ "field": "open", "op": "eq", "value": true }]);
    let won = json!([{ "field": "won", "op": "eq", "value": true }]);
    let value = json!([{ "fn": "sum", "field": "first_year" }]);
    let weighted = json!([{ "fn": "sum", "field": "weighted" }]);
    let count = json!([{ "fn": "count" }]);
    prebuilt(
        "sales",
        "Sales",
        "The open pipeline, weighted and by stage, and what was won in the range (first-year values).",
        vec![
            widget(
                "pipeline",
                "Open pipeline",
                Viz::Number,
                3,
                true,
                json!({ "source": "opportunities", "measures": value, "filters": open }),
            ),
            widget(
                "weighted",
                "Weighted pipeline",
                Viz::Number,
                3,
                true,
                json!({ "source": "opportunities", "measures": weighted, "filters": open }),
            ),
            widget(
                "won",
                "Won",
                Viz::Number,
                3,
                false,
                json!({ "source": "opportunities", "measures": value, "filters": won }),
            ),
            widget(
                "won-count",
                "Deals won",
                Viz::Number,
                3,
                false,
                json!({ "source": "opportunities", "measures": count, "filters": won }),
            ),
            widget(
                "by-stage",
                "Open pipeline by stage",
                Viz::Bar,
                6,
                true,
                json!({ "source": "opportunities", "measures": value, "dimensions": [{ "field": "stage" }],
                    "filters": open, "limit": 12 }),
            ),
            widget(
                "by-close",
                "Weighted pipeline by expected close",
                Viz::Bar,
                6,
                true,
                json!({ "source": "opportunities", "measures": weighted,
                    "dimensions": [{ "field": "close_date", "granularity": "month" }], "filters": open, "limit": 12 }),
            ),
            widget(
                "won-month",
                "Won per month",
                Viz::Line,
                12,
                false,
                json!({ "source": "opportunities", "measures": value,
                    "dimensions": [{ "field": "closed_at", "granularity": "month" }], "filters": won, "limit": 24 }),
            ),
            widget(
                "by-owner",
                "Open pipeline by owner",
                Viz::Table,
                6,
                true,
                json!({ "source": "opportunities", "measures": [{ "fn": "sum", "field": "first_year" },
                    { "fn": "sum", "field": "weighted" }], "dimensions": [{ "field": "owner" }],
                    "filters": open, "limit": 25 }),
            ),
            widget(
                "why-lost",
                "Why deals were lost",
                Viz::Bar,
                6,
                false,
                json!({ "source": "opportunities", "measures": count, "dimensions": [{ "field": "reason" }],
                    "filters": [{ "field": "status", "op": "eq", "value": "lost" }], "limit": 12 }),
            ),
            widget(
                "activity",
                "Activity by kind",
                Viz::Bar,
                12,
                false,
                json!({ "source": "sales_activities", "measures": count, "dimensions": [{ "field": "kind" }] }),
            ),
        ],
    )
}

/// Sources a dashboard can show in the client portal.
pub const PORTAL_SOURCES: &[&str] = widgets::PORTAL_SOURCES;

/// The dashboards shown in a company's portal: published at it or above
/// (not resolved). Of a built-in dashboard and organizations' versions of
/// it, only the nearest at or above the company counts (sc-170): when it
/// isn't in the portal, none is.
pub async fn for_portal(conn: &mut PgConnection, org_id: Uuid) -> AnalyticsResult<Vec<Dashboard>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE d.portal AND d.owner_user_id IS NULL \
           AND (SELECT path FROM organizations WHERE id = $1) <@ (SELECT path FROM organizations o WHERE o.id = d.org_id) \
           AND NOT EXISTS (SELECT 1 FROM dashboards n JOIN organizations no ON no.id = n.org_id \
                 WHERE coalesce(n.builtin, n.override_of) = coalesce(d.builtin, d.override_of) \
                   AND no.path @> (SELECT path FROM organizations WHERE id = $1) \
                   AND nlevel(no.path) > (SELECT nlevel(path) FROM organizations WHERE id = d.org_id)) \
         ORDER BY lower(d.name), d.id"
    )))
    .bind(org_id)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(Dashboard::from).collect())
}

/// The spec a placed widget runs for `range`: the range on its source's
/// time field, unless it fixes its own or already filters that field.
pub fn with_range(widget: &Widget, range: &str) -> QuerySpec {
    let mut spec = widget.spec.clone();
    if let Some(source) = crate::catalog::source(&spec.source)
        && !widget.fixed_range
        && !spec.filters.iter().any(|f| f.field == source.time_field)
    {
        spec.filters.push(crate::query::Filter {
            field: source.time_field.to_string(),
            op: crate::query::Op::Within,
            value: json!(range),
        });
    }
    spec
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prebuilt_dashboards_are_valid() {
        for d in builtin() {
            check(&d.spec).unwrap_or_else(|e| panic!("{}: {e}", d.id));
            let widgets = d.spec.cells.iter().filter(|c| c.panel.is_none()).count();
            assert_eq!(d.widgets.len(), widgets, "{}", d.id);
        }
    }

    fn cell(id: &str, x: u8, y: u16, w: u8, h: u8) -> Cell {
        Cell {
            id: id.into(),
            x,
            y,
            w,
            h,
            title: None,
            widget: None,
            inline: None,
            text: Some(TextCell {
                heading: Some("Hi".into()),
                body: None,
            }),
            panel: None,
        }
    }

    #[test]
    fn cells_stay_in_the_grid_and_apart() {
        check_cells(&[
            cell("a", 0, 0, 6, 2),
            cell("b", 6, 0, 6, 2),
            cell("c", 0, 2, 12, 1),
        ])
        .unwrap();
        let at = |cells: &[Cell]| match check_cells(cells) {
            Err(AnalyticsError::Invalid(at, _)) => at,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            at(&[cell("a", 0, 0, 6, 2), cell("b", 5, 1, 2, 2)]),
            "cells/1/x"
        );
        assert_eq!(at(&[cell("a", 8, 0, 6, 2)]), "cells/0/w");
        assert_eq!(
            at(&[cell("a", 0, 0, 6, 2), cell("a", 6, 0, 6, 2)]),
            "cells/1/id"
        );
        let mut both = cell("a", 0, 0, 6, 2);
        both.widget = Some("open-tickets".into());
        assert_eq!(at(&[both]), "cells/0");
        let mut panel_and_text = cell("a", 0, 0, 6, 2);
        panel_and_text.panel = Some(Panel::NeedsYou);
        assert_eq!(at(&[panel_and_text]), "cells/0");
        let mut a_panel = cell("a", 0, 0, 6, 2);
        a_panel.text = None;
        a_panel.panel = Some(Panel::NeedsYou);
        check_cells(std::slice::from_ref(&a_panel)).unwrap();
        // Never in the portal.
        assert!(check_portal(&[a_panel], &BTreeMap::new()).is_err());
        let mut nameless = cell("a", 0, 0, 6, 2);
        nameless.text = None;
        nameless.inline = Some(
            serde_json::from_value(
                json!({ "query": { "source": "tickets", "measures": [{ "fn": "count" }] },
                                           "visual": { "type": "number" } }),
            )
            .unwrap(),
        );
        assert_eq!(at(&[nameless]), "cells/0/title");
    }

    #[test]
    fn panels_dont_count_toward_the_cell_limit() {
        // 40 text cells, one row each, then the five Home panels below:
        // what migration 371 makes of a full home layout (sc-284).
        let mut cells: Vec<Cell> = (0..40u16)
            .map(|i| cell(&format!("c{i}"), 0, i, 12, 1))
            .collect();
        for (i, p) in [
            Panel::WorkSummary,
            Panel::NeedsYou,
            Panel::MyRuns,
            Panel::Approvals,
            Panel::GetStarted,
        ]
        .into_iter()
        .enumerate()
        {
            let mut c = cell(
                &format!("p{i}"),
                0,
                40 + 2 * u16::try_from(i).unwrap(),
                12,
                2,
            );
            c.text = None;
            c.panel = Some(p);
            cells.push(c);
        }
        check_cells(&cells).unwrap();
        let mut more = cells.clone();
        more.push(cell("c40", 0, 60, 12, 1));
        assert!(check_cells(&more).is_err(), "41 widget and text cells");
        let mut panels = cells;
        for i in 5..=MAX_PANELS {
            let mut c = cell(&format!("p{i}"), 0, 60 + u16::try_from(i).unwrap(), 12, 1);
            c.text = None;
            c.panel = Some(Panel::Links);
            panels.push(c);
        }
        assert!(check_cells(&panels).is_err(), "too many panels");
    }

    #[test]
    fn widgets_flow_in_rows_by_width() {
        let ws = vec![
            widget(
                "a",
                "A",
                Viz::Number,
                4,
                false,
                json!({ "source": "tickets", "measures": [{ "fn": "count" }] }),
            ),
            widget(
                "b",
                "B",
                Viz::Number,
                4,
                false,
                json!({ "source": "tickets", "measures": [{ "fn": "count" }] }),
            ),
            widget(
                "c",
                "C",
                Viz::Table,
                6,
                false,
                json!({ "source": "tickets", "measures": [{ "fn": "count" }] }),
            ),
            widget(
                "d",
                "D",
                Viz::Table,
                6,
                false,
                json!({ "source": "tickets", "measures": [{ "fn": "count" }] }),
            ),
        ];
        let cells = flow(&ws);
        let at: Vec<(u8, u16, u8)> = cells.iter().map(|c| (c.x, c.y, c.h)).collect();
        assert_eq!(at, [(0, 0, 2), (4, 0, 2), (0, 2, 4), (6, 2, 4)]);
        check_cells(&cells).unwrap();
    }
}
