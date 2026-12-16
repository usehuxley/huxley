//! `POST /api/v1/engine-projects/{id}/pack-plan` (ADR-127): what a pack made
//! from a project would hold. The project's items, everything they need
//! (scripts their steps run, workflows they call, the forms that start
//! them, snippets, datasets, integrations and knowledge templates they
//! name), and what that needs in turn, each flagged with where it is. Plus
//! the variables the installing organization must set (names only).
//!
//! Items are looked up as runs look them up: the project's organization's,
//! else the nearest organization's above it. Only kinds the caller can view
//! at the project's organization are listed. The rest are only counted.

use std::collections::{BTreeMap, HashMap};

use axum::extract::{Path, State};
use axum::routing::post;
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_workflows::dependencies::{self, Kind, Ref, Refs};
use serde::Serialize;
use serde_json::Value as JsonValue;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::engine_project_routes::{authorize, db_err};
use crate::workflow_routes::org_paths;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new().route("/{id}/pack-plan", post(pack_plan))
}

/// Where an item in a pack plan is, which decides whether it can go in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    /// In this project.
    Project,
    /// In another project of the organization.
    OtherProject,
    /// In the organization, in no project.
    NoProject,
    /// From a built-in pack: not exported. The installer has it (or gets it
    /// with that pack).
    BuiltIn,
    /// An organization's above this one: not exported. The installing
    /// organization needs its own (or one above it).
    ParentOrg,
    /// Named, but there's no such item here or above.
    Missing,
}

impl PlanStatus {
    /// Whether a pack exported from the project's organization can hold it.
    pub const fn exportable(self) -> bool {
        matches!(self, Self::Project | Self::OtherProject | Self::NoProject)
    }
}

/// The pack an item came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlanPack {
    pub key: String,
    pub name: String,
    pub version: String,
    pub built_in: bool,
}

/// An item, by kind and key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlanRef {
    pub kind: Kind,
    pub key: String,
}

impl From<&Ref> for PlanRef {
    fn from((kind, key): &Ref) -> Self {
        Self {
            kind: *kind,
            key: key.clone(),
        }
    }
}

/// The project an item of another project is in.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlanProject {
    pub id: Uuid,
    pub name: String,
}

/// One item a pack made from the project would hold, or needs.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlanItem {
    /// As the export names it: `workflows`, `forms`, `scripts`, `snippets`,
    /// `datasets`, `integrations` or `kbTemplates`.
    pub kind: Kind,
    pub key: String,
    /// Its id (none when it's missing): what the export takes.
    pub id: Option<Uuid>,
    /// Its name (none when it's missing, or of an organization above that
    /// the caller can't view).
    pub name: Option<String>,
    pub status: PlanStatus,
    /// The other project it's in (`other_project`).
    pub project: Option<PlanProject>,
    /// The pack that installed it, if one did.
    pub pack: Option<PlanPack>,
    pub archived: bool,
    /// Whether the export can include it.
    pub exportable: bool,
    /// Whether to tick it to start with: the project's items, and what they
    /// need of the organization's own (not what a pack installed, which the
    /// installer can get from that pack).
    pub suggested: bool,
    /// The items that need it (none: one of the project's items nothing
    /// else needs).
    pub required_by: Vec<PlanRef>,
}

/// A variable some of the items read, which the installing organization
/// must set. Its name, never its value.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlanVariable {
    /// `vars` or `secrets`.
    pub namespace: String,
    pub key: String,
    pub used_by: Vec<PlanRef>,
}

/// Items needed of a kind the caller can't view: only how many.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlanHidden {
    pub kind: Kind,
    pub count: usize,
}

/// What a pack made from a project would hold.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackPlan {
    /// By kind, then the project's items first, then by key.
    pub items: Vec<PlanItem>,
    pub variables: Vec<PlanVariable>,
    pub hidden: Vec<PlanHidden>,
}

/// One item of the project's organization or one above, as the plan sees
/// it.
#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub id: Uuid,
    pub name: String,
    pub org_id: Uuid,
    pub project_id: Option<Uuid>,
    /// Kept in a System folder (from a built-in pack).
    pub system: bool,
    pub archived: bool,
    pub pack: Option<PlanPack>,
    /// What it names (only for the project's organization's items).
    pub refs: Option<Refs>,
}

/// Where an item is, seen from project `project` of organization `org`.
pub fn status_of(entry: Option<&Entry>, org: Uuid, project: Uuid) -> PlanStatus {
    let Some(entry) = entry else {
        return PlanStatus::Missing;
    };
    if entry.system || entry.pack.as_ref().is_some_and(|p| p.built_in) {
        PlanStatus::BuiltIn
    } else if entry.org_id != org {
        PlanStatus::ParentOrg
    } else {
        match entry.project_id {
            Some(p) if p == project => PlanStatus::Project,
            Some(_) => PlanStatus::OtherProject,
            None => PlanStatus::NoProject,
        }
    }
}

/// The plan from what's in the project's organization and above
/// (`catalog`), for the kinds the caller can view (`visible`).
/// `may_name` says whether the caller may see the name of an item of an
/// organization above. `projects` names the organization's projects.
pub fn plan(
    org: Uuid,
    project: Uuid,
    catalog: &BTreeMap<Ref, Entry>,
    visible: &[Kind],
    projects: &HashMap<Uuid, String>,
    may_name: impl Fn(Kind, Uuid) -> bool,
) -> PackPlan {
    let looks_inside = |item: &Ref| {
        visible.contains(&item.0)
            && catalog
                .get(item)
                .is_some_and(|e| e.org_id == org && status_of(Some(e), org, project).exportable())
    };
    // What each item the walk may look inside names; a form of the project
    // also brings the workflows it starts.
    let workflows: Vec<(&String, &Refs)> = catalog
        .iter()
        .filter(|(item, _)| item.0 == Kind::Workflows && looks_inside(item))
        .filter_map(|((_, key), e)| Some((key, e.refs.as_ref()?)))
        .collect();
    let mut refs: BTreeMap<Ref, Refs> = BTreeMap::new();
    let mut roots = Vec::new();
    for (item, entry) in catalog {
        if !looks_inside(item) {
            continue;
        }
        let mut names = entry.refs.clone().unwrap_or_default();
        if entry.project_id == Some(project) {
            roots.push(item.clone());
            if item.0 == Kind::Forms {
                for key in dependencies::form_starters(workflows.iter().copied(), &item.1) {
                    names.items.insert((Kind::Workflows, key));
                }
            }
        }
        refs.insert(item.clone(), names);
    }
    let resolution = dependencies::resolve(&roots, |item| refs.get(item));

    let mut hidden: BTreeMap<Kind, usize> = BTreeMap::new();
    let mut items = Vec::new();
    for (item, by) in &resolution.items {
        let (kind, key) = item;
        if !visible.contains(kind) {
            *hidden.entry(*kind).or_default() += 1;
            continue;
        }
        let entry = catalog.get(item);
        let status = status_of(entry, org, project);
        let exportable = status.exportable();
        let pack = entry.and_then(|e| e.pack.clone());
        items.push(PlanItem {
            kind: *kind,
            key: key.clone(),
            id: entry.map(|e| e.id),
            name: entry
                .filter(|e| e.org_id == org || may_name(*kind, e.org_id))
                .map(|e| e.name.clone()),
            status,
            project: match (status, entry.and_then(|e| e.project_id)) {
                (PlanStatus::OtherProject, Some(id)) => Some(PlanProject {
                    id,
                    name: projects.get(&id).cloned().unwrap_or_default(),
                }),
                _ => None,
            },
            suggested: status == PlanStatus::Project || (exportable && pack.is_none()),
            pack,
            archived: entry.is_some_and(|e| e.archived),
            exportable,
            required_by: by
                .iter()
                .filter(|r| visible.contains(&r.0))
                .map(PlanRef::from)
                .collect(),
        });
    }
    items.sort_by(|a, b| {
        (a.kind, a.status != PlanStatus::Project, &a.key).cmp(&(
            b.kind,
            b.status != PlanStatus::Project,
            &b.key,
        ))
    });
    let variables = resolution
        .variables
        .iter()
        .map(|((namespace, key), by)| PlanVariable {
            namespace: (*namespace).to_owned(),
            key: key.clone(),
            used_by: by.iter().map(PlanRef::from).collect(),
        })
        .collect();
    PackPlan {
        items,
        variables,
        hidden: hidden
            .into_iter()
            .map(|(kind, count)| PlanHidden { kind, count })
            .collect(),
    }
}

/// The permission to view a kind of item.
pub(crate) const fn read_permission(kind: Kind) -> &'static str {
    match kind {
        Kind::Workflows => permissions::WORKFLOW_READ,
        Kind::Forms => permissions::FORM_SUBMIT,
        Kind::Scripts => permissions::SCRIPT_READ,
        Kind::Snippets => permissions::SNIPPET_READ,
        Kind::Datasets => permissions::DATASET_READ,
        Kind::Integrations => permissions::INTEGRATION_READ,
        // Writers read templates to start articles.
        Kind::KbTemplates => permissions::KB_WRITE,
        Kind::Reports | Kind::ReportBlocks => permissions::REPORT_READ,
        Kind::Widgets | Kind::Dashboards => permissions::DASHBOARD_READ,
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    key: String,
    name: String,
    org_id: Uuid,
    project_id: Option<Uuid>,
    system: bool,
    archived: bool,
    depth: i32,
    /// What to look in, for the organization's own items.
    content: Option<JsonValue>,
}

/// The query for one kind's items of `$1` and the organizations above it.
fn query(kind: Kind) -> &'static str {
    // `content` only for the organization's own items: what the walk looks
    // inside (as the export would write it: the draft, and what's
    // published).
    match kind {
        Kind::Workflows => {
            "SELECT x.id, x.key, x.name, x.org_id, x.project_id, x.system, \
                    x.status = 'archived' AS archived, nlevel(o.path) AS depth, \
                    CASE WHEN x.org_id = $1 THEN x.draft END AS content \
               FROM workflows x JOIN organizations o ON o.id = x.org_id \
              WHERE o.path @> (SELECT path FROM organizations WHERE id = $1)"
        }
        Kind::Forms => {
            "SELECT x.id, x.key, x.name, x.org_id, x.project_id, x.system, x.archived, \
                    nlevel(o.path) AS depth, \
                    CASE WHEN x.org_id = $1 THEN \
                      jsonb_build_array(x.draft_schema, x.draft_ui, v.schema, v.ui) END AS content \
               FROM forms x JOIN organizations o ON o.id = x.org_id \
               LEFT JOIN form_versions v ON v.form_id = x.id AND v.version = x.current_version \
              WHERE o.path @> (SELECT path FROM organizations WHERE id = $1)"
        }
        Kind::Snippets => {
            "SELECT x.id, x.key, x.name, x.org_id, x.project_id, x.system, x.archived, \
                    nlevel(o.path) AS depth, \
                    CASE WHEN x.org_id = $1 THEN jsonb_build_array(x.draft, v.content) END AS content \
               FROM snippets x JOIN organizations o ON o.id = x.org_id \
               LEFT JOIN snippet_versions v ON v.snippet_id = x.id AND v.version = x.current_version \
              WHERE o.path @> (SELECT path FROM organizations WHERE id = $1)"
        }
        Kind::Reports => {
            "SELECT x.id, x.key, x.name, x.org_id, x.project_id, x.system, x.archived, \
                    nlevel(o.path) AS depth, \
                    CASE WHEN x.org_id = $1 THEN jsonb_build_array(x.draft, v.spec) END AS content \
               FROM reports x JOIN organizations o ON o.id = x.org_id \
               LEFT JOIN report_versions v ON v.report_id = x.id AND v.version = x.current_version \
              WHERE o.path @> (SELECT path FROM organizations WHERE id = $1)"
        }
        Kind::ReportBlocks => {
            "SELECT x.id, x.key, x.name, x.org_id, x.project_id, x.system, x.archived, \
                    nlevel(o.path) AS depth, \
                    CASE WHEN x.org_id = $1 THEN jsonb_build_array(x.draft, v.spec) END AS content \
               FROM report_blocks x JOIN organizations o ON o.id = x.org_id \
               LEFT JOIN report_block_versions v ON v.block_id = x.id AND v.version = x.current_version \
              WHERE o.path @> (SELECT path FROM organizations WHERE id = $1)"
        }
        Kind::Widgets => {
            "SELECT x.id, x.key, x.name, x.org_id, x.project_id, x.system, x.archived, \
                    nlevel(o.path) AS depth, \
                    CASE WHEN x.org_id = $1 THEN jsonb_build_array(x.draft, v.spec) END AS content \
               FROM widgets x JOIN organizations o ON o.id = x.org_id \
               LEFT JOIN widget_versions v ON v.widget_id = x.id AND v.version = x.current_version \
              WHERE o.path @> (SELECT path FROM organizations WHERE id = $1)"
        }
        // Shared dashboards: in no project, never archived.
        Kind::Dashboards => {
            "SELECT x.id, x.key, x.name, x.org_id, NULL::uuid AS project_id, false AS system, \
                    false AS archived, nlevel(o.path) AS depth, \
                    CASE WHEN x.org_id = $1 THEN jsonb_build_array(x.draft, v.spec) END AS content \
               FROM dashboards x JOIN organizations o ON o.id = x.org_id \
               LEFT JOIN dashboard_versions v ON v.dashboard_id = x.id AND v.version = x.current_version \
              WHERE x.owner_user_id IS NULL \
                AND o.path @> (SELECT path FROM organizations WHERE id = $1)"
        }
        Kind::Scripts => {
            "SELECT x.id, x.key, x.name, x.org_id, x.project_id, x.system, x.archived, \
                    nlevel(o.path) AS depth, NULL::jsonb AS content \
               FROM scripts x JOIN organizations o ON o.id = x.org_id \
              WHERE o.path @> (SELECT path FROM organizations WHERE id = $1)"
        }
        Kind::Datasets => {
            "SELECT x.id, x.key, x.name, x.org_id, x.project_id, x.system, false AS archived, \
                    nlevel(o.path) AS depth, NULL::jsonb AS content \
               FROM datasets x JOIN organizations o ON o.id = x.org_id \
              WHERE o.path @> (SELECT path FROM organizations WHERE id = $1)"
        }
        Kind::Integrations => {
            "SELECT x.id, x.key, x.name, x.org_id, NULL::uuid AS project_id, false AS system, \
                    false AS archived, nlevel(o.path) AS depth, NULL::jsonb AS content \
               FROM integrations x JOIN organizations o ON o.id = x.org_id \
              WHERE o.path @> (SELECT path FROM organizations WHERE id = $1)"
        }
        Kind::KbTemplates => {
            "SELECT x.id, x.key, x.name, x.org_id, NULL::uuid AS project_id, false AS system, \
                    false AS archived, nlevel(o.path) AS depth, NULL::jsonb AS content \
               FROM kb_templates x JOIN organizations o ON o.id = x.org_id \
              WHERE x.key IS NOT NULL \
                AND o.path @> (SELECT path FROM organizations WHERE id = $1)"
        }
    }
}

/// What an item's content names.
fn refs_of(kind: Kind, content: &JsonValue) -> Option<Refs> {
    match kind {
        Kind::Workflows => Some(dependencies::workflow_refs(content)),
        Kind::Forms => {
            let parts: Vec<&JsonValue> = content.as_array()?.iter().collect();
            Some(dependencies::form_refs(&parts))
        }
        Kind::Snippets => {
            let texts: Vec<&str> = content
                .as_array()?
                .iter()
                .filter_map(JsonValue::as_str)
                .collect();
            Some(dependencies::snippet_refs(&texts))
        }
        Kind::Reports | Kind::ReportBlocks => {
            let specs: Vec<&JsonValue> = content.as_array()?.iter().collect();
            Some(dependencies::report_refs(&specs))
        }
        Kind::Widgets => {
            let specs: Vec<&JsonValue> = content.as_array()?.iter().collect();
            Some(dependencies::widget_refs(&specs))
        }
        Kind::Dashboards => {
            let specs: Vec<&JsonValue> = content.as_array()?.iter().collect();
            Some(dependencies::dashboard_refs(&specs))
        }
        _ => None,
    }
}

/// The items of organization `org` and those above it that a key could
/// name, for `kinds` (the nearest organization's, for each key), with the
/// packs that installed them.
async fn catalog(
    conn: &mut PgConnection,
    org: Uuid,
    kinds: &[Kind],
) -> sqlx::Result<BTreeMap<Ref, Entry>> {
    // The packs installed here and above, by the items they installed.
    let installs: Vec<(String, String, String, String, JsonValue)> = sqlx::query_as(
        "SELECT p.pack_key, p.name, p.version, p.trust, p.items FROM pack_installs p \
           JOIN organizations o ON o.id = p.org_id \
          WHERE o.path @> (SELECT path FROM organizations WHERE id = $1)",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await?;
    let mut packs: HashMap<(&'static str, Uuid), PlanPack> = HashMap::new();
    for (key, name, version, trust, items) in installs {
        for kind in Kind::ALL {
            for id in items[kind.pack_kind()]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
                .filter_map(|v| v.as_str()?.parse::<Uuid>().ok())
            {
                packs.insert(
                    (kind.pack_kind(), id),
                    PlanPack {
                        key: key.clone(),
                        name: name.clone(),
                        version: version.clone(),
                        built_in: trust == "built_in",
                    },
                );
            }
        }
    }
    let mut out: BTreeMap<Ref, (i32, Entry)> = BTreeMap::new();
    for kind in kinds {
        let rows: Vec<Row> = sqlx::query_as(query(*kind))
            .bind(org)
            .fetch_all(&mut *conn)
            .await?;
        for row in rows {
            let item = (*kind, row.key);
            if out.get(&item).is_some_and(|(depth, _)| *depth >= row.depth) {
                continue;
            }
            let entry = Entry {
                id: row.id,
                name: row.name,
                org_id: row.org_id,
                project_id: row.project_id,
                system: row.system,
                archived: row.archived,
                pack: packs.get(&(kind.pack_kind(), row.id)).cloned(),
                refs: row.content.as_ref().and_then(|c| refs_of(*kind, c)),
            };
            out.insert(item, (row.depth, entry));
        }
    }
    Ok(out.into_iter().map(|(k, (_, e))| (k, e)).collect())
}

/// What a pack made from the project would hold: its items and everything
/// they need, transitively, each flagged with where it is (in this project,
/// another, none, built in, an organization above, or missing), and the
/// variables the installer must set. Needs `engine_project:read` at the
/// project's organization; kinds the caller can't view there are only
/// counted (`hidden`).
#[utoipa::path(post, path = "/api/v1/engine-projects/{id}/pack-plan",
    operation_id = "engine_project_pack_plan", tag = "engine-projects",
    params(("id" = Uuid, Path)),
    responses(
        (status = 200, body = PackPlan),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn pack_plan(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<PackPlan>> {
    let project = authorize(&state, &authed, permissions::ENGINE_PROJECT_READ, id).await?;
    let org = project.org_id;
    let paths = org_paths(&state, vec![org]).await?;
    let path = paths.get(&org).ok_or_else(ApiError::not_found)?;
    let visible: Vec<Kind> = Kind::ALL
        .into_iter()
        .filter(|k| authed.principal.can_at_path(read_permission(*k), path))
        .collect();
    // As the system: items of organizations above are looked up as runs
    // look them up, whatever the caller's scope. Only their keys and
    // whether they exist are shown, and names where the caller may view.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found = catalog(&mut tx, org, &visible).await.map_err(db_err)?;
    let projects: HashMap<Uuid, String> =
        sqlx::query_as("SELECT id, name FROM engine_projects WHERE org_id = $1")
            .bind(org)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?
            .into_iter()
            .collect();
    tx.commit().await.map_err(db_err)?;
    let above: Vec<Uuid> = found
        .values()
        .map(|e| e.org_id)
        .filter(|o| *o != org)
        .collect();
    let above = org_paths(&state, above).await?;
    let principal = &authed.principal;
    Ok(Json(plan(
        org,
        id,
        &found,
        &visible,
        &projects,
        |kind, at| {
            above
                .get(&at)
                .is_some_and(|p| principal.can_at_path(read_permission(kind), p))
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ORG: Uuid = Uuid::from_u128(1);
    const PARENT: Uuid = Uuid::from_u128(2);
    const PROJECT: Uuid = Uuid::from_u128(10);
    const OTHER: Uuid = Uuid::from_u128(11);

    fn entry(n: u128, org: Uuid, project: Option<Uuid>) -> Entry {
        Entry {
            id: Uuid::from_u128(100 + n),
            name: format!("Item {n}"),
            org_id: org,
            project_id: project,
            ..Entry::default()
        }
    }

    fn workflow(n: u128, project: Option<Uuid>, doc: &JsonValue) -> Entry {
        Entry {
            refs: Some(dependencies::workflow_refs(doc)),
            ..entry(n, ORG, project)
        }
    }

    fn key(kind: Kind, key: &str) -> Ref {
        (kind, key.to_owned())
    }

    #[test]
    fn statuses() {
        let here = entry(1, ORG, Some(PROJECT));
        assert_eq!(status_of(Some(&here), ORG, PROJECT), PlanStatus::Project);
        let other = entry(1, ORG, Some(OTHER));
        assert_eq!(
            status_of(Some(&other), ORG, PROJECT),
            PlanStatus::OtherProject
        );
        assert_eq!(
            status_of(Some(&entry(1, ORG, None)), ORG, PROJECT),
            PlanStatus::NoProject
        );
        assert_eq!(
            status_of(Some(&entry(1, PARENT, None)), ORG, PROJECT),
            PlanStatus::ParentOrg
        );
        let system = Entry {
            system: true,
            ..entry(1, ORG, None)
        };
        assert_eq!(status_of(Some(&system), ORG, PROJECT), PlanStatus::BuiltIn);
        let from_builtin_pack = Entry {
            pack: Some(PlanPack {
                key: "usehuxley/core".into(),
                name: "Core".into(),
                version: "1.0.0".into(),
                built_in: true,
            }),
            ..entry(1, PARENT, None)
        };
        assert_eq!(
            status_of(Some(&from_builtin_pack), ORG, PROJECT),
            PlanStatus::BuiltIn
        );
        assert_eq!(status_of(None, ORG, PROJECT), PlanStatus::Missing);
        assert!(!PlanStatus::BuiltIn.exportable());
        assert!(!PlanStatus::Missing.exportable());
        assert!(PlanStatus::OtherProject.exportable());
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one catalog, every flag
    fn a_plan_flags_each_dependency() {
        use PlanStatus::{BuiltIn, Missing, NoProject, OtherProject, ParentOrg, Project};
        let onboard = json!({ "spec": {
            "triggers": [{ "type": "form", "form": "intake" }],
            "steps": [
                { "id": "s", "type": "script", "script": "make-user" },
                { "id": "w", "type": "subworkflow", "workflow": "laptop" },
                { "id": "m", "type": "core.email", "with": { "to": "{{ vars.helpdesk }}",
                    "html": "{{ snippet('welcome') }}" } },
                { "id": "d", "type": "dataset.query", "with": { "dataset": "sites" } },
                { "id": "a", "type": "integration.action", "action": "psa/createTicket" },
                { "id": "g", "type": "subworkflow", "workflow": "gone" },
                { "id": "c", "type": "script", "script": "core-script" }
            ] } });
        // `laptop` calls `onboard` back, and a script from a pack.
        let laptop = json!({ "spec": { "triggers": [], "steps": [
            { "id": "back", "type": "subworkflow", "workflow": "onboard" },
            { "id": "p", "type": "script", "script": "packed" }
        ] } });
        let mut catalog = BTreeMap::new();
        catalog.insert(
            key(Kind::Workflows, "onboard"),
            workflow(1, Some(PROJECT), &onboard),
        );
        catalog.insert(
            key(Kind::Workflows, "laptop"),
            workflow(2, Some(OTHER), &laptop),
        );
        catalog.insert(key(Kind::Forms, "intake"), entry(3, ORG, Some(PROJECT)));
        catalog.insert(key(Kind::Scripts, "make-user"), entry(4, ORG, None));
        catalog.insert(
            key(Kind::Snippets, "welcome"),
            Entry {
                refs: Some(dependencies::snippet_refs(&["{{ snippet('footer') }}"])),
                ..entry(5, ORG, None)
            },
        );
        catalog.insert(key(Kind::Snippets, "footer"), entry(6, PARENT, None));
        catalog.insert(key(Kind::Datasets, "sites"), entry(7, ORG, None));
        catalog.insert(key(Kind::Integrations, "psa"), entry(8, ORG, None));
        catalog.insert(
            key(Kind::Scripts, "core-script"),
            Entry {
                system: true,
                ..entry(9, ORG, None)
            },
        );
        catalog.insert(
            key(Kind::Scripts, "packed"),
            Entry {
                pack: Some(PlanPack {
                    key: "acme/tools".into(),
                    name: "Tools".into(),
                    version: "1.2.0".into(),
                    built_in: false,
                }),
                ..entry(10, ORG, None)
            },
        );
        // Not needed by anything in the project.
        catalog.insert(key(Kind::Scripts, "unrelated"), entry(11, ORG, None));
        let projects = HashMap::from([(OTHER, "Laptops".to_owned())]);
        let all = Kind::ALL;
        let out = plan(ORG, PROJECT, &catalog, &all, &projects, |_, _| false);
        let find = |kind: Kind, key: &str| {
            out.items
                .iter()
                .find(|i| i.kind == kind && i.key == key)
                .unwrap_or_else(|| panic!("{key} is in the plan"))
        };
        let listed: Vec<(Kind, &str, PlanStatus, bool)> = out
            .items
            .iter()
            .map(|i| (i.kind, i.key.as_str(), i.status, i.suggested))
            .collect();
        assert_eq!(
            listed,
            [
                (Kind::Workflows, "onboard", Project, true),
                (Kind::Workflows, "gone", Missing, false),
                (Kind::Workflows, "laptop", OtherProject, true),
                (Kind::Forms, "intake", Project, true),
                (Kind::Scripts, "core-script", BuiltIn, false),
                (Kind::Scripts, "make-user", NoProject, true),
                // From a pack: can go in, but isn't ticked.
                (Kind::Scripts, "packed", NoProject, false),
                (Kind::Snippets, "footer", ParentOrg, false),
                (Kind::Snippets, "welcome", NoProject, true),
                (Kind::Datasets, "sites", NoProject, true),
                (Kind::Integrations, "psa", NoProject, true),
            ]
        );
        assert_eq!(
            find(Kind::Workflows, "laptop")
                .project
                .as_ref()
                .unwrap()
                .name,
            "Laptops"
        );
        assert_eq!(
            find(Kind::Workflows, "onboard").required_by,
            [
                PlanRef {
                    kind: Kind::Workflows,
                    key: "laptop".into()
                },
                PlanRef {
                    kind: Kind::Forms,
                    key: "intake".into()
                }
            ],
            "the cycle back, and the form that starts it"
        );
        assert_eq!(
            find(Kind::Snippets, "footer").required_by,
            [PlanRef {
                kind: Kind::Snippets,
                key: "welcome".into()
            }],
            "transitive"
        );
        assert!(
            find(Kind::Snippets, "footer").name.is_none(),
            "can't view above"
        );
        assert!(find(Kind::Workflows, "gone").id.is_none());
        assert!(!find(Kind::Workflows, "gone").exportable);
        assert_eq!(
            find(Kind::Scripts, "packed").pack.as_ref().unwrap().key,
            "acme/tools"
        );
        assert_eq!(out.variables.len(), 1);
        assert_eq!(out.variables[0].key, "helpdesk");
        assert!(out.hidden.is_empty());

        // Without scripts: they're counted, not listed.
        let some = [Kind::Workflows, Kind::Forms, Kind::Snippets, Kind::Datasets];
        let out = plan(ORG, PROJECT, &catalog, &some, &projects, |_, _| true);
        assert!(out.items.iter().all(|i| i.kind != Kind::Scripts));
        assert_eq!(out.hidden.len(), 2, "{:?}", out.hidden);
        assert_eq!(
            (out.hidden[0].kind, out.hidden[0].count),
            (Kind::Scripts, 3)
        );
        assert_eq!(out.hidden[1].kind, Kind::Integrations);
        assert_eq!(
            out.items
                .iter()
                .find(|i| i.key == "footer")
                .and_then(|i| i.name.as_deref()),
            Some("Item 6")
        );
    }

    #[test]
    fn a_form_in_the_project_brings_the_workflows_it_starts() {
        let starts = json!({ "spec": { "triggers": [{ "type": "form", "form": "intake" }],
                                        "steps": [] } });
        let mut catalog = BTreeMap::new();
        catalog.insert(key(Kind::Forms, "intake"), entry(1, ORG, Some(PROJECT)));
        catalog.insert(key(Kind::Workflows, "handle"), workflow(2, None, &starts));
        let out = plan(
            ORG,
            PROJECT,
            &catalog,
            &Kind::ALL,
            &HashMap::new(),
            |_, _| true,
        );
        let keys: Vec<&str> = out.items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, ["handle", "intake"]);
        assert!(out.items[0].suggested);
    }
}
