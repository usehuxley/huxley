//! What Git sync writes: each kind of item an organization publishes, as
//! the files it becomes in the repository, and how to tell it changed.
//!
//! The layout follows packs' (`workflows/`, `forms/`, `scripts/`,
//! `snippets/`, `reports/`, `report-blocks/`, `widgets/`, `dashboards/`,
//! `integrations/`,
//! `kb-templates/`), with folders in Huxley
//! as directories for the kinds that have them. Workflows are written
//! exactly as `huxley workflows pull` writes them.
//!
//! Forms, scripts and snippets are documents like a workflow's (ADR-130:
//! `apiVersion`, `kind`, `metadata`, `spec`). All four carry their shared
//! tags by name (`metadata.tags`) and the key of the engine project
//! they're in (`metadata.project`). Neither is versioned, so a change to
//! them is part of the item's marker.
//!
//! Engine projects (ADR-127) are written as `engine-projects/<key>/`:
//! `project.yaml` (name, description, tags, archived) and their knowledge
//! pages as `knowledge/<NN>-<slug>.md` (`huxley_packs::knowledge`).

use std::collections::HashMap;

use huxley_hwf::item::ItemKind;
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{EngineError, EngineResult};

/// Whose items, and where in the repository they go.
pub(super) struct Scope<'a> {
    pub org_id: Uuid,
    /// Items in System folders, and integrations from built-in packs.
    pub include_system: bool,
    /// The connection's folder ('' for the top).
    pub folder: &'a str,
}

impl Scope<'_> {
    /// `path` within the folder.
    fn path(&self, path: &str) -> String {
        if self.folder.is_empty() {
            path.to_owned()
        } else {
            format!("{}/{path}", self.folder)
        }
    }
}

/// An item as it should be in the repository.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub kind: &'static str,
    pub id: Uuid,
    pub key: String,
    /// Its files, the main one first.
    pub paths: Vec<String>,
    /// What's written: `v3`, or a change time or count for kinds without
    /// published versions.
    pub marker: String,
    /// The version shown in commit messages.
    pub version: Option<i32>,
    /// Its tags' names, sorted.
    pub tags: Vec<String>,
    /// The key of the engine project it's in.
    pub project: Option<String>,
}

/// What the connection last wrote for an item.
#[derive(Debug, Clone)]
pub(super) struct Tracked {
    pub kind: String,
    pub id: Uuid,
    pub key: String,
    pub paths: Vec<String>,
    pub marker: String,
}

/// An item's files (in the order of its paths), and who published it with
/// what notes.
pub(super) struct File {
    pub contents: Vec<String>,
    pub notes: Option<String>,
    pub by: Option<String>,
}

/// How a kind is named in commit messages.
pub(super) fn label(kind: &str) -> &str {
    match kind {
        "kb_template" => "knowledge template",
        "engine_project" => "engine project",
        other => other,
    }
}

type Folders = HashMap<Uuid, (Option<Uuid>, String)>;

/// A folder's names from the top down, as directory names.
fn folder_path(folders: &Folders, id: Option<Uuid>) -> String {
    let mut out = Vec::new();
    let mut at = id;
    while let Some(id) = at {
        let Some((parent, name)) = folders.get(&id) else {
            break;
        };
        out.push(huxley_hwf::yaml::dir_name(name));
        at = *parent;
        if out.len() > 64 {
            break;
        }
    }
    out.iter().rev().fold(String::new(), |mut path, dir| {
        path.push_str(dir);
        path.push('/');
        path
    })
}

const fn extension(language: &str) -> &'static str {
    match language.as_bytes() {
        b"pwsh" => "ps1",
        b"python" => "py",
        b"javascript" => "js",
        _ => "txt",
    }
}

/// The engine project as a file field: left out when it's in none.
fn project_field(item: &Item) -> Value {
    item.project.as_ref().map_or(Value::Null, |key| json!(key))
}

/// An item with published versions: its version is its marker.
fn versioned(
    c: &Scope<'_>,
    kind: &'static str,
    id: Uuid,
    key: String,
    path: &str,
    version: i32,
) -> Item {
    Item {
        kind,
        id,
        paths: vec![c.path(path)],
        key,
        marker: format!("v{version}"),
        version: Some(version),
        tags: Vec::new(),
        project: None,
    }
}

/// The organization's items as they should be in the repository.
pub(super) async fn items(conn: &mut PgConnection, c: &Scope<'_>) -> EngineResult<Vec<Item>> {
    let folders: Vec<(Uuid, Option<Uuid>, String)> =
        sqlx::query_as("SELECT id, parent_id, name FROM folders WHERE org_id = $1")
            .bind(c.org_id)
            .fetch_all(&mut *conn)
            .await?;
    let folders: Folders = folders
        .into_iter()
        .map(|(id, parent, name)| (id, (parent, name)))
        .collect();
    let mut out = Vec::new();
    workflows(conn, c, &folders, &mut out).await?;
    forms(conn, c, &folders, &mut out).await?;
    scripts(conn, c, &folders, &mut out).await?;
    snippets(conn, c, &folders, &mut out).await?;
    reports(conn, c, &folders, &mut out).await?;
    dashboards(conn, c, &folders, &mut out).await?;
    integrations(conn, c, &folders, &mut out).await?;
    kb_templates(conn, c, &folders, &mut out).await?;
    engine_projects(conn, c, &mut out).await?;
    with_tags(conn, c, &mut out).await?;
    with_projects(conn, c, &mut out).await?;
    Ok(out)
}

/// Adds each item's tags, and a digest of them to its marker.
async fn with_tags(conn: &mut PgConnection, c: &Scope<'_>, out: &mut [Item]) -> EngineResult<()> {
    let rows: Vec<(String, Uuid, Vec<String>, String)> = sqlx::query_as(
        "SELECT e.entity_type, e.entity_id, array_agg(t.name ORDER BY lower(t.name), t.name),                 md5(string_agg(t.name, ',' ORDER BY lower(t.name), t.name))            FROM entity_tags e JOIN tags t ON t.id = e.tag_id           WHERE e.org_id = $1 \
            AND e.entity_type IN ('workflow', 'form', 'script', 'snippet', 'report', 'report_block', 'widget', 'dashboard', 'engine_project')           GROUP BY e.entity_type, e.entity_id",
    )
    .bind(c.org_id)
    .fetch_all(conn)
    .await?;
    let tagged: HashMap<(String, Uuid), (Vec<String>, String)> = rows
        .into_iter()
        .map(|(kind, id, names, digest)| ((kind, id), (names, digest)))
        .collect();
    for item in out {
        if let Some((names, digest)) = tagged.get(&(item.kind.to_owned(), item.id)) {
            item.tags.clone_from(names);
            item.marker = format!("{}:tags:{}", item.marker, &digest[..12]);
        }
    }
    Ok(())
}

/// Adds the key of the engine project each workflow, form, script and
/// snippet is in, and the key to its marker.
async fn with_projects(
    conn: &mut PgConnection,
    c: &Scope<'_>,
    out: &mut [Item],
) -> EngineResult<()> {
    let rows: Vec<(String, Uuid, String)> = sqlx::query_as(
        "SELECT 'workflow', i.id, p.key FROM workflows i JOIN engine_projects p ON p.id = i.project_id \
          WHERE i.org_id = $1 \
         UNION ALL SELECT 'form', i.id, p.key FROM forms i JOIN engine_projects p ON p.id = i.project_id \
          WHERE i.org_id = $1 \
         UNION ALL SELECT 'script', i.id, p.key FROM scripts i JOIN engine_projects p ON p.id = i.project_id \
          WHERE i.org_id = $1 \
         UNION ALL SELECT 'snippet', i.id, p.key FROM snippets i JOIN engine_projects p ON p.id = i.project_id \
          WHERE i.org_id = $1 \
         UNION ALL SELECT 'report', i.id, p.key FROM reports i JOIN engine_projects p ON p.id = i.project_id \
          WHERE i.org_id = $1 \
         UNION ALL SELECT 'report_block', i.id, p.key FROM report_blocks i \
           JOIN engine_projects p ON p.id = i.project_id WHERE i.org_id = $1 \
         UNION ALL SELECT 'widget', i.id, p.key FROM widgets i \
           JOIN engine_projects p ON p.id = i.project_id WHERE i.org_id = $1 \
         UNION ALL SELECT 'dashboard', i.id, p.key FROM dashboards i \
           JOIN engine_projects p ON p.id = i.project_id WHERE i.org_id = $1",
    )
    .bind(c.org_id)
    .fetch_all(conn)
    .await?;
    let keys: HashMap<(String, Uuid), String> = rows
        .into_iter()
        .map(|(kind, id, key)| ((kind, id), key))
        .collect();
    for item in out {
        if let Some(key) = keys.get(&(item.kind.to_owned(), item.id)) {
            item.project = Some(key.clone());
            item.marker = format!("{}:project:{key}", item.marker);
        }
    }
    Ok(())
}

/// The organization's engine projects: `project.yaml` and a file for each
/// knowledge page, in order. The marker changes with the project, and with
/// any page's revision or place.
async fn engine_projects(
    conn: &mut PgConnection,
    c: &Scope<'_>,
    out: &mut Vec<Item>,
) -> EngineResult<()> {
    let rows: Vec<(Uuid, String, String, Vec<String>)> = sqlx::query_as(
        "SELECT p.id, p.key, \
                md5(concat_ws('|', p.name, p.description, p.archived::text, p.updated_at::text, \
                    (SELECT string_agg(g.slug || ':' || g.revision || ':' || g.position, ',' \
                                       ORDER BY g.position, g.slug) \
                       FROM engine_project_pages g WHERE g.project_id = p.id))), \
                COALESCE((SELECT array_agg(g.slug ORDER BY g.position, g.slug) \
                            FROM engine_project_pages g WHERE g.project_id = p.id), '{}') \
           FROM engine_projects p WHERE p.org_id = $1 ORDER BY p.key",
    )
    .bind(c.org_id)
    .fetch_all(conn)
    .await?;
    for (id, key, marker, slugs) in rows {
        let dir = format!("engine-projects/{key}");
        let mut paths = vec![c.path(&format!("{dir}/project.yaml"))];
        for (n, slug) in slugs.iter().enumerate() {
            let name = huxley_packs::knowledge::file_name(n, slugs.len(), slug);
            paths.push(c.path(&format!("{dir}/knowledge/{name}")));
        }
        out.push(Item {
            kind: "engine_project",
            id,
            key,
            paths,
            marker,
            version: None,
            tags: Vec::new(),
            project: None,
        });
    }
    Ok(())
}

/// Tags as a file field: left out when there are none.
fn tags_field(item: &Item) -> Value {
    if item.tags.is_empty() {
        Value::Null
    } else {
        json!(item.tags)
    }
}

async fn workflows(
    conn: &mut PgConnection,
    c: &Scope<'_>,
    folders: &Folders,
    out: &mut Vec<Item>,
) -> EngineResult<()> {
    let rows: Vec<(Uuid, String, Option<Uuid>, i32)> = sqlx::query_as(
        "SELECT id, key, folder_id, current_version FROM workflows \
          WHERE org_id = $1 AND status = 'active' AND current_version IS NOT NULL \
            AND ($2 OR NOT system) ORDER BY key",
    )
    .bind(c.org_id)
    .bind(c.include_system)
    .fetch_all(conn)
    .await?;
    for (id, key, folder, version) in rows {
        let path = format!("workflows/{}{key}.yaml", folder_path(folders, folder));
        out.push(versioned(c, "workflow", id, key, &path, version));
    }
    Ok(())
}

async fn forms(
    conn: &mut PgConnection,
    c: &Scope<'_>,
    folders: &Folders,
    out: &mut Vec<Item>,
) -> EngineResult<()> {
    let rows: Vec<(Uuid, String, Option<Uuid>, String)> = sqlx::query_as(
        "SELECT id, key, folder_id, \
                to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
           FROM forms WHERE org_id = $1 AND NOT archived AND current_version IS NOT NULL \
            AND ($2 OR NOT system) ORDER BY key",
    )
    .bind(c.org_id)
    .bind(c.include_system)
    .fetch_all(conn)
    .await?;
    for (id, key, folder, changed) in rows {
        let path = format!("forms/{}{key}.yaml", folder_path(folders, folder));
        out.push(Item {
            kind: "form",
            id,
            paths: vec![c.path(&path)],
            key,
            marker: changed,
            version: None,
            tags: Vec::new(),
            project: None,
        });
    }
    Ok(())
}

async fn scripts(
    conn: &mut PgConnection,
    c: &Scope<'_>,
    folders: &Folders,
    out: &mut Vec<Item>,
) -> EngineResult<()> {
    let rows: Vec<(Uuid, String, Option<Uuid>, i32, String)> = sqlx::query_as(
        "SELECT id, key, folder_id, current_version, language::text FROM scripts \
          WHERE org_id = $1 AND NOT archived AND current_version IS NOT NULL \
            AND ($2 OR NOT system) ORDER BY key",
    )
    .bind(c.org_id)
    .bind(c.include_system)
    .fetch_all(conn)
    .await?;
    for (id, key, folder, version, language) in rows {
        let stem = format!("scripts/{}{key}", folder_path(folders, folder));
        let mut item = versioned(c, "script", id, key, &format!("{stem}.yaml"), version);
        item.paths
            .push(c.path(&format!("{stem}.{}", extension(&language))));
        out.push(item);
    }
    Ok(())
}

async fn snippets(
    conn: &mut PgConnection,
    c: &Scope<'_>,
    folders: &Folders,
    out: &mut Vec<Item>,
) -> EngineResult<()> {
    let rows: Vec<(Uuid, String, Option<Uuid>, i32)> = sqlx::query_as(
        "SELECT id, key, folder_id, current_version FROM snippets \
          WHERE org_id = $1 AND NOT archived AND current_version IS NOT NULL \
            AND ($2 OR NOT system) ORDER BY key",
    )
    .bind(c.org_id)
    .bind(c.include_system)
    .fetch_all(conn)
    .await?;
    for (id, key, folder, version) in rows {
        let path = format!("snippets/{}{key}.yaml", folder_path(folders, folder));
        out.push(versioned(c, "snippet", id, key, &path, version));
    }
    Ok(())
}

/// Reports and report blocks (ADR-133), and widgets (ADR-134): their
/// published versions.
async fn reports(
    conn: &mut PgConnection,
    c: &Scope<'_>,
    folders: &Folders,
    out: &mut Vec<Item>,
) -> EngineResult<()> {
    for (kind, table, dir) in [
        ("report", "reports", "reports"),
        ("report_block", "report_blocks", "report-blocks"),
        ("widget", "widgets", "widgets"),
    ] {
        let rows: Vec<(Uuid, String, Option<Uuid>, i32)> =
            sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "SELECT id, key, folder_id, current_version FROM {table} \
              WHERE org_id = $1 AND NOT archived AND current_version IS NOT NULL \
                AND ($2 OR NOT system) ORDER BY key"
            )))
            .bind(c.org_id)
            .bind(c.include_system)
            .fetch_all(&mut *conn)
            .await?;
        for (id, key, folder, version) in rows {
            let path = format!("{dir}/{}{key}.yaml", folder_path(folders, folder));
            out.push(versioned(c, kind, id, key, &path, version));
        }
    }
    Ok(())
}

/// Shared dashboards (ADR-134): their published versions, in their folders
/// (personal ones stay out of the repository, and built-in ones unless
/// system items are included, like built-in packs' items). An
/// organization's own version of a built-in dashboard (sc-170) never goes:
/// it's a change to the built-in for that organization, not a dashboard of
/// its own, and it can't be installed anywhere else as one.
async fn dashboards(
    conn: &mut PgConnection,
    c: &Scope<'_>,
    folders: &Folders,
    out: &mut Vec<Item>,
) -> EngineResult<()> {
    let rows: Vec<(Uuid, String, Option<Uuid>, i32)> = sqlx::query_as(
        "SELECT id, key, folder_id, current_version FROM dashboards \
          WHERE org_id = $1 AND owner_user_id IS NULL AND current_version IS NOT NULL \
            AND override_of IS NULL AND ($2 OR (builtin IS NULL AND NOT system)) ORDER BY key",
    )
    .bind(c.org_id)
    .bind(c.include_system)
    .fetch_all(&mut *conn)
    .await?;
    for (id, key, folder, version) in rows {
        let path = format!("dashboards/{}{key}.yaml", folder_path(folders, folder));
        out.push(versioned(c, "dashboard", id, key, &path, version));
    }
    Ok(())
}

async fn integrations(
    conn: &mut PgConnection,
    c: &Scope<'_>,
    _folders: &Folders,
    out: &mut Vec<Item>,
) -> EngineResult<()> {
    // The overlay (edits made here to an imported spec) isn't versioned,
    // so it's part of the marker.
    // Integrations installed by a built-in pack are left out unless asked
    // for, like built-in items of the kinds kept in a System folder.
    let rows: Vec<(Uuid, String, i32, String, bool)> = sqlx::query_as(
        "SELECT i.id, i.key, i.current_version, md5(i.overlay::text), i.overlay <> '{}'::jsonb \
           FROM integrations i \
          WHERE i.org_id = $1 AND i.current_version IS NOT NULL \
            AND ($2 OR NOT EXISTS (SELECT 1 FROM pack_installs p, \
                     jsonb_each_text(COALESCE(p.items -> 'integrations', '{}')) AS e (key, id) \
                     WHERE p.trust = 'built_in' AND p.org_id = i.org_id AND e.id = i.id::text)) \
          ORDER BY i.key",
    )
    .bind(c.org_id)
    .bind(c.include_system)
    .fetch_all(conn)
    .await?;
    for (id, key, version, overlay, has_overlay) in rows {
        let mut item = versioned(
            c,
            "integration",
            id,
            key.clone(),
            &format!("integrations/{key}.yaml"),
            version,
        );
        item.marker = format!("v{version}:{overlay}");
        if has_overlay {
            item.paths
                .push(c.path(&format!("integrations/{key}.overlay.yaml")));
        }
        out.push(item);
    }
    Ok(())
}

async fn kb_templates(
    conn: &mut PgConnection,
    c: &Scope<'_>,
    _folders: &Folders,
    out: &mut Vec<Item>,
) -> EngineResult<()> {
    // Templates count their changes, but don't keep their versions.
    let rows: Vec<(Uuid, String, i32)> =
        sqlx::query_as("SELECT id, key, version FROM kb_templates WHERE org_id = $1 ORDER BY key")
            .bind(c.org_id)
            .fetch_all(conn)
            .await?;
    for (id, key, version) in rows {
        let path = format!("kb-templates/{key}.yaml");
        let mut item = versioned(c, "kb_template", id, key, &path, version);
        item.version = None;
        out.push(item);
    }
    Ok(())
}

pub(super) async fn tracked(conn: &mut PgConnection, id: Uuid) -> EngineResult<Vec<Tracked>> {
    let rows: Vec<(String, Uuid, String, Vec<String>, String)> = sqlx::query_as(
        "SELECT kind, item_id, key, paths, marker FROM git_sync_files WHERE connection_id = $1",
    )
    .bind(id)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(kind, id, key, paths, marker)| Tracked {
            kind,
            id,
            key,
            paths,
            marker,
        })
        .collect())
}

/// A value as a YAML file, `first` keys first and the rest sorted. Empty
/// fields (a form with no description) are left out.
fn yaml(item: &Item, value: &Value, first: &[&str]) -> EngineResult<String> {
    let mut value = value.clone();
    if let Value::Object(map) = &mut value {
        map.retain(|_, v| !v.is_null());
    }
    huxley_hwf::yaml::to_yaml_with(&value, first)
        .map_err(|e| EngineError::Document(format!("{} {}: {e}", label(item.kind), item.key)))
}

/// A form, script or snippet as its file (ADR-130).
fn document(item: &Item, kind: ItemKind, flat: &Value) -> EngineResult<String> {
    huxley_hwf::item::to_file(kind, &item.key, flat)
        .map_err(|e| EngineError::Document(format!("{} {}: {e}", label(item.kind), item.key)))
}

/// An item's files as they should be.
pub(super) async fn render(conn: &mut PgConnection, item: &Item) -> EngineResult<File> {
    match item.kind {
        "workflow" => render_workflow(conn, item).await,
        "form" => render_form(conn, item).await,
        "script" => render_script(conn, item).await,
        "snippet" => render_snippet(conn, item).await,
        "report" | "report_block" | "widget" => render_report(conn, item).await,
        "dashboard" => render_dashboard(conn, item).await,
        "integration" => render_integration(conn, item).await,
        "kb_template" => render_kb_template(conn, item).await,
        "engine_project" => render_engine_project(conn, item).await,
        other => Err(EngineError::Document(format!(
            "git sync can't write {other}"
        ))),
    }
}

async fn render_workflow(conn: &mut PgConnection, item: &Item) -> EngineResult<File> {
    let (document, notes, by): (Value, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT v.document, v.notes, u.display_name FROM workflow_versions v \
           LEFT JOIN users u ON u.id = v.published_by \
          WHERE v.workflow_id = $1 AND v.version = $2",
    )
    .bind(item.id)
    .bind(item.version)
    .fetch_one(conn)
    .await?;
    let mut document = document;
    // The workflow's tags now, whatever the version once said.
    if let Some(metadata) = document.get_mut("metadata").and_then(Value::as_object_mut) {
        if item.tags.is_empty() {
            metadata.remove("tags");
        } else {
            metadata.insert("tags".to_owned(), json!(item.tags));
        }
        // And the project it's in now.
        match &item.project {
            Some(key) => {
                metadata.insert("project".to_owned(), json!(key));
            }
            None => {
                metadata.remove("project");
            }
        }
    }
    let content = huxley_hwf::yaml::to_file(&document)
        .map_err(|e| EngineError::Document(format!("workflow {}: {e}", item.key)))?;
    Ok(File {
        contents: vec![content],
        notes,
        by,
    })
}

async fn render_form(conn: &mut PgConnection, item: &Item) -> EngineResult<File> {
    let (name, description, schema, ui): (String, Option<String>, Value, Value) = sqlx::query_as(
        "SELECT f.name, f.description, v.schema, v.ui FROM forms f \
               JOIN form_versions v ON v.form_id = f.id AND v.version = f.current_version \
              WHERE f.id = $1",
    )
    .bind(item.id)
    .fetch_one(conn)
    .await?;
    let file = json!({ "name": name, "description": description, "tags": tags_field(item),
                       "project": project_field(item), "schema": schema, "ui": ui });
    Ok(File {
        contents: vec![document(item, ItemKind::Form, &file)?],
        notes: None,
        by: None,
    })
}

async fn render_script(conn: &mut PgConnection, item: &Item) -> EngineResult<File> {
    type Row = (
        String,
        Option<String>,
        String,
        String,
        Value,
        Value,
        Option<String>,
        Option<String>,
    );
    let (name, description, language, source, parameters, secrets, notes, by): Row = sqlx::query_as(
        "SELECT s.name, s.description, s.language::text, v.source, v.parameters, v.secrets, v.notes, u.display_name \
           FROM scripts s JOIN script_versions v ON v.script_id = s.id AND v.version = $2 \
           LEFT JOIN users u ON u.id = v.created_by WHERE s.id = $1",
    )
    .bind(item.id)
    .bind(item.version)
    .fetch_one(conn)
    .await?;
    let meta = json!({ "name": name, "description": description, "tags": tags_field(item),
                       "project": project_field(item), "language": language,
                       "parameters": parameters,
                       // Allowed vault items are this installation's IDs:
                       // left out, like the vault itself.
                       "secrets": huxley_scripts::portable_slots(&huxley_scripts::slots_of(&secrets)) });
    Ok(File {
        contents: vec![document(item, ItemKind::Script, &meta)?, source],
        notes,
        by,
    })
}

async fn render_snippet(conn: &mut PgConnection, item: &Item) -> EngineResult<File> {
    type Row = (
        String,
        Option<String>,
        String,
        String,
        Option<String>,
        Option<String>,
    );
    let (name, description, format, content, notes, by): Row = sqlx::query_as(
        "SELECT s.name, s.description, s.format, v.content, v.notes, u.display_name \
           FROM snippets s JOIN snippet_versions v ON v.snippet_id = s.id AND v.version = $2 \
           LEFT JOIN users u ON u.id = v.created_by WHERE s.id = $1",
    )
    .bind(item.id)
    .bind(item.version)
    .fetch_one(conn)
    .await?;
    let file = json!({ "name": name, "description": description, "tags": tags_field(item),
                       "project": project_field(item), "format": format, "content": content });
    Ok(File {
        contents: vec![document(item, ItemKind::Snippet, &file)?],
        notes,
        by,
    })
}

async fn render_dashboard(conn: &mut PgConnection, item: &Item) -> EngineResult<File> {
    let (name, description, spec, notes, by): (
        String,
        Option<String>,
        Value,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT d.name, d.description, v.spec, v.notes, u.display_name \
           FROM dashboards d JOIN dashboard_versions v ON v.dashboard_id = d.id AND v.version = $2 \
           LEFT JOIN users u ON u.id = v.created_by WHERE d.id = $1",
    )
    .bind(item.id)
    .bind(item.version)
    .fetch_one(conn)
    .await?;
    let file = json!({ "name": name, "description": description, "tags": tags_field(item),
                       "project": project_field(item),
                       "range": spec["range"], "cells": spec["cells"] });
    Ok(File {
        contents: vec![document(item, ItemKind::Dashboard, &file)?],
        notes,
        by,
    })
}

async fn render_report(conn: &mut PgConnection, item: &Item) -> EngineResult<File> {
    let (table, versions, fk, kind) = match item.kind {
        "report" => ("reports", "report_versions", "report_id", ItemKind::Report),
        "widget" => ("widgets", "widget_versions", "widget_id", ItemKind::Widget),
        _ => (
            "report_blocks",
            "report_block_versions",
            "block_id",
            ItemKind::ReportBlock,
        ),
    };
    let (name, description, spec, notes, by): (
        String,
        Option<String>,
        Value,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT r.name, r.description, v.spec, v.notes, u.display_name \
           FROM {table} r JOIN {versions} v ON v.{fk} = r.id AND v.version = $2 \
           LEFT JOIN users u ON u.id = v.created_by WHERE r.id = $1"
    )))
    .bind(item.id)
    .bind(item.version)
    .fetch_one(conn)
    .await?;
    let mut file = spec;
    if let Some(map) = file.as_object_mut() {
        map.insert("name".into(), json!(name));
        map.insert("description".into(), json!(description));
        map.insert("tags".into(), tags_field(item));
        map.insert("project".into(), project_field(item));
    }
    Ok(File {
        contents: vec![document(item, kind, &file)?],
        notes,
        by,
    })
}

async fn render_integration(conn: &mut PgConnection, item: &Item) -> EngineResult<File> {
    let (spec, overlay, by): (Value, Value, Option<String>) = sqlx::query_as(
        "SELECT v.spec, i.overlay, u.display_name FROM integrations i \
           JOIN integration_versions v ON v.integration_id = i.id AND v.version = $2 \
           LEFT JOIN users u ON u.id = v.imported_by WHERE i.id = $1",
    )
    .bind(item.id)
    .bind(item.version)
    .fetch_one(conn)
    .await?;
    let mut contents = vec![yaml(
        item,
        &spec,
        &[
            "openapi",
            "swagger",
            "info",
            "servers",
            "host",
            "basePath",
            "paths",
            "components",
        ],
    )?];
    if item.paths.len() > 1 {
        contents.push(yaml(item, &overlay, &[])?);
    }
    Ok(File {
        contents,
        notes: None,
        by,
    })
}

async fn render_kb_template(conn: &mut PgConnection, item: &Item) -> EngineResult<File> {
    type Row = (String, Option<String>, String, String, String, Vec<String>);
    let (name, description, title, body, visibility, tags): Row = sqlx::query_as(
        "SELECT name, description, title, body, visibility, tags FROM kb_templates WHERE id = $1",
    )
    .bind(item.id)
    .fetch_one(conn)
    .await?;
    let file = json!({ "name": name, "description": description, "title": title,
                       "visibility": visibility, "tags": tags, "body": body });
    Ok(File {
        contents: vec![yaml(
            item,
            &file,
            &["name", "description", "title", "visibility", "tags", "body"],
        )?],
        notes: None,
        by: None,
    })
}

async fn render_engine_project(conn: &mut PgConnection, item: &Item) -> EngineResult<File> {
    let (name, description, archived): (String, Option<String>, bool) =
        sqlx::query_as("SELECT name, description, archived FROM engine_projects WHERE id = $1")
            .bind(item.id)
            .fetch_one(&mut *conn)
            .await?;
    let pages: Vec<(String, String)> = sqlx::query_as(
        "SELECT title, body FROM engine_project_pages WHERE project_id = $1 ORDER BY position, slug",
    )
    .bind(item.id)
    .fetch_all(&mut *conn)
    .await?;
    let file = json!({ "name": name, "description": description, "tags": tags_field(item),
                       "archived": archived });
    let mut contents = vec![yaml(
        item,
        &file,
        &["name", "description", "tags", "archived"],
    )?];
    contents.extend(
        pages
            .iter()
            .map(|(title, body)| huxley_packs::knowledge::render(title, body)),
    );
    // The pages were listed for the paths in the same transaction, so they
    // line up.
    contents.truncate(item.paths.len());
    Ok(File {
        contents,
        notes: None,
        by: None,
    })
}
