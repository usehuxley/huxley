//! Installing packs (ADR-028): what a pack would add to an organization
//! (the review), and adding it. Upgrading a pack replaces only what it
//! installed; anything else with the same key is a conflict, never
//! overwritten. Workflows arrive published, with their triggers (but
//! `manual`) switched off: nothing runs on its own until someone switches
//! a trigger on. On an upgrade, triggers on in the live version stay on.

use std::collections::{BTreeMap, BTreeSet};

use huxley_core::RequestContext;
use huxley_db::engine_project_pages;
use huxley_db::engine_projects::{self, EngineProject};
use huxley_db::folders::{self, FolderKind};
use huxley_db::origin::{PackOrigin, Versioned};
use huxley_hwf::item::ItemKind;
use huxley_packs::knowledge::PageFile;
use huxley_packs::{Pack, Trust};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

/// The kinds of things a pack adds.
pub const KINDS: [&str; 14] = [
    "frameworks",
    "standards",
    "datasets",
    "integrations",
    "workflows",
    "forms",
    "scripts",
    "snippets",
    "reports",
    "report_blocks",
    "widgets",
    "dashboards",
    "kb_templates",
    "templates",
];

/// What installing would do to one item.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReviewItem {
    pub kind: String,
    pub key: String,
    /// `add`, `update` (installed by this pack before) or `conflict`
    /// (something else has this key: installing is refused).
    pub action: String,
    /// An update replaces changes made here since the pack installed it
    /// (they stay in the item's version history).
    pub changed_here: bool,
    /// The item's files in the pack, to read before installing.
    pub files: Vec<ReviewFile>,
    /// An integration this upgrades whose pack brings an overlay different
    /// from the one installed: the installer chooses to replace it
    /// (`replaceOverlays` when installing) or keep it (the default).
    pub overlay_choice: Option<OverlayChoice>,
    /// An item this upgrades that has unpublished changes (a draft): kept,
    /// and the item not upgraded, unless the installer picks the pack's
    /// version (`replaceDrafts`, as `kind/key`).
    pub draft_choice: bool,
    /// A form or snippet this upgrades whose name, description or (a form)
    /// where it's offered differ from the pack's: kept unless the installer
    /// picks the pack's (`replaceSettings`, as `kind/key`).
    pub settings_choice: Option<SettingsChoice>,
    /// For an update: the item's files that would change, installed and
    /// pack versions side by side (normalized, so only real changes show).
    pub changes: Vec<FileChange>,
    /// For a workflow update: what the pack's version changes in its inputs
    /// and outputs, and whom that breaks.
    pub workflow_impact: Option<huxley_workflows::Impact>,
    /// For an integration update: what the pack's spec changes, and the
    /// published workflows it would break.
    pub integration_impact: Option<huxley_integrations::store::UpdatePreview>,
}

/// One of an item's files as installed and as the pack has it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    /// For highlighting (structured files are compared as YAML).
    pub language: String,
    /// As installed (empty: there's no such file installed).
    pub installed: String,
    /// As the pack has it (empty: the pack doesn't have it).
    pub pack: String,
}

/// The settings installed for an item a pack upgrades, to compare with the
/// pack's.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingsChoice {
    /// The installed settings, as JSON.
    pub installed: String,
    /// The pack's, as JSON.
    pub pack: String,
}

/// Something the installed version added that the new one doesn't have.
/// It stays (never deleted); the installer may archive it
/// (`archiveRemoved`, as `kind/key`) where it can be archived.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RemovedItem {
    pub kind: String,
    pub key: String,
    pub archivable: bool,
}

/// What the installer chose for an upgrade (items as `kind/key`, overlays
/// by integration key). Anything not listed keeps what's installed.
#[derive(Debug, Clone, Default)]
pub struct InstallChoices {
    pub replace_overlays: BTreeSet<String>,
    pub replace_drafts: BTreeSet<String>,
    pub replace_settings: BTreeSet<String>,
    pub archive_removed: BTreeSet<String>,
    /// The connection chosen for each of the pack's connections, by alias.
    /// The rest get the suggested one (see [`crate::pack_connections`]).
    pub connections: BTreeMap<String, Uuid>,
    /// Keep the workflows' triggers as the pack has them, instead of
    /// switching them off: for built-in packs Huxley installs itself
    /// ([`crate::required_packs`]), which must work as soon as they're in.
    pub triggers_on: bool,
}

/// The overlay installed for an integration a pack upgrades, to compare
/// with the pack's (`integrations/<key>.overlay.json` in its files).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OverlayChoice {
    /// The installed overlay, as JSON (`{}` when it has no edits).
    pub installed: String,
}

/// One of an item's files, as text.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReviewFile {
    pub path: String,
    /// For highlighting: `yaml`, `json`, `powershell`, `python`,
    /// `javascript`, `markdown`, `html` or `text`.
    pub language: String,
    pub text: String,
    /// Longer than shown: only the first [`MAX_REVIEW_TEXT`] bytes are.
    pub truncated: bool,
}

/// The most of one file a review shows.
const MAX_REVIEW_TEXT: usize = 512 * 1024;

/// An item's files: those named `<folder>/<key>.<ext>` (a script's source
/// and its metadata, say).
fn item_files(pack: &Pack, kind: &str, key: &str) -> Vec<ReviewFile> {
    let prefix = format!("{}/{key}.", kind.replace('_', "-"));
    pack.files()
        .iter()
        .filter(|(path, _)| path.starts_with(&prefix))
        .filter_map(|(path, bytes)| Some(review_file(path, std::str::from_utf8(bytes).ok()?)))
        .collect()
}

/// A file, as a review shows it.
fn review_file(path: &str, text: &str) -> ReviewFile {
    let language = match path.rsplit('.').next().unwrap_or_default() {
        "yaml" | "yml" => "yaml",
        "json" => "json",
        "ps1" => "powershell",
        "py" => "python",
        "js" => "javascript",
        "md" => "markdown",
        "html" => "html",
        _ => "text",
    };
    let truncated = text.len() > MAX_REVIEW_TEXT;
    let mut end = text.len().min(MAX_REVIEW_TEXT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    ReviewFile {
        path: path.to_owned(),
        language: language.to_owned(),
        text: text[..end].to_owned(),
        truncated,
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReviewScript {
    pub key: String,
    pub language: String,
}

/// What a pack would add, for an admin to approve.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub upload_id: Uuid,
    pub key: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub publisher: String,
    pub trust: Trust,
    /// The version already installed in this organization, if any.
    pub installed_version: Option<String>,
    /// `new` (not installed here), `upgrade`, `same` (reinstalling the
    /// installed version) or `downgrade` (older than the installed one).
    pub version_change: String,
    /// How who vouches for it changed since the installed version, when
    /// that's worth a warning (another signing key, no longer signed…).
    pub trust_change: Option<String>,
    pub items: Vec<ReviewItem>,
    /// What the installed version added that this one doesn't.
    pub removed: Vec<RemovedItem>,
    /// Hosts its integrations and HTTP steps call.
    pub egress: Vec<String>,
    pub scripts: Vec<ReviewScript>,
    /// The engine project its items go in, and its knowledge pages.
    pub project: Option<ReviewProject>,
    /// The connections its workflows need, and which of the
    /// organization's connections each would use.
    pub connections: Vec<crate::pack_connections::PackConnection>,
}

/// What installing does with a pack's engine project (ADR-127).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReviewProject {
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    /// `add` (the organization has no project with this key: installing
    /// makes it), `join` (it has one: the items go in it) or `archived` (it
    /// has one, archived: restore it to install the pack).
    pub action: String,
    /// The name of the organization's project with this key, if it has one.
    pub existing_name: Option<String>,
    pub pages: Vec<ReviewPage>,
}

/// What installing does with one knowledge page.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReviewPage {
    pub slug: String,
    pub title: String,
    /// `add`; `update` (the pack installed it and it wasn't changed here:
    /// the pack's replaces it); `same` (no change); `kept_edited` (the pack
    /// installed it, but it was changed here since: yours stays);
    /// `kept_existing` (a page here with its slug that the pack didn't
    /// install: it stays); or `removed` (the installed version had it, this
    /// one doesn't: it stays).
    pub action: String,
    /// The page's file in the pack (none when it's `removed`).
    pub files: Vec<ReviewFile>,
    /// For an `update`, `kept_edited` or `kept_existing` page that differs:
    /// the page here and the pack's, side by side.
    pub changes: Vec<FileChange>,
}

/// What an install created or updated, by kind then key.
pub type Items = BTreeMap<String, BTreeMap<String, Uuid>>;

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("{0}")]
    Content(String),
    #[error("{kind} {key:?} already exists here and wasn't installed by this pack")]
    Conflict { kind: String, key: String },
    #[error("the engine project {0:?} is archived here: restore it to install this pack")]
    ArchivedProject(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

fn keys<'a>(pack: &'a Pack, kind: &str) -> &'a [String] {
    let c = &pack.manifest.contents;
    match kind {
        "integrations" => &c.integrations,
        "workflows" => &c.workflows,
        "forms" => &c.forms,
        "scripts" => &c.scripts,
        "snippets" => &c.snippets,
        "reports" => &c.reports,
        "report_blocks" => &c.report_blocks,
        "widgets" => &c.widgets,
        "dashboards" => &c.dashboards,
        "kb_templates" => &c.kb_templates,
        "datasets" => &c.datasets,
        "frameworks" => &c.frameworks,
        "standards" => &c.standards,
        _ => &c.templates,
    }
}

/// The id of the item of `kind` with `key` in `org_id`, if there is one.
pub(crate) async fn existing(
    conn: &mut PgConnection,
    org_id: Uuid,
    kind: &str,
    key: &str,
) -> sqlx::Result<Option<Uuid>> {
    let table = match kind {
        "integrations" => "integrations",
        "workflows" => "workflows",
        "forms" => "forms",
        "scripts" => "scripts",
        "snippets" => "snippets",
        "reports" => "reports",
        "report_blocks" => "report_blocks",
        "widgets" => "widgets",
        "dashboards" => "dashboards",
        "kb_templates" => "kb_templates",
        "datasets" => "datasets",
        // Templates have no key: a pack's own are tracked by id.
        _ => return Ok(None),
    };
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM {table} WHERE org_id = $1 AND key = $2"
    )))
    .bind(org_id)
    .bind(key)
    .fetch_optional(conn)
    .await
}

/// The pack's earlier install in `org_id`: its version and items.
/// The installed version's record: its version, items, trust, signing key
/// and the tags it gave each item.
struct PreviousInstall {
    version: String,
    items: Items,
    trust: String,
    signer: Option<String>,
    item_tags: BTreeMap<String, Vec<String>>,
}

async fn previous_install(
    conn: &mut PgConnection,
    org_id: Uuid,
    pack_key: &str,
) -> sqlx::Result<Option<PreviousInstall>> {
    let row: Option<(String, Json, String, Option<String>, Json)> = sqlx::query_as(
        "SELECT version, items, trust, signer, item_tags FROM pack_installs \
          WHERE org_id = $1 AND pack_key = $2",
    )
    .bind(org_id)
    .bind(pack_key)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(
        |(version, items, trust, signer, item_tags)| PreviousInstall {
            version,
            items: serde_json::from_value(items).unwrap_or_default(),
            trust,
            signer,
            item_tags: serde_json::from_value(item_tags).unwrap_or_default(),
        },
    ))
}

async fn installed(
    conn: &mut PgConnection,
    org_id: Uuid,
    pack_key: &str,
) -> sqlx::Result<Option<(String, Items)>> {
    let row: Option<(String, Json)> = sqlx::query_as(
        "SELECT version, items FROM pack_installs WHERE org_id = $1 AND pack_key = $2",
    )
    .bind(org_id)
    .bind(pack_key)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|(version, items)| (version, serde_json::from_value(items).unwrap_or_default())))
}

fn host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let host = host.split(':').next()?;
    (!host.is_empty() && !host.contains("{{")).then(|| host.to_ascii_lowercase())
}

/// Collects the hosts of literal `http.request`, `graphql.request` and
/// `feed.read` URLs in a document.
fn walk(value: &Json, hosts: &mut BTreeSet<String>) {
    match value {
        Json::Object(map) => {
            let calls = map.get("type").and_then(Json::as_str);
            if matches!(
                calls,
                Some("http.request" | "graphql.request" | "feed.read")
            ) && let Some(url) = map.get("with").and_then(|w| w["url"].as_str())
            {
                hosts.extend(host(url));
            }
            map.values().for_each(|v| walk(v, hosts));
        }
        Json::Array(items) => items.iter().for_each(|v| walk(v, hosts)),
        _ => {}
    }
}

/// Hosts the pack's integrations and literal `http.request`,
/// `graphql.request` and `feed.read` URLs reach.
fn egress(pack: &Pack) -> Vec<String> {
    let mut hosts = BTreeSet::new();
    for key in keys(pack, "integrations") {
        if let Some(text) = pack.text(&format!("integrations/{key}.yaml"))
            && let Ok(spec) = huxley_integrations::parse(text)
            && let Ok(imported) = huxley_integrations::import_value(spec)
        {
            for server in &imported.definition.servers {
                hosts.extend(host(&server.url));
            }
            for scheme in &imported.definition.auth_schemes {
                let text = serde_json::to_string(&scheme.kind).unwrap_or_default();
                for part in text.split('"').filter(|p| p.starts_with("http")) {
                    hosts.extend(host(part));
                }
            }
        }
    }
    for kind in ["workflows", "templates"] {
        for key in keys(pack, kind) {
            if let Some(text) = pack.text(&format!("{kind}/{key}.yaml"))
                && let Ok(doc) = serde_saphyr::from_str::<Json>(text)
            {
                walk(&doc, &mut hosts);
            }
        }
    }
    hosts.into_iter().collect()
}

#[derive(Deserialize)]
struct ScriptMeta {
    name: String,
    #[serde(default)]
    description: Option<String>,
    language: huxley_scripts::Language,
    #[serde(default)]
    parameters: Option<Json>,
    /// Secret slots a Huxley Agent run fills from the vault.
    #[serde(default)]
    secrets: Vec<huxley_scripts::SecretSlot>,
    /// Read by [`pack_tags`].
    #[serde(default, rename = "tags")]
    _tags: Vec<String>,
}

/// The tag names a pack gives an item: `tags` in its file (a workflow's
/// `metadata.tags`). Installing adds them, making tags that don't exist.
fn pack_tags(pack: &Pack, kind: &str, key: &str) -> Result<Vec<String>, InstallError> {
    if ItemKind::of_folder(kind).is_some() {
        return names(kind, key, &item_flat(pack, kind, key)?["tags"]);
    }
    let (path, yaml) = match kind {
        "datasets" => (format!("datasets/{key}.json"), false),
        "workflows" => (format!("workflows/{key}.yaml"), true),
        _ => return Ok(Vec::new()),
    };
    let text = pack.text(&path).unwrap_or_default();
    let file: Json = if yaml {
        serde_saphyr::from_str(text).map_err(|e| content_error(kind, key, e))?
    } else {
        serde_json::from_str(text).map_err(|e| content_error(kind, key, e))?
    };
    let tags = if kind == "workflows" {
        &file["metadata"]["tags"]
    } else {
        &file["tags"]
    };
    names(kind, key, tags)
}

/// A file's `tags`: a list of names.
fn names(kind: &str, key: &str, tags: &Json) -> Result<Vec<String>, InstallError> {
    match tags {
        Json::Null => Ok(Vec::new()),
        Json::Array(names) => names
            .iter()
            .map(|n| {
                n.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| content_error(kind, key, "tags are names"))
            })
            .collect(),
        _ => Err(content_error(kind, key, "tags are a list of names")),
    }
}

/// A pack's form, script or snippet (`<kind>/<key>.yaml`, ADR-130) as its
/// flat fields. A pack's items carry no project: the pack is one.
fn item_flat(pack: &Pack, kind: &str, key: &str) -> Result<Json, InstallError> {
    let item = ItemKind::of_folder(kind)
        .ok_or_else(|| content_error(kind, key, "not a form, script, snippet or report"))?;
    let dir = kind.replace('_', "-");
    let text = pack
        .text(&format!("{dir}/{key}.yaml"))
        .ok_or_else(|| content_error(kind, key, format!("no {dir}/{key}.yaml")))?;
    let mut flat =
        huxley_hwf::item::parse(item, Some(key), text).map_err(|e| content_error(kind, key, e))?;
    if let Some(map) = flat.as_object_mut() {
        map.remove("project");
    }
    Ok(flat)
}

/// The entity type of a pack's kind of item that takes tags.
fn taggable(kind: &str) -> Option<&'static str> {
    match kind {
        "forms" => Some(huxley_entity::FORM),
        "scripts" => Some(huxley_entity::SCRIPT),
        "snippets" => Some(huxley_entity::SNIPPET),
        "reports" => Some(huxley_entity::REPORT),
        "report_blocks" => Some(huxley_entity::REPORT_BLOCK),
        "widgets" => Some(huxley_entity::WIDGET),
        "dashboards" => Some(huxley_entity::DASHBOARD),
        "datasets" => Some(huxley_entity::DATASET),
        "workflows" => Some(huxley_entity::WORKFLOW),
        _ => None,
    }
}

/// An item's tag names, for exporting it.
async fn tag_names(
    conn: &mut PgConnection,
    entity_type: &str,
    id: Uuid,
) -> Result<Vec<String>, InstallError> {
    Ok(huxley_entity::tags::of_entity(conn, entity_type, id)
        .await
        .map_err(|e| InstallError::Content(e.to_string()))?
        .into_iter()
        .map(|t| t.name)
        .collect())
}

fn script_meta(pack: &Pack, key: &str) -> Result<(ScriptMeta, String), InstallError> {
    let bad = |what: &str| InstallError::Content(format!("scripts/{key}: {what}"));
    let meta: ScriptMeta = serde_json::from_value(item_flat(pack, "scripts", key)?)
        .map_err(|e| bad(&e.to_string()))?;
    let ext = meta.language.extension();
    let source = pack
        .text(&format!("scripts/{key}.{ext}"))
        .ok_or_else(|| bad(&format!("no scripts/{key}.{ext}")))?
        .to_owned();
    Ok((meta, source))
}

/// What installing `pack` in `org_id` would do (as the system: the caller
/// checks access to `org_id`).
pub async fn review(
    conn: &mut PgConnection,
    expr: &huxley_expr::Engine,
    upload_id: Uuid,
    pack: &Pack,
    org_id: Uuid,
    trusted: &[String],
) -> Result<Review, InstallError> {
    let previous = installed(&mut *conn, org_id, &pack.manifest.key).await?;
    let mine = previous.as_ref().map_or_default(|(_, items)| items.clone());
    let mut items = Vec::new();
    for kind in KINDS {
        for key in keys(pack, kind) {
            let ours = mine.get(kind).and_then(|m| m.get(key)).copied();
            let mut changed_here = false;
            let action = match existing(&mut *conn, org_id, kind, key).await? {
                Some(id) if Some(id) == ours => {
                    changed_here =
                        changed_since_install(&mut *conn, &pack.manifest.key, kind, key, id)
                            .await?;
                    "update"
                }
                Some(_) => "conflict",
                None if ours.is_some()
                    && matches!(kind, "templates" | "frameworks" | "standards") =>
                {
                    "update"
                }
                None => "add",
            };
            let extras =
                item_extras(&mut *conn, expr, pack, org_id, kind, key, action, ours).await?;
            items.push(ReviewItem {
                kind: kind.to_owned(),
                key: key.clone(),
                action: action.to_owned(),
                changed_here,
                files: item_files(pack, kind, key),
                overlay_choice: extras.overlay,
                draft_choice: extras.draft,
                settings_choice: extras.settings,
                changes: extras.preview.changes,
                workflow_impact: extras.preview.workflow,
                integration_impact: extras.preview.integration,
            });
        }
    }
    let mut scripts = Vec::new();
    for key in keys(pack, "scripts") {
        let (meta, _) = script_meta(pack, key)?;
        scripts.push(ReviewScript {
            key: key.clone(),
            language: serde_json::to_value(meta.language)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
        });
    }
    let m = &pack.manifest;
    let before = previous_install(&mut *conn, org_id, &m.key).await?;
    let trust = pack.trust(trusted);
    let version_change = match &before {
        None => "new",
        Some(b) => match compare_versions(&m.version, &b.version) {
            std::cmp::Ordering::Greater => "upgrade",
            std::cmp::Ordering::Equal => "same",
            std::cmp::Ordering::Less => "downgrade",
        },
    };
    let trust_change = before
        .as_ref()
        .and_then(|b| trust_change(&b.trust, b.signer.as_deref(), &trust));
    let removed = before
        .as_ref()
        .map_or_default(|b| removed_items(pack, &b.items));
    Ok(Review {
        upload_id,
        key: m.key.clone(),
        name: m.name.clone(),
        version: m.version.clone(),
        description: m.description.clone(),
        publisher: m.publisher.clone(),
        trust,
        installed_version: previous.map(|(v, _)| v),
        version_change: version_change.to_owned(),
        trust_change,
        items,
        removed,
        egress: egress(pack),
        scripts,
        project: review_project(&mut *conn, pack, org_id).await?,
        connections: crate::pack_connections::review(&mut *conn, pack, org_id).await?,
    })
}

/// Whether installing what `review` describes would only replace what the
/// pack itself installed: nothing in it was changed here (items, drafts,
/// settings, overlays, knowledge pages) and nothing else has its keys.
/// Huxley upgrades a required pack on its own only then
/// ([`crate::required_packs::upgrade_in`]).
pub fn untouched(review: &Review) -> bool {
    review.items.iter().all(|i| {
        i.action != "conflict"
            && !i.changed_here
            && !i.draft_choice
            && i.settings_choice.is_none()
            && i.overlay_choice.is_none()
    }) && review.project.as_ref().is_none_or(|p| {
        p.action != "archived" && p.pages.iter().all(|pg| pg.action != "kept_edited")
    })
}

fn content_error(kind: &str, key: &str, e: impl std::fmt::Display) -> InstallError {
    InstallError::Content(format!("{kind}/{key}: {e}"))
}

/// Where an install writes: the caller's transaction and identity, and the
/// organization.
struct Target<'a> {
    conn: &'a mut PgConnection,
    ctx: &'a RequestContext,
    org_id: Uuid,
    /// What the installer chose for an upgrade.
    choices: &'a InstallChoices,
}

impl Target<'_> {
    async fn integration(
        &mut self,
        pack: &Pack,
        key: &str,
        current: Option<Uuid>,
    ) -> Result<Uuid, InstallError> {
        let bad = |e: &dyn std::fmt::Display| content_error("integrations", key, e);
        let spec = pack
            .text(&format!("integrations/{key}.yaml"))
            .unwrap_or_default();
        let overlay = match pack.text(&format!("integrations/{key}.overlay.json")) {
            Some(text) => Some(
                serde_json::from_str::<huxley_integrations::overlay::Overlay>(text)
                    .map_err(|e| bad(&e))?,
            ),
            None => None,
        };
        let Some(id) = current else {
            let detail = huxley_integrations::store::create(
                &mut *self.conn,
                self.ctx,
                self.org_id,
                Some(key),
                spec,
            )
            .await
            .map_err(|e| bad(&e))?;
            // The pack's overlay applies to a new install; on upgrades, your
            // own edits to it stay.
            if let Some(overlay) = overlay {
                huxley_integrations::store::set_overlay(
                    &mut *self.conn,
                    self.ctx,
                    detail.summary.id,
                    overlay,
                )
                .await
                .map_err(|e| bad(&e))?;
            }
            return Ok(detail.summary.id);
        };
        huxley_integrations::store::update(&mut *self.conn, self.ctx, id, spec, None)
            .await
            .map_err(|e| bad(&e))?;
        // On an upgrade the installed overlay stays, unless the installer
        // chose the pack's.
        if let Some(overlay) = overlay
            && self.choices.replace_overlays.contains(key)
        {
            huxley_integrations::store::set_overlay(&mut *self.conn, self.ctx, id, overlay)
                .await
                .map_err(|e| bad(&e))?;
        }
        Ok(id)
    }

    async fn form(
        &mut self,
        pack: &Pack,
        key: &str,
        current: Option<Uuid>,
    ) -> Result<Uuid, InstallError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct FormFile {
            name: String,
            #[serde(default)]
            description: Option<String>,
            schema: Json,
            #[serde(default)]
            ui: Json,
            /// Offered as an Action on a client, contact or ticket.
            #[serde(default)]
            action_for: Option<String>,
            /// Offered to client contacts in the portal.
            #[serde(default)]
            portal: bool,
            #[serde(default)]
            portal_category: Option<String>,
            /// Read by `pack_tags`.
            #[serde(default, rename = "tags")]
            _tags: Vec<String>,
        }
        let file: FormFile = serde_json::from_value(item_flat(pack, "forms", key)?)
            .map_err(|e| content_error("forms", key, e))?;
        let input = huxley_forms::FormInput {
            key: key.to_owned(),
            name: file.name,
            description: file.description,
            schema: file.schema,
            ui: file.ui,
            action_for: file.action_for,
            portal: file.portal,
            portal_category: file.portal_category,
        };
        // A pack's forms arrive published (ADR-122).
        let notes = format!("From pack {} {}", pack.manifest.key, pack.manifest.version);
        let bad = |e: huxley_forms::FormError| content_error("forms", key, e);
        let id = match current {
            Some(id) => id,
            None => {
                huxley_forms::create(&mut *self.conn, self.ctx, self.org_id, &input)
                    .await
                    .map_err(bad)?
                    .id
            }
        };
        // The fields first: the portal setting must suit them.
        huxley_forms::publish_content(
            &mut *self.conn,
            self.ctx,
            id,
            &input.schema,
            &input.ui,
            Some(&notes),
        )
        .await
        .map_err(bad)?;
        // On an upgrade its name, description and where it's offered stay as
        // they are here, unless the installer chose the pack's.
        if current.is_some()
            && !self
                .choices
                .replace_settings
                .contains(&format!("forms/{key}"))
        {
            return Ok(id);
        }
        let details = huxley_forms::FormDetails {
            name: input.name,
            description: input.description,
            action_for: input.action_for,
            portal: input.portal,
            portal_category: input.portal_category,
        };
        huxley_forms::update_details(&mut *self.conn, self.ctx, id, &details)
            .await
            .map_err(bad)?;
        Ok(id)
    }

    /// Imports a framework version (by its key in the pack), returning the
    /// version's id.
    async fn framework(&mut self, pack: &Pack, key: &str) -> Result<Uuid, InstallError> {
        let bad = |e: &dyn std::fmt::Display| content_error("frameworks", key, e);
        let text = pack
            .text(&format!("frameworks/{key}.json"))
            .unwrap_or_default();
        let overrides = huxley_grc::format::Overrides {
            key: Some(key.to_owned()),
            ..huxley_grc::format::Overrides::default()
        };
        let (framework, flat) =
            huxley_grc::format::read(text.as_bytes(), &overrides).map_err(|e| bad(&e))?;
        let imported = huxley_grc::frameworks::import(
            &mut *self.conn,
            self.ctx,
            &framework,
            &flat,
            huxley_grc::frameworks::Source::Pack,
        )
        .await
        .map_err(|e| bad(&e))?;
        Ok(imported.version_id)
    }

    /// Installs a pack's standards library (by its key in the pack).
    async fn standards(&mut self, pack: &Pack, key: &str) -> Result<(), InstallError> {
        let bad = |e: &dyn std::fmt::Display| content_error("standards", key, e);
        let text = pack
            .text(&format!("standards/{key}.json"))
            .unwrap_or_default();
        let lib = huxley_advisory::standards::read(text).map_err(|e| bad(&e))?;
        huxley_advisory::standards::install(&mut *self.conn, self.ctx, &pack.manifest.key, &lib)
            .await
            .map_err(|e| bad(&e))?;
        Ok(())
    }

    async fn dataset(
        &mut self,
        pack: &Pack,
        key: &str,
        current: Option<Uuid>,
    ) -> Result<Uuid, InstallError> {
        let bad = |e: &dyn std::fmt::Display| content_error("datasets", key, e);
        let mut file: Json = serde_json::from_str(
            pack.text(&format!("datasets/{key}.json"))
                .unwrap_or_default(),
        )
        .map_err(|e| bad(&e))?;
        let Some(fields) = file.as_object_mut() else {
            return Err(bad(&"not a dataset definition"));
        };
        fields.insert("key".to_owned(), json!(key));
        fields.remove("tags"); // read by `pack_tags`
        let input: huxley_datasets::DatasetInput =
            serde_json::from_value(file).map_err(|e| bad(&e))?;
        let dataset = match current {
            Some(id) => huxley_datasets::update(&mut *self.conn, self.ctx, id, &input).await,
            None => huxley_datasets::create(&mut *self.conn, self.ctx, self.org_id, &input).await,
        }
        .map_err(|e| bad(&e))?;
        Ok(dataset.id)
    }

    async fn script(
        &mut self,
        pack: &Pack,
        key: &str,
        current: Option<Uuid>,
    ) -> Result<Uuid, InstallError> {
        let (meta, source) = script_meta(pack, key)?;
        // A pack's scripts arrive published (ADR-122).
        let notes = format!("From pack {} {}", pack.manifest.key, pack.manifest.version);
        let script = if let Some(id) = current {
            huxley_scripts::publish_content(
                &mut *self.conn,
                self.ctx,
                id,
                &source,
                meta.parameters.as_ref(),
                &meta.secrets,
                Some(&notes),
            )
            .await
        } else {
            let input = huxley_scripts::NewScript {
                key: key.to_owned(),
                name: meta.name,
                description: meta.description,
                language: meta.language,
                source,
                parameters: meta.parameters,
                // Vault item IDs mean nothing here: a pack's slots come
                // without allowed items.
                secrets: huxley_scripts::portable_slots(&meta.secrets),
            };
            let created = huxley_scripts::create(&mut *self.conn, self.ctx, self.org_id, &input)
                .await
                .map_err(|e| content_error("scripts", key, e))?;
            huxley_scripts::publish(&mut *self.conn, self.ctx, created.summary.id, Some(&notes))
                .await
        }
        .map_err(|e| content_error("scripts", key, e))?;
        Ok(script.summary.id)
    }

    async fn snippet(
        &mut self,
        pack: &Pack,
        key: &str,
        current: Option<Uuid>,
    ) -> Result<Uuid, InstallError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct SnippetFile {
            name: String,
            #[serde(default)]
            description: Option<String>,
            format: huxley_snippets::SnippetFormat,
            content: String,
            /// Read by `pack_tags`.
            #[serde(default, rename = "tags")]
            _tags: Vec<String>,
        }
        let bad = |e: &dyn std::fmt::Display| content_error("snippets", key, e);
        let file: SnippetFile =
            serde_json::from_value(item_flat(pack, "snippets", key)?).map_err(|e| bad(&e))?;
        // A pack's snippets arrive published (ADR-122).
        let notes = format!("From pack {} {}", pack.manifest.key, pack.manifest.version);
        let snippet = if let Some(id) = current {
            // Its name and description stay as they are here, unless the
            // installer chose the pack's; the format follows the content.
            let details = if self
                .choices
                .replace_settings
                .contains(&format!("snippets/{key}"))
            {
                huxley_snippets::SnippetDetails {
                    name: file.name,
                    description: file.description,
                    format: file.format,
                }
            } else {
                let here = huxley_snippets::summary(&mut *self.conn, id)
                    .await
                    .map_err(|e| bad(&e))?;
                huxley_snippets::SnippetDetails {
                    name: here.name,
                    description: here.description,
                    format: file.format,
                }
            };
            // The content first: the new format may need it.
            huxley_snippets::publish_content(
                &mut *self.conn,
                self.ctx,
                id,
                &file.content,
                Some(&notes),
            )
            .await
            .map_err(|e| bad(&e))?;
            huxley_snippets::update_details(&mut *self.conn, self.ctx, id, &details).await
        } else {
            let input = huxley_snippets::NewSnippet {
                key: key.to_owned(),
                name: file.name,
                description: file.description,
                format: file.format,
                content: file.content,
            };
            let created = huxley_snippets::create(&mut *self.conn, self.ctx, self.org_id, &input)
                .await
                .map_err(|e| bad(&e))?;
            huxley_snippets::publish(&mut *self.conn, self.ctx, created.summary.id, Some(&notes))
                .await
        }
        .map_err(|e| bad(&e))?;
        Ok(snippet.summary.id)
    }

    /// Adds a shared dashboard (ADR-134) with its key, or publishes a new
    /// version of the pack's own. Its name and description stay as they are
    /// here unless the installer chose the pack's; its audience and the
    /// portal are this organization's to choose.
    async fn dashboard(
        &mut self,
        pack: &Pack,
        key: &str,
        current: Option<Uuid>,
    ) -> Result<Uuid, InstallError> {
        use huxley_analytics::dashboards;
        let kind = "dashboards";
        let bad = |e: &dyn std::fmt::Display| content_error(kind, key, e);
        let flat = item_flat(pack, kind, key)?;
        let name = flat["name"]
            .as_str()
            .ok_or_else(|| bad(&"metadata.name is missing"))?
            .to_owned();
        let description = flat["description"].as_str().map(str::to_owned);
        let spec: dashboards::DashboardSpec = serde_json::from_value(json!({
            "range": flat.get("range").cloned().unwrap_or(json!("last_30_days")),
            "cells": flat.get("cells").cloned().unwrap_or(json!([])),
        }))
        .map_err(|e| bad(&e))?;
        let notes = format!("From pack {} {}", pack.manifest.key, pack.manifest.version);
        if let Some(id) = current {
            dashboards::publish_spec(&mut *self.conn, self.ctx, id, &spec, Some(&notes))
                .await
                .map_err(|e| bad(&e))?
                .ok_or_else(|| bad(&"it changed while installing"))?;
            if self
                .choices
                .replace_settings
                .contains(&format!("{kind}/{key}"))
            {
                dashboards::update_details(
                    &mut *self.conn,
                    self.ctx,
                    id,
                    &dashboards::DashboardDetails {
                        name,
                        description,
                        portal: None,
                        shared: None,
                    },
                )
                .await
                .map_err(|e| bad(&e))?;
            }
            return Ok(id);
        }
        let created = dashboards::create(
            &mut *self.conn,
            self.ctx,
            self.org_id,
            None,
            Some(key),
            &dashboards::DashboardInput {
                name,
                description,
                spec: Some(spec),
            },
        )
        .await
        .map_err(|e| bad(&e))?;
        created.id.parse().map_err(|e| bad(&e))
    }

    /// Adds a report or report block (ADR-133), or publishes a new version
    /// of the pack's own. Its name and description stay as they are here
    /// unless the installer chose the pack's.
    async fn report(
        &mut self,
        pack: &Pack,
        kind: &str,
        key: &str,
        current: Option<Uuid>,
    ) -> Result<Uuid, InstallError> {
        use huxley_reports::store;
        let bad = |e: &dyn std::fmt::Display| content_error(kind, key, e);
        let item = ItemKind::of_folder(kind).ok_or_else(|| bad(&"not a report"))?;
        let store_kind = match item {
            ItemKind::Report => store::Kind::Report,
            ItemKind::Widget => store::Kind::Widget,
            _ => store::Kind::Block,
        };
        let flat = item_flat(pack, kind, key)?;
        let name = flat["name"]
            .as_str()
            .ok_or_else(|| bad(&"metadata.name is missing"))?
            .to_owned();
        let description = flat["description"].as_str().map(str::to_owned);
        let spec = Json::Object(
            item.spec_keys()
                .iter()
                .filter_map(|k| Some(((*k).to_owned(), flat.get(*k)?.clone())))
                .filter(|(_, v)| !v.is_null())
                .collect(),
        );
        let notes = format!("From pack {} {}", pack.manifest.key, pack.manifest.version);
        let saved = if let Some(id) = current {
            let saved = store::publish_spec(
                &mut *self.conn,
                self.ctx,
                store_kind,
                id,
                &spec,
                Some(&notes),
            )
            .await
            .map_err(|e| bad(&e))?;
            if self
                .choices
                .replace_settings
                .contains(&format!("{kind}/{key}"))
            {
                store::update_details(
                    &mut *self.conn,
                    self.ctx,
                    store_kind,
                    id,
                    &store::ItemDetails { name, description },
                )
                .await
                .map_err(|e| bad(&e))?
            } else {
                saved
            }
        } else {
            let created = store::create(
                &mut *self.conn,
                self.ctx,
                store_kind,
                self.org_id,
                &store::NewItem {
                    key: key.to_owned(),
                    name,
                    description,
                    spec,
                },
            )
            .await
            .map_err(|e| bad(&e))?;
            store::publish(
                &mut *self.conn,
                self.ctx,
                store_kind,
                created.summary.id,
                Some(&notes),
            )
            .await
            .map_err(|e| bad(&e))?
        };
        Ok(saved.summary.id)
    }

    /// Adds a knowledge template, or updates the pack's own, and records
    /// that the pack installed it as it now is.
    async fn kb_template(
        &mut self,
        pack: &Pack,
        key: &str,
        current: Option<Uuid>,
        origin: &PackOrigin,
    ) -> Result<Uuid, InstallError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct TemplateFile {
            name: String,
            #[serde(default)]
            description: Option<String>,
            #[serde(default)]
            title: Option<String>,
            #[serde(default)]
            body: Option<String>,
            #[serde(default)]
            visibility: Option<String>,
            #[serde(default)]
            tags: Option<Vec<String>>,
        }
        use huxley_knowledge::templates;
        let bad = |e: &dyn std::fmt::Display| content_error("kb-templates", key, e);
        let text = pack
            .text(&format!("kb-templates/{key}.yaml"))
            .unwrap_or_default();
        let file: TemplateFile = serde_saphyr::from_str(text).map_err(|e| bad(&e))?;
        let mut input = templates::TemplateInput {
            key: Some(key.to_owned()),
            name: file.name,
            description: file.description,
            title: file.title,
            body: file.body,
            category_id: None,
            visibility: huxley_knowledge::articles::imported_visibility(file.visibility),
            tags: file.tags,
            version: None,
        };
        let template = match current {
            Some(id) => {
                // Keep the category chosen here: a pack can't know them.
                let now = templates::get(&mut *self.conn, id)
                    .await
                    .map_err(|e| bad(&e))?;
                input.category_id = now.category_id;
                input.version = Some(now.version);
                templates::update(&mut *self.conn, self.ctx, id, &input).await
            }
            None => templates::create(&mut *self.conn, self.ctx, self.org_id, &input).await,
        }
        .map_err(|e| bad(&e))?;
        templates::stamp(&mut *self.conn, template.id, origin)
            .await
            .map_err(|e| bad(&e))?;
        Ok(template.id)
    }

    async fn workflow(
        &mut self,
        expr: &huxley_expr::Engine,
        pack: &Pack,
        key: &str,
        current: Option<Uuid>,
    ) -> Result<Uuid, InstallError> {
        let bad = |e: &dyn std::fmt::Display| content_error("workflows", key, e);
        let text = pack
            .text(&format!("workflows/{key}.yaml"))
            .unwrap_or_default();
        let mut document: Json = serde_saphyr::from_str(text).map_err(|e| bad(&e))?;
        if !document.is_object() {
            return Err(bad(&"not a workflow document"));
        }
        document["metadata"]["key"] = json!(key);
        // Its tags are the workflow's shared tags (`pack_tags`), not part
        // of its versions.
        if let Some(metadata) = document["metadata"].as_object_mut() {
            metadata.remove("tags");
        }
        let live = match current {
            Some(id) => live_triggers(&mut *self.conn, id).await?,
            None => BTreeSet::new(),
        };
        if !self.choices.triggers_on {
            switch_off_triggers(&mut document, &live);
        }
        let workflow = match current {
            Some(id) => {
                let summary = huxley_workflows::summary(&mut *self.conn, id)
                    .await
                    .map_err(|e| bad(&e))?;
                huxley_workflows::save_draft(
                    &mut *self.conn,
                    self.ctx,
                    expr,
                    id,
                    summary.revision,
                    document,
                )
                .await
            }
            None => {
                huxley_workflows::create(&mut *self.conn, self.ctx, expr, self.org_id, document)
                    .await
            }
        }
        .map_err(|e| bad(&e))?;
        Ok(workflow.summary.id)
    }

    /// Replaces the pack's previous templates with its current ones.
    async fn templates(
        &mut self,
        pack: &Pack,
        previous: Option<&BTreeMap<String, Uuid>>,
    ) -> Result<BTreeMap<String, Uuid>, InstallError> {
        for id in previous.into_iter().flat_map(BTreeMap::values) {
            match huxley_templates::store::delete(&mut *self.conn, self.ctx, *id).await {
                Ok(()) | Err(huxley_templates::store::StoreError::NotFound) => {}
                Err(e) => return Err(content_error("templates", &id.to_string(), e)),
            }
        }
        let mut out = BTreeMap::new();
        for key in keys(pack, "templates") {
            let bad = |e: &dyn std::fmt::Display| content_error("templates", key, e);
            let text = pack
                .text(&format!("templates/{key}.yaml"))
                .unwrap_or_default();
            let template: huxley_templates::Template =
                serde_saphyr::from_str(text).map_err(|e| bad(&e))?;
            let saved =
                huxley_templates::store::save(&mut *self.conn, self.ctx, self.org_id, &template)
                    .await
                    .map_err(|e| bad(&e))?;
            out.insert(key.clone(), saved.key.parse().map_err(|e| bad(&e))?);
        }
        Ok(out)
    }
}

/// For each keyed item, the id of what this pack installed before (if it's
/// still there). Anything else with the key is a conflict: nothing is
/// changed.
async fn current_ids(
    conn: &mut PgConnection,
    pack: &Pack,
    org_id: Uuid,
    previous: &Items,
) -> Result<Items, InstallError> {
    let mut out: Items = BTreeMap::new();
    for kind in KINDS.into_iter().filter(|k| *k != "templates") {
        for key in keys(pack, kind) {
            let ours = previous.get(kind).and_then(|m| m.get(key)).copied();
            match existing(&mut *conn, org_id, kind, key).await? {
                Some(id) if Some(id) == ours => {
                    out.entry(kind.to_owned())
                        .or_default()
                        .insert(key.clone(), id);
                }
                Some(_) => {
                    return Err(InstallError::Conflict {
                        kind: kind.trim_end_matches('s').to_owned(),
                        key: key.clone(),
                    });
                }
                None => {}
            }
        }
    }
    Ok(out)
}

/// Installs (or upgrades) `pack` in `org_id`, in the caller's transaction.
/// Items an earlier version added that this one doesn't are left in place
/// (and still counted as the pack's).
#[allow(clippy::too_many_lines)] // one pass per kind of content, in dependency order
pub async fn install(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    expr: &huxley_expr::Engine,
    pack: &Pack,
    org_id: Uuid,
    trust: &Trust,
    choices: &InstallChoices,
) -> Result<Items, InstallError> {
    let before = previous_install(&mut *conn, org_id, &pack.manifest.key).await?;
    let previous = before.as_ref().map_or_default(|b| b.items.clone());
    let previous_tags = before.map_or_default(|b| b.item_tags);
    let mut item_tags: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let current = current_ids(&mut *conn, pack, org_id, &previous).await?;
    // Its engine project: an archived one refuses the install. Built-in
    // items can't join projects.
    let project = if matches!(trust, Trust::BuiltIn { .. }) {
        None
    } else {
        ensure_project(&mut *conn, ctx, pack, org_id).await?
    };
    let id_of = |kind: &str, key: &str| current.get(kind).and_then(|m| m.get(key)).copied();
    let mut items = previous.clone();
    items.remove("templates");
    let origin = PackOrigin {
        key: pack.manifest.key.clone(),
        name: pack.manifest.name.clone(),
        version: pack.manifest.version.clone(),
        edited: false,
    };
    let mut target = Target {
        conn: &mut *conn,
        ctx,
        org_id,
        choices,
    };
    // Frameworks (kept as imported) and standards belong to the whole
    // instance.
    for kind in ["frameworks", "standards"] {
        for key in keys(pack, kind) {
            let id = if kind == "frameworks" {
                target.framework(pack, key).await?
            } else {
                target.standards(pack, key).await?;
                huxley_core::new_id()
            };
            items
                .entry(kind.to_owned())
                .or_default()
                .insert(key.clone(), id);
        }
    }
    // Dependencies first: workflows may use the datasets, integrations,
    // forms, scripts and snippets.
    for kind in [
        "datasets",
        "integrations",
        "forms",
        "scripts",
        "snippets",
        "report_blocks",
        "reports",
        "widgets",
        "dashboards",
        "kb_templates",
        "workflows",
    ] {
        for key in keys(pack, kind) {
            let at = id_of(kind, key);
            let item = format!("{kind}/{key}");
            // Unpublished changes here are kept (the item isn't upgraded)
            // unless the installer chose the pack's version.
            if let Some(id) = at
                && !choices.replace_drafts.contains(&item)
                && unpublished_draft(&mut *target.conn, kind, id).await?
            {
                if let Some(tags) = previous_tags.get(&item) {
                    item_tags.insert(item, tags.clone());
                }
                continue;
            }
            let versioned = match kind {
                "forms" => Some(Versioned::Form),
                "scripts" => Some(Versioned::Script),
                "snippets" => Some(Versioned::Snippet),
                "integrations" => Some(Versioned::Integration),
                "reports" => Some(Versioned::Report),
                "report_blocks" => Some(Versioned::ReportBlock),
                "widgets" => Some(Versioned::Widget),
                "dashboards" => Some(Versioned::Dashboard),
                _ => None,
            };
            let before = match (versioned, at) {
                (Some(v), Some(id)) => v.current(&mut *target.conn, id).await?,
                _ => None,
            };
            let id = match kind {
                "integrations" => target.integration(pack, key, at).await?,
                "forms" => target.form(pack, key, at).await?,
                "scripts" => target.script(pack, key, at).await?,
                "snippets" => target.snippet(pack, key, at).await?,
                "reports" | "report_blocks" | "widgets" => {
                    target.report(pack, kind, key, at).await?
                }
                "dashboards" => target.dashboard(pack, key, at).await?,
                "kb_templates" => target.kb_template(pack, key, at, &origin).await?,
                "datasets" => target.dataset(pack, key, at).await?,
                _ => target.workflow(expr, pack, key, at).await?,
            };
            if let Some(entity_type) = taggable(kind) {
                let names = pack_tags(pack, kind, key)?;
                if !names.is_empty() {
                    huxley_entity::tags::add_names(&mut *target.conn, ctx, entity_type, id, &names)
                        .await
                        .map_err(|e| content_error(kind, key, e))?;
                }
                // Tags the installed version gave that this one doesn't come
                // off (tags added here stay).
                if let Some(old) = previous_tags.get(&item) {
                    let dropped: Vec<&String> = old
                        .iter()
                        .filter(|o| !names.iter().any(|n| n.eq_ignore_ascii_case(o)))
                        .collect();
                    if !dropped.is_empty() {
                        let on = huxley_entity::tags::of_entity(&mut *target.conn, entity_type, id)
                            .await
                            .map_err(|e| content_error(kind, key, e))?;
                        for tag in on
                            .iter()
                            .filter(|t| dropped.iter().any(|d| d.eq_ignore_ascii_case(&t.name)))
                        {
                            huxley_entity::tags::remove(
                                &mut *target.conn,
                                ctx,
                                entity_type,
                                id,
                                tag.id,
                            )
                            .await
                            .map_err(|e| content_error(kind, key, e))?;
                        }
                    }
                }
                item_tags.insert(item.clone(), names);
            }
            // Record where the new version (or the workflow's draft) came
            // from. An upgrade that changed nothing saves no version.
            if let Some(v) = versioned {
                if at.is_none() || v.current(&mut *target.conn, id).await? != before {
                    v.stamp(&mut *target.conn, id, &origin).await?;
                }
            } else if kind == "workflows" {
                sqlx::query("UPDATE workflows SET draft_pack = $2 WHERE id = $1")
                    .bind(id)
                    .bind(sqlx::types::Json(&origin))
                    .execute(&mut *target.conn)
                    .await?;
                publish_installed(&mut *target.conn, ctx, expr, id, &origin).await?;
            }
            let folder_kind = match kind {
                "forms" => Some(FolderKind::Form),
                "scripts" => Some(FolderKind::Script),
                "snippets" => Some(FolderKind::Snippet),
                "reports" => Some(FolderKind::Report),
                "report_blocks" => Some(FolderKind::ReportBlock),
                "widgets" => Some(FolderKind::Widget),
                "dashboards" => Some(FolderKind::Dashboard),
                "datasets" => Some(FolderKind::Dataset),
                "workflows" => Some(FolderKind::Workflow),
                _ => None,
            };
            if let Some(folder_kind) = folder_kind {
                folders::file_installed(
                    &mut *target.conn,
                    folder_kind,
                    id,
                    org_id,
                    matches!(trust, Trust::BuiltIn { .. }),
                    &pack.manifest.name,
                    at.is_none(),
                )
                .await
                .map_err(|e| content_error(kind, key, e))?;
            }
            items
                .entry(kind.to_owned())
                .or_default()
                .insert(key.clone(), id);
        }
    }
    // What the installer chose to archive among what this version dropped.
    for removed in removed_items(pack, &previous) {
        let item = format!("{}/{}", removed.kind, removed.key);
        if !removed.archivable || !choices.archive_removed.contains(&item) {
            continue;
        }
        let Some(id) = previous
            .get(&removed.kind)
            .and_then(|m| m.get(&removed.key))
            .copied()
        else {
            continue;
        };
        archive(&mut *target.conn, ctx, &removed.kind, id)
            .await
            .map_err(|e| content_error(&removed.kind, &removed.key, e))?;
    }
    let templates = target.templates(pack, previous.get("templates")).await?;
    if !templates.is_empty() {
        items.insert("templates".to_owned(), templates);
    }
    if let Some(project) = &project {
        install_project(&mut *conn, ctx, pack, project, &items, &origin).await?;
    }

    let m = &pack.manifest;
    let (trust_label, signer) = trust_record(trust);
    let install_id: Uuid = sqlx::query_scalar(
        "INSERT INTO pack_installs (id, org_id, pack_key, name, version, publisher, trust, items, installed_by, \
                signer, item_tags) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
         ON CONFLICT (org_id, pack_key) DO UPDATE SET name = EXCLUDED.name, version = EXCLUDED.version, \
             publisher = EXCLUDED.publisher, trust = EXCLUDED.trust, items = EXCLUDED.items, \
             installed_by = EXCLUDED.installed_by, installed_at = now(), signer = EXCLUDED.signer, \
             item_tags = EXCLUDED.item_tags \
         RETURNING id",
    )
    .bind(huxley_core::new_id())
    .bind(org_id)
    .bind(&m.key)
    .bind(&m.name)
    .bind(&m.version)
    .bind(&m.publisher)
    .bind(trust_label)
    .bind(serde_json::to_value(&items).unwrap_or_default())
    .bind(ctx.actor.id())
    .bind(signer)
    .bind(serde_json::to_value(&item_tags).unwrap_or_default())
    .fetch_one(&mut *conn)
    .await?;
    crate::pack_connections::bind_install(
        &mut *conn,
        ctx,
        install_id,
        org_id,
        pack,
        &choices.connections,
    )
    .await?;
    huxley_db::audit::record(
        &mut *conn,
        ctx,
        huxley_db::audit::AuditRecord::new("pack.installed")
            .org(org_id)
            .details(json!({ "pack": m.key, "version": m.version, "trust": trust_label })),
    )
    .await
    .map_err(|e| InstallError::Db(sqlx::Error::Protocol(e.to_string())))?;
    Ok(items)
}

/// What to put in an exported pack: the manifest's identity, and the ids
/// of the organization's items to include.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExportRequest {
    pub org_id: Uuid,
    /// `<owner>/<name>`, lowercase.
    pub key: String,
    pub name: String,
    /// Semver, e.g. `1.0.0`.
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub publisher: String,
    #[serde(default)]
    pub integrations: Vec<Uuid>,
    #[serde(default)]
    pub workflows: Vec<Uuid>,
    #[serde(default)]
    pub forms: Vec<Uuid>,
    #[serde(default)]
    pub scripts: Vec<Uuid>,
    #[serde(default)]
    pub snippets: Vec<Uuid>,
    /// Reports and report blocks (ADR-133): their published versions.
    #[serde(default)]
    pub reports: Vec<Uuid>,
    #[serde(default)]
    pub report_blocks: Vec<Uuid>,
    /// Dashboard widgets (ADR-134): their published versions.
    #[serde(default)]
    pub widgets: Vec<Uuid>,
    /// Shared dashboards (ADR-134): their published versions, without
    /// their audience or the portal.
    #[serde(default)]
    pub dashboards: Vec<Uuid>,
    /// Knowledge templates (without their category, which is particular
    /// to this instance).
    #[serde(default)]
    pub kb_templates: Vec<Uuid>,
    /// Datasets: their definitions (columns and primary key), never their
    /// rows or sync settings.
    #[serde(default)]
    pub datasets: Vec<Uuid>,
    /// An engine project of the organization (ADR-127): its key, name and
    /// description go in the manifest, and its knowledge pages as
    /// `knowledge/<NN>-<slug>.md`. Installing puts the items in a project
    /// with its key.
    #[serde(default)]
    pub project_id: Option<Uuid>,
}

fn json_bytes(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec_pretty(value).expect("JSON values serialize")
}

/// A form, script or snippet as its pack file (ADR-130).
fn item_bytes(kind: ItemKind, key: &str, flat: &Json) -> Result<Vec<u8>, InstallError> {
    huxley_hwf::item::to_file(kind, key, flat)
        .map(String::into_bytes)
        .map_err(|e| InstallError::Content(format!("{key}: {e}")))
}

/// `request` with what its dashboards need from its organization added
/// (ADR-134): the library widgets their cells place, and the datasets
/// those widgets and their one-off widgets read. Widgets and datasets of
/// organizations above stay out, as references the installing
/// organization resolves itself, like any item found from above.
async fn with_dashboard_needs(
    conn: &mut PgConnection,
    request: &ExportRequest,
) -> Result<ExportRequest, InstallError> {
    use huxley_workflows::dependencies::{self, Kind};
    let mut out = request.clone();
    if request.dashboards.is_empty() {
        return Ok(out);
    }
    let specs: Vec<Json> = sqlx::query_scalar(
        "SELECT v.spec FROM dashboards d \
           JOIN dashboard_versions v ON v.dashboard_id = d.id AND v.version = d.current_version \
          WHERE d.id = ANY($1) AND d.org_id = $2",
    )
    .bind(&request.dashboards)
    .bind(request.org_id)
    .fetch_all(&mut *conn)
    .await?;
    let refs = dependencies::dashboard_refs(&specs.iter().collect::<Vec<_>>());
    let wanted = |kind: Kind, refs: &dependencies::Refs| -> Vec<String> {
        refs.items
            .iter()
            .filter(|(k, _)| *k == kind)
            .map(|(_, key)| key.clone())
            .collect()
    };
    let widgets: Vec<(Uuid, Json)> = sqlx::query_as(
        "SELECT w.id, v.spec FROM widgets w \
           JOIN widget_versions v ON v.widget_id = w.id AND v.version = w.current_version \
          WHERE w.org_id = $1 AND w.key = ANY($2) AND NOT w.archived",
    )
    .bind(request.org_id)
    .bind(wanted(Kind::Widgets, &refs))
    .fetch_all(&mut *conn)
    .await?;
    let mut datasets = wanted(Kind::Datasets, &refs);
    for (id, spec) in &widgets {
        if !out.widgets.contains(id) {
            out.widgets.push(*id);
        }
        datasets.extend(wanted(Kind::Datasets, &dependencies::widget_refs(&[spec])));
    }
    let datasets: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM datasets WHERE org_id = $1 AND key = ANY($2)")
            .bind(request.org_id)
            .bind(&datasets)
            .fetch_all(&mut *conn)
            .await?;
    for id in datasets {
        if !out.datasets.contains(&id) {
            out.datasets.push(id);
        }
    }
    Ok(out)
}

/// Builds an unsigned pack of `request`'s items, which must all belong to
/// its organization (as the system: the caller checks access). Workflows
/// are exported as their current drafts; connections and secrets never
/// are. A dashboard brings the widgets and datasets it needs from the
/// organization ([`with_dashboard_needs`]).
#[allow(clippy::too_many_lines)] // one pass per kind of content
pub async fn export(
    conn: &mut PgConnection,
    expr: &huxley_expr::Engine,
    request: &ExportRequest,
) -> Result<Vec<u8>, InstallError> {
    let request = &with_dashboard_needs(&mut *conn, request).await?;
    let elsewhere =
        |what: &str| InstallError::Content(format!("that {what} isn't in this organization"));
    let mut files = BTreeMap::new();
    let mut contents = huxley_packs::Contents::default();
    for id in &request.integrations {
        let detail = huxley_integrations::store::get(&mut *conn, *id)
            .await
            .map_err(|_| elsewhere("integration"))?;
        if detail.summary.org_id != request.org_id {
            return Err(elsewhere("integration"));
        }
        let key = &detail.summary.key;
        let spec: Json = sqlx::query_scalar(
            "SELECT spec FROM integration_versions WHERE integration_id = $1 AND version = $2",
        )
        .bind(id)
        .bind(detail.summary.current_version)
        .fetch_one(&mut *conn)
        .await?;
        // JSON is YAML too.
        files.insert(format!("integrations/{key}.yaml"), json_bytes(&spec));
        if detail.overlay != huxley_integrations::overlay::Overlay::default() {
            files.insert(
                format!("integrations/{key}.overlay.json"),
                json_bytes(&detail.overlay),
            );
        }
        contents.integrations.push(key.clone());
    }
    for id in &request.forms {
        let form = huxley_forms::get(&mut *conn, *id)
            .await
            .map_err(|_| elsewhere("form"))?;
        if form.org_id != request.org_id {
            return Err(elsewhere("form"));
        }
        // The published fields (the draft, if it was never published).
        let (schema, ui) = if form.current_version.is_some() {
            (&form.schema, &form.ui)
        } else {
            (&form.draft_schema, &form.draft_ui)
        };
        let tags = tag_names(&mut *conn, huxley_entity::FORM, *id).await?;
        let file = json!({ "name": form.name, "description": form.description, "tags": tags,
                           "schema": schema, "ui": ui, "action_for": form.action_for,
                           "portal": form.portal.then_some(true),
                           "portal_category": form.portal_category });
        files.insert(
            format!("forms/{}.yaml", form.key),
            item_bytes(ItemKind::Form, &form.key, &file)?,
        );
        contents.forms.push(form.key);
    }
    for id in &request.scripts {
        let script = huxley_scripts::get(&mut *conn, *id)
            .await
            .map_err(|_| elsewhere("script"))?;
        let summary = &script.summary;
        if summary.org_id != request.org_id {
            return Err(elsewhere("script"));
        }
        let ext = summary.language.extension();
        let tags = tag_names(&mut *conn, huxley_entity::SCRIPT, *id).await?;
        let meta = json!({ "name": summary.name, "description": summary.description,
                           "tags": tags, "language": summary.language,
                           "parameters": script.parameters.as_ref().unwrap_or(&script.draft.parameters),
                           "secrets": huxley_scripts::portable_slots(if summary.current_version.is_some() { &script.secrets } else { &script.draft.secrets }) });
        files.insert(
            format!("scripts/{}.yaml", summary.key),
            item_bytes(ItemKind::Script, &summary.key, &meta)?,
        );
        files.insert(
            format!("scripts/{}.{ext}", summary.key),
            script
                .source
                .clone()
                .unwrap_or_else(|| script.draft.source.clone())
                .into_bytes(),
        );
        contents.scripts.push(summary.key.clone());
    }
    for id in &request.snippets {
        let snippet = huxley_snippets::get(&mut *conn, *id)
            .await
            .map_err(|_| elsewhere("snippet"))?;
        let summary = &snippet.summary;
        if summary.org_id != request.org_id {
            return Err(elsewhere("snippet"));
        }
        let tags = tag_names(&mut *conn, huxley_entity::SNIPPET, *id).await?;
        let file = json!({ "name": summary.name, "description": summary.description,
                           "tags": tags, "format": summary.format,
                           "content": snippet.content.as_deref().unwrap_or(&snippet.draft) });
        files.insert(
            format!("snippets/{}.yaml", summary.key),
            item_bytes(ItemKind::Snippet, &summary.key, &file)?,
        );
        contents.snippets.push(summary.key.clone());
    }
    for (ids, kind) in [
        (&request.reports, huxley_reports::store::Kind::Report),
        (&request.report_blocks, huxley_reports::store::Kind::Block),
        (&request.widgets, huxley_reports::store::Kind::Widget),
    ] {
        let (noun, item, entity, dir) = match kind {
            huxley_reports::store::Kind::Report => {
                ("report", ItemKind::Report, huxley_entity::REPORT, "reports")
            }
            huxley_reports::store::Kind::Block => (
                "report block",
                ItemKind::ReportBlock,
                huxley_entity::REPORT_BLOCK,
                "report-blocks",
            ),
            huxley_reports::store::Kind::Widget => {
                ("widget", ItemKind::Widget, huxley_entity::WIDGET, "widgets")
            }
        };
        for id in ids {
            let report = huxley_reports::store::get(&mut *conn, kind, *id)
                .await
                .map_err(|_| elsewhere(noun))?;
            let summary = &report.summary;
            if summary.org_id != request.org_id {
                return Err(elsewhere(noun));
            }
            let mut file = report.spec.clone().unwrap_or_else(|| report.draft.clone());
            if let Some(map) = file.as_object_mut() {
                map.insert("name".into(), json!(summary.name));
                map.insert("description".into(), json!(summary.description));
                map.insert(
                    "tags".into(),
                    json!(tag_names(&mut *conn, entity, *id).await?),
                );
            }
            files.insert(
                format!("{dir}/{}.yaml", summary.key),
                item_bytes(item, &summary.key, &file)?,
            );
            match kind {
                huxley_reports::store::Kind::Report => contents.reports.push(summary.key.clone()),
                huxley_reports::store::Kind::Block => {
                    contents.report_blocks.push(summary.key.clone());
                }
                huxley_reports::store::Kind::Widget => contents.widgets.push(summary.key.clone()),
            }
        }
    }
    for id in &request.dashboards {
        let d = huxley_analytics::dashboards::get_any(&mut *conn, *id)
            .await
            .map_err(|_| elsewhere("dashboard"))?
            .ok_or_else(|| elsewhere("dashboard"))?;
        if d.org_id != Some(request.org_id) || d.owner_user_id.is_some() {
            return Err(elsewhere("dashboard"));
        }
        // An organization's own version of a built-in dashboard (sc-170)
        // stays where it is: every installation has the built-in.
        if d.customized {
            return Err(InstallError::Content(format!(
                "{} is this organization's version of a built-in dashboard: packs don't carry those (copy it to make a dashboard of its own)",
                d.name
            )));
        }
        let key = d.key.clone().unwrap_or_default();
        let tags = tag_names(&mut *conn, huxley_entity::DASHBOARD, *id).await?;
        let file = json!({ "name": d.name, "description": d.description, "tags": tags,
                           "range": d.spec.range, "cells": d.spec.cells });
        files.insert(
            format!("dashboards/{key}.yaml"),
            item_bytes(ItemKind::Dashboard, &key, &file)?,
        );
        contents.dashboards.push(key);
    }
    for id in &request.kb_templates {
        let template = huxley_knowledge::templates::get(&mut *conn, *id)
            .await
            .map_err(|_| elsewhere("knowledge template"))?;
        if template.org_id != request.org_id {
            return Err(elsewhere("knowledge template"));
        }
        let file = json!({ "name": template.name, "description": template.description,
                           "title": template.title, "body": template.body,
                           "visibility": template.visibility, "tags": template.tags });
        files.insert(
            format!("kb-templates/{}.yaml", template.key),
            json_bytes(&file),
        );
        contents.kb_templates.push(template.key);
    }
    for id in &request.datasets {
        let dataset = huxley_datasets::get(&mut *conn, *id)
            .await
            .map_err(|_| elsewhere("dataset"))?;
        if dataset.org_id != request.org_id {
            return Err(elsewhere("dataset"));
        }
        // As installing reads it (the key comes from the file's name).
        let mut file = json!({ "name": dataset.name, "description": dataset.description,
                               "columns": dataset.columns, "primaryKey": dataset.primary_key });
        let tags = tag_names(&mut *conn, huxley_entity::DATASET, *id).await?;
        if !tags.is_empty() {
            file["tags"] = json!(tags);
        }
        files.insert(format!("datasets/{}.json", dataset.key), json_bytes(&file));
        contents.datasets.push(dataset.key);
    }
    let mut exported_workflows = Vec::new();
    for id in &request.workflows {
        let workflow = huxley_workflows::get(&mut *conn, expr, *id)
            .await
            .map_err(|_| elsewhere("workflow"))?;
        if workflow.summary.org_id != request.org_id {
            return Err(elsewhere("workflow"));
        }
        let key = workflow.summary.key.clone();
        let mut draft = workflow.draft.clone();
        let tags = tag_names(&mut *conn, huxley_entity::WORKFLOW, *id).await?;
        if let Some(metadata) = draft["metadata"].as_object_mut() {
            if tags.is_empty() {
                metadata.remove("tags");
            } else {
                metadata.insert("tags".to_owned(), json!(tags));
            }
        }
        files.insert(format!("workflows/{key}.yaml"), json_bytes(&draft));
        exported_workflows.push(draft);
        contents.workflows.push(key);
    }
    // The connections the workflows name become the pack's requirements:
    // whoever installs it binds them to their own connections.
    let connections = crate::pack_connections::requirements_of(&exported_workflows);
    let mut project = None;
    if let Some(id) = request.project_id {
        let p = engine_projects::get(&mut *conn, id)
            .await
            .map_err(|_| elsewhere("project"))?;
        if p.org_id != request.org_id {
            return Err(elsewhere("project"));
        }
        let pages: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT slug, title, body FROM engine_project_pages WHERE project_id = $1 \
              ORDER BY position, slug",
        )
        .bind(id)
        .fetch_all(&mut *conn)
        .await?;
        for (n, (slug, title, body)) in pages.iter().enumerate() {
            let name = huxley_packs::knowledge::file_name(n, pages.len(), slug);
            files.insert(
                format!("knowledge/{name}"),
                huxley_packs::knowledge::render(title, body).into_bytes(),
            );
        }
        project = Some(huxley_packs::ManifestProject {
            key: p.key,
            name: p.name,
            description: p.description,
        });
    }
    let manifest = huxley_packs::Manifest {
        api_version: "usehuxley.io/v1".into(),
        kind: "Pack".into(),
        key: request.key.clone(),
        name: request.name.clone(),
        version: request.version.clone(),
        description: request.description.clone(),
        publisher: request.publisher.clone(),
        contents,
        project,
        connections,
        files: BTreeMap::new(),
    };
    huxley_packs::build(manifest, &files, None).map_err(|e| InstallError::Content(e.to_string()))
}

/// The installed overlay of an integration a pack upgrades, when the pack
/// brings a different one (none when it brings none, or the same).
async fn overlay_choice(
    conn: &mut PgConnection,
    pack: &Pack,
    key: &str,
    id: Uuid,
) -> Result<Option<OverlayChoice>, InstallError> {
    let Some(text) = pack.text(&format!("integrations/{key}.overlay.json")) else {
        return Ok(None);
    };
    let theirs: huxley_integrations::overlay::Overlay =
        serde_json::from_str(text).map_err(|e| content_error("integrations", key, e))?;
    let detail = huxley_integrations::store::get(conn, id)
        .await
        .map_err(|e| content_error("integrations", key, e))?;
    if detail.overlay == theirs {
        return Ok(None);
    }
    Ok(Some(OverlayChoice {
        installed: serde_json::to_string_pretty(&detail.overlay).unwrap_or_default(),
    }))
}

/// Orders two pack versions (`major.minor.patch`, then any `-pre` part,
/// which comes before the release). What doesn't parse compares as text.
pub(crate) fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    fn parts(v: &str) -> Option<(Vec<u64>, Option<&str>)> {
        let (core, pre) = match v.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (v.split('+').next().unwrap_or(v), None),
        };
        let numbers = core
            .split('.')
            .map(|n| n.parse::<u64>().ok())
            .collect::<Option<Vec<_>>>()?;
        Some((numbers, pre))
    }
    match (parts(a.trim()), parts(b.trim())) {
        (Some((na, pa)), Some((nb, pb))) => na.cmp(&nb).then_with(|| match (pa, pb) {
            (None, None) => std::cmp::Ordering::Equal,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (Some(x), Some(y)) => x.cmp(y),
        }),
        _ => a.cmp(b),
    }
}

/// The trust label and signing key a pack install records.
fn trust_record(trust: &Trust) -> (&'static str, Option<&str>) {
    match trust {
        Trust::BuiltIn { .. } => ("built_in", None),
        Trust::Trusted { key, .. } => ("trusted", Some(key.as_str())),
        Trust::UnknownSigner { key, .. } => ("unknown_signer", Some(key.as_str())),
        Trust::Unsigned => ("unsigned", None),
    }
}

/// A warning when who vouches for an upgrade isn't who vouched for the
/// installed version: another key, no signature, or not built in.
fn trust_change(installed: &str, signer: Option<&str>, now: &Trust) -> Option<String> {
    let (label, key) = trust_record(now);
    match (installed, label) {
        ("built_in", "built_in") => None,
        ("built_in", _) => Some(
            "The installed version is the built-in pack; this one isn't built in, though it has the same key."
                .to_owned(),
        ),
        ("trusted" | "unknown_signer", "unsigned") => {
            Some("This version isn't signed, but the installed version was.".to_owned())
        }
        ("trusted" | "unknown_signer", "trusted" | "unknown_signer") => match (signer, key) {
            (Some(was), Some(is)) if was != is => Some(format!(
                "This version is signed by another key ({is}) than the installed version ({was})."
            )),
            _ if installed == "trusted" && label == "unknown_signer" => Some(
                "The installed version was signed by a key this instance trusts; this one isn't."
                    .to_owned(),
            ),
            _ => None,
        },
        _ => None,
    }
}

/// Kinds whose items an upgrade may archive when the pack drops them.
const ARCHIVABLE: &[&str] = &[
    "workflows",
    "forms",
    "scripts",
    "snippets",
    "reports",
    "report_blocks",
    "widgets",
];

/// What the installed version added (`installed`) that `pack` no longer has.
fn removed_items(pack: &Pack, installed: &Items) -> Vec<RemovedItem> {
    let mut removed = Vec::new();
    for (kind, items) in installed {
        if !KINDS.contains(&kind.as_str()) || kind == "templates" {
            continue;
        }
        let still: BTreeSet<&String> = keys(pack, kind).iter().collect();
        for key in items.keys() {
            if !still.contains(key) {
                removed.push(RemovedItem {
                    kind: kind.clone(),
                    key: key.clone(),
                    archivable: ARCHIVABLE.contains(&kind.as_str()),
                });
            }
        }
    }
    removed
}

/// Whether an item has changes saved here that aren't published (a draft an
/// upgrade would overwrite, and drafts keep no history).
async fn unpublished_draft(
    conn: &mut PgConnection,
    kind: &str,
    id: Uuid,
) -> Result<bool, InstallError> {
    let query = match kind {
        // Edited here (not the pack's own draft), and not what's published.
        "workflows" => {
            "SELECT COALESCE((w.draft_pack ->> 'edited')::boolean, false) \
                    AND (w.current_version IS NULL OR w.draft IS DISTINCT FROM v.document) \
               FROM workflows w \
               LEFT JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version \
              WHERE w.id = $1"
        }
        "forms" => {
            "SELECT f.current_version IS NOT NULL \
                    AND (f.draft_schema IS DISTINCT FROM v.schema OR f.draft_ui IS DISTINCT FROM v.ui) \
               FROM forms f \
               LEFT JOIN form_versions v ON v.form_id = f.id AND v.version = f.current_version \
              WHERE f.id = $1"
        }
        "scripts" => {
            "SELECT s.current_version IS NOT NULL \
                    AND (s.draft_source IS DISTINCT FROM v.source \
                         OR s.draft_parameters IS DISTINCT FROM v.parameters \
                         OR s.draft_secrets IS DISTINCT FROM v.secrets) \
               FROM scripts s \
               LEFT JOIN script_versions v ON v.script_id = s.id AND v.version = s.current_version \
              WHERE s.id = $1"
        }
        "snippets" => {
            "SELECT s.current_version IS NOT NULL AND s.draft IS DISTINCT FROM v.content \
               FROM snippets s \
               LEFT JOIN snippet_versions v ON v.snippet_id = s.id AND v.version = s.current_version \
              WHERE s.id = $1"
        }
        "reports" => {
            "SELECT r.current_version IS NOT NULL AND r.draft IS DISTINCT FROM v.spec \
               FROM reports r \
               LEFT JOIN report_versions v ON v.report_id = r.id AND v.version = r.current_version \
              WHERE r.id = $1"
        }
        "report_blocks" => {
            "SELECT r.current_version IS NOT NULL AND r.draft IS DISTINCT FROM v.spec \
               FROM report_blocks r \
               LEFT JOIN report_block_versions v ON v.block_id = r.id AND v.version = r.current_version \
              WHERE r.id = $1"
        }
        "widgets" => {
            "SELECT r.current_version IS NOT NULL AND r.draft IS DISTINCT FROM v.spec \
               FROM widgets r \
               LEFT JOIN widget_versions v ON v.widget_id = r.id AND v.version = r.current_version \
              WHERE r.id = $1"
        }
        "dashboards" => {
            "SELECT r.current_version IS NOT NULL AND r.draft IS DISTINCT FROM v.spec \
               FROM dashboards r \
               LEFT JOIN dashboard_versions v ON v.dashboard_id = r.id AND v.version = r.current_version \
              WHERE r.id = $1"
        }
        _ => return Ok(false),
    };
    let found: Option<bool> = sqlx::query_scalar(query)
        .bind(id)
        .fetch_optional(conn)
        .await?;
    Ok(found.unwrap_or(false))
}

/// A form's or snippet's settings, as an upgrade compares them.
fn form_settings(file: &Json) -> Json {
    let text = |v: &Json| {
        v.as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    json!({
        "name": text(&file["name"]),
        "description": text(&file["description"]),
        "action_for": text(&file["action_for"]),
        "portal": file["portal"].as_bool().unwrap_or(false),
        "portal_category": text(&file["portal_category"]),
    })
}

fn snippet_settings(file: &Json) -> Json {
    let text = |v: &Json| {
        v.as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    json!({ "name": text(&file["name"]), "description": text(&file["description"]) })
}

/// The installed and pack settings of a form or snippet an upgrade would
/// change (none when they're the same, or the kind has none to keep).
async fn settings_choice(
    conn: &mut PgConnection,
    pack: &Pack,
    kind: &str,
    key: &str,
    id: Uuid,
) -> Result<Option<SettingsChoice>, InstallError> {
    let (installed, theirs) = match kind {
        "forms" => {
            let file = item_flat(pack, kind, key)?;
            let form = huxley_forms::get(conn, id)
                .await
                .map_err(|e| content_error(kind, key, e))?;
            let installed = form_settings(&json!({
                "name": form.name, "description": form.description, "action_for": form.action_for,
                "portal": form.portal, "portal_category": form.portal_category,
            }));
            (installed, form_settings(&file))
        }
        "snippets" => {
            let file = item_flat(pack, kind, key)?;
            let snippet = huxley_snippets::summary(conn, id)
                .await
                .map_err(|e| content_error(kind, key, e))?;
            let installed = snippet_settings(
                &json!({ "name": snippet.name, "description": snippet.description }),
            );
            (installed, snippet_settings(&file))
        }
        "reports" | "report_blocks" | "widgets" => {
            let file = item_flat(pack, kind, key)?;
            let store_kind = report_store_kind(kind);
            let here = huxley_reports::store::summary(conn, store_kind, id)
                .await
                .map_err(|e| content_error(kind, key, e))?;
            let installed =
                snippet_settings(&json!({ "name": here.name, "description": here.description }));
            (installed, snippet_settings(&file))
        }
        "dashboards" => {
            let file = item_flat(pack, kind, key)?;
            let here = huxley_analytics::dashboards::get_any(conn, id)
                .await
                .map_err(|e| content_error(kind, key, e))?
                .ok_or_else(|| content_error(kind, key, "not found"))?;
            let installed =
                snippet_settings(&json!({ "name": here.name, "description": here.description }));
            (installed, snippet_settings(&file))
        }
        _ => return Ok(None),
    };
    if installed == theirs {
        return Ok(None);
    }
    Ok(Some(SettingsChoice {
        installed: serde_json::to_string_pretty(&installed).unwrap_or_default(),
        pack: serde_json::to_string_pretty(&theirs).unwrap_or_default(),
    }))
}

/// Archives an item an upgrade's pack no longer has (the installer's
/// choice).
async fn archive(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    kind: &str,
    id: Uuid,
) -> Result<(), String> {
    match kind {
        "workflows" => huxley_workflows::set_archived(conn, ctx, id, true)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string()),
        "forms" => huxley_forms::set_archived(conn, ctx, id, true)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string()),
        "scripts" => huxley_scripts::set_archived(conn, ctx, id, true)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string()),
        "snippets" => huxley_snippets::set_archived(conn, ctx, id, true)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string()),
        "reports" | "report_blocks" | "widgets" => {
            huxley_reports::store::set_archived(conn, ctx, report_store_kind(kind), id, true)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
        _ => Ok(()),
    }
}

/// Whether an item a pack installed was changed here since.
async fn changed_since_install(
    conn: &mut PgConnection,
    pack_key: &str,
    kind: &str,
    key: &str,
    id: Uuid,
) -> Result<bool, InstallError> {
    Ok(match kind {
        "forms" => {
            Versioned::Form
                .changed_since_install(&mut *conn, id, pack_key)
                .await?
        }
        "scripts" => {
            Versioned::Script
                .changed_since_install(&mut *conn, id, pack_key)
                .await?
        }
        "snippets" => {
            Versioned::Snippet
                .changed_since_install(&mut *conn, id, pack_key)
                .await?
        }
        "integrations" => {
            Versioned::Integration
                .changed_since_install(&mut *conn, id, pack_key)
                .await?
        }
        "reports" => {
            Versioned::Report
                .changed_since_install(&mut *conn, id, pack_key)
                .await?
        }
        "report_blocks" => {
            Versioned::ReportBlock
                .changed_since_install(&mut *conn, id, pack_key)
                .await?
        }
        "widgets" => {
            Versioned::Widget
                .changed_since_install(&mut *conn, id, pack_key)
                .await?
        }
        "dashboards" => {
            Versioned::Dashboard
                .changed_since_install(&mut *conn, id, pack_key)
                .await?
        }
        "workflows" => {
            huxley_db::origin::workflow_changed_since_install(&mut *conn, id, pack_key).await?
        }
        "kb_templates" => {
            huxley_knowledge::templates::changed_since_install(&mut *conn, id, pack_key)
                .await
                .map_err(|e| content_error(kind, key, e))?
        }
        _ => false,
    })
}

/// What a review says about an item beyond its action: choices and preview
/// (only for an update).
#[derive(Default)]
struct ItemExtras {
    overlay: Option<OverlayChoice>,
    draft: bool,
    settings: Option<SettingsChoice>,
    preview: UpgradePreview,
}

#[allow(clippy::too_many_arguments)]
async fn item_extras(
    conn: &mut PgConnection,
    expr: &huxley_expr::Engine,
    pack: &Pack,
    org_id: Uuid,
    kind: &str,
    key: &str,
    action: &str,
    ours: Option<Uuid>,
) -> Result<ItemExtras, InstallError> {
    let Some(id) = ours.filter(|_| action == "update") else {
        return Ok(ItemExtras::default());
    };
    Ok(ItemExtras {
        overlay: if kind == "integrations" {
            overlay_choice(&mut *conn, pack, key, id).await?
        } else {
            None
        },
        draft: unpublished_draft(&mut *conn, kind, id).await?,
        settings: settings_choice(&mut *conn, pack, kind, key, id).await?,
        preview: upgrade_preview(&mut *conn, expr, pack, org_id, kind, key, id).await?,
    })
}

/// What an upgrade would change in one item: its files, and (workflows,
/// integrations) whom it affects.
#[derive(Default)]
struct UpgradePreview {
    changes: Vec<FileChange>,
    workflow: Option<huxley_workflows::Impact>,
    integration: Option<huxley_integrations::store::UpdatePreview>,
}

/// Removes null fields, which a pack file and an export may differ in
/// writing out or leaving out.
fn drop_nulls(value: &mut Json) {
    match value {
        Json::Object(map) => {
            map.retain(|_, v| !v.is_null());
            map.values_mut().for_each(drop_nulls);
        }
        Json::Array(items) => items.iter_mut().for_each(drop_nulls),
        _ => {}
    }
}

/// What installing fills in when a pack file leaves it out, so leaving it
/// out isn't a change.
fn fill_defaults(path: &str, value: &mut Json) {
    let Some(map) = value.as_object_mut() else {
        return;
    };
    // Forms, scripts and snippets: their spec (ADR-130).
    let item = [
        "forms/",
        "scripts/",
        "snippets/",
        "reports/",
        "report-blocks/",
        "widgets/",
        "dashboards/",
    ]
    .iter()
    .any(|p| path.starts_with(p))
        && std::path::Path::new(path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("yaml"));
    if !item {
        return;
    }
    let Some(spec) = map
        .entry("spec")
        .or_insert_with(|| json!({}))
        .as_object_mut()
    else {
        return;
    };
    if path.starts_with("scripts/") {
        spec.entry("parameters")
            .or_insert_with(|| json!({ "type": "object", "properties": {} }));
    }
    if path.starts_with("forms/") {
        spec.entry("ui").or_insert_with(|| json!({}));
    }
}

/// A pack file's text in a form that compares fairly: structured files as
/// YAML with sorted keys (a workflow in its usual order), others as they are.
fn normalized(path: &str, text: &str) -> (String, String) {
    let structured = |mut value: Json| {
        fill_defaults(path, &mut value);
        drop_nulls(&mut value);
        let yaml = if path.starts_with("workflows/") || value.get("apiVersion").is_some() {
            huxley_hwf::yaml::to_yaml(&value)
        } else {
            huxley_hwf::yaml::to_yaml_with(&value, &["name", "description"])
        };
        yaml.unwrap_or_else(|_| text.to_owned())
    };
    match path.rsplit('.').next().unwrap_or_default() {
        "yaml" | "yml" => match serde_saphyr::from_str::<Json>(text) {
            Ok(value) => ("yaml".to_owned(), structured(value)),
            Err(_) => ("yaml".to_owned(), text.to_owned()),
        },
        "json" => match serde_json::from_str::<Json>(text) {
            Ok(value) => ("yaml".to_owned(), structured(value)),
            Err(_) => ("json".to_owned(), text.to_owned()),
        },
        "ps1" => ("powershell".to_owned(), text.to_owned()),
        "py" => ("python".to_owned(), text.to_owned()),
        "js" => ("javascript".to_owned(), text.to_owned()),
        "md" => ("markdown".to_owned(), text.to_owned()),
        _ => ("text".to_owned(), text.to_owned()),
    }
}

/// The item as installed, written as an export writes it (none for kinds
/// exports don't carry).
async fn installed_files(
    conn: &mut PgConnection,
    expr: &huxley_expr::Engine,
    org_id: Uuid,
    kind: &str,
    id: Uuid,
) -> Result<BTreeMap<String, String>, InstallError> {
    let mut request = ExportRequest {
        org_id,
        key: "huxley/review".into(),
        name: "Review".into(),
        version: "0.0.0".into(),
        description: String::new(),
        publisher: String::new(),
        integrations: Vec::new(),
        workflows: Vec::new(),
        forms: Vec::new(),
        scripts: Vec::new(),
        snippets: Vec::new(),
        reports: Vec::new(),
        report_blocks: Vec::new(),
        widgets: Vec::new(),
        dashboards: Vec::new(),
        kb_templates: Vec::new(),
        datasets: Vec::new(),
        project_id: None,
    };
    match kind {
        "integrations" => request.integrations.push(id),
        "workflows" => request.workflows.push(id),
        "forms" => request.forms.push(id),
        "scripts" => request.scripts.push(id),
        "snippets" => request.snippets.push(id),
        "reports" => request.reports.push(id),
        "report_blocks" => request.report_blocks.push(id),
        "widgets" => request.widgets.push(id),
        "dashboards" => request.dashboards.push(id),
        "kb_templates" => request.kb_templates.push(id),
        "datasets" => request.datasets.push(id),
        _ => return Ok(BTreeMap::new()),
    }
    let bytes = export(conn, expr, &request).await?;
    let pack = Pack::read(&bytes).map_err(|e| InstallError::Content(e.to_string()))?;
    Ok(pack
        .files()
        .iter()
        .filter_map(|(path, bytes)| Some((path.clone(), String::from_utf8(bytes.clone()).ok()?)))
        .collect())
}

/// What upgrading the installed item `id` to the pack's would change.
async fn upgrade_preview(
    conn: &mut PgConnection,
    expr: &huxley_expr::Engine,
    pack: &Pack,
    org_id: Uuid,
    kind: &str,
    key: &str,
    id: Uuid,
) -> Result<UpgradePreview, InstallError> {
    let installed = installed_files(&mut *conn, expr, org_id, kind, id).await?;
    if installed.is_empty() {
        return Ok(UpgradePreview::default());
    }
    // The pack's files as the upgrade would install them: a workflow with
    // its triggers switched as they'll be.
    let mut theirs: BTreeMap<String, String> = item_files(pack, kind, key)
        .into_iter()
        .map(|f| (f.path, f.text))
        .collect();
    let mut workflow_doc = None;
    if kind == "workflows"
        && let Some(text) = theirs.get(&format!("workflows/{key}.yaml"))
        && let Ok(mut document) = serde_saphyr::from_str::<Json>(text)
    {
        document["metadata"]["key"] = json!(key);
        let live = live_triggers(&mut *conn, id).await?;
        switch_off_triggers(&mut document, &live);
        // The installed copy carries its tags; compare like with like.
        let tags = document["metadata"]["tags"].take();
        if let Some(metadata) = document["metadata"].as_object_mut() {
            metadata.remove("tags");
            if !tags.is_null() {
                metadata.insert("tags".into(), tags);
            }
        }
        theirs.insert(
            format!("workflows/{key}.yaml"),
            serde_json::to_string(&document).unwrap_or_default(),
        );
        workflow_doc = Some(document);
    }
    let paths: BTreeSet<&String> = installed.keys().chain(theirs.keys()).collect();
    let mut changes = Vec::new();
    for path in paths {
        let (language, before) = installed
            .get(path)
            .map_or_else(|| (String::new(), String::new()), |t| normalized(path, t));
        let (pack_language, after) = theirs
            .get(path)
            .map_or_else(|| (String::new(), String::new()), |t| normalized(path, t));
        if before != after {
            changes.push(FileChange {
                path: path.clone(),
                language: if pack_language.is_empty() {
                    language
                } else {
                    pack_language
                },
                installed: before,
                pack: after,
            });
        }
    }
    let workflow = match &workflow_doc {
        Some(document) => match huxley_workflows::impact_of(&mut *conn, id, document).await {
            Ok(impact) if impact.against.is_some() => Some(impact),
            Ok(_) => None,
            Err(huxley_workflows::WorkflowError::Db(e)) => return Err(e.into()),
            Err(e) => return Err(content_error(kind, key, e)),
        },
        None => None,
    };
    let integration = if kind == "integrations" {
        let spec = pack
            .text(&format!("integrations/{key}.yaml"))
            .unwrap_or_default();
        huxley_integrations::store::preview(&mut *conn, id, spec)
            .await
            .ok()
            .filter(|p| {
                !(p.diff.added.is_empty()
                    && p.diff.removed.is_empty()
                    && p.diff.renamed.is_empty()
                    && p.diff.changed.is_empty())
            })
    } else {
        None
    };
    Ok(UpgradePreview {
        changes,
        workflow,
        integration,
    })
}

// ---- engine projects (ADR-127) ----

/// A pack's knowledge pages, from `knowledge/<NN>-<slug>.md`, in order.
fn pack_pages(pack: &Pack) -> Result<Vec<(String, PageFile)>, InstallError> {
    let files: Vec<(&str, &str)> = pack
        .files()
        .iter()
        .filter_map(|(path, bytes)| {
            let name = path.strip_prefix("knowledge/")?;
            Some((name, std::str::from_utf8(bytes).unwrap_or_default()))
        })
        .collect();
    let pages = huxley_packs::knowledge::parse_all(files.iter().copied())
        .map_err(|e| InstallError::Content(format!("knowledge/{e}")))?;
    let count = pages.len();
    Ok(pages
        .into_iter()
        .enumerate()
        .map(|(n, page)| {
            let path = format!(
                "knowledge/{}",
                huxley_packs::knowledge::file_name(n, count, &page.slug)
            );
            (path, page)
        })
        .collect())
}

/// What installing does with one of the pack's pages (or one the
/// installed version had).
struct PagePlan {
    action: &'static str,
    slug: String,
    title: String,
    /// The pack's file (none for a page it no longer has).
    file: Option<(String, PageFile)>,
    /// The page here, if there is one.
    here: Option<engine_project_pages::PackedPage>,
}

/// What installing `pack` does with its project's pages in `project` (none:
/// the project is made, so every page is added).
async fn plan_pages(
    conn: &mut PgConnection,
    pack: &Pack,
    project: Option<Uuid>,
) -> Result<Vec<PagePlan>, InstallError> {
    let pack_key = &pack.manifest.key;
    let mut here = match project {
        Some(id) => engine_project_pages::packed(&mut *conn, id)
            .await
            .map_err(|e| InstallError::Content(e.to_string()))?,
        None => Vec::new(),
    };
    let mut out = Vec::new();
    for (path, page) in pack_pages(pack)? {
        // The page with its slug, or the one the pack gave it (renamed here).
        let at = here.iter().position(|p| p.slug == page.slug).or_else(|| {
            here.iter().position(|p| {
                p.pack_key.as_deref() == Some(pack_key)
                    && p.pack_slug.as_deref() == Some(&page.slug)
            })
        });
        let existing = at.map(|n| here.remove(n));
        let action = match &existing {
            None => "add",
            Some(p) if p.untouched_from(pack_key) => {
                if p.title == page.title && p.body == page.body && p.slug == page.slug {
                    "same"
                } else {
                    "update"
                }
            }
            Some(p) if p.pack_key.as_deref() == Some(pack_key) => "kept_edited",
            Some(_) => "kept_existing",
        };
        out.push(PagePlan {
            action,
            slug: page.slug.clone(),
            title: page.title.clone(),
            file: Some((path, page)),
            here: existing,
        });
    }
    // The pack's pages that this version doesn't have stay.
    for p in here
        .into_iter()
        .filter(|p| p.pack_key.as_deref() == Some(pack_key))
    {
        out.push(PagePlan {
            action: "removed",
            slug: p.slug.clone(),
            title: p.title.clone(),
            file: None,
            here: Some(p),
        });
    }
    Ok(out)
}

/// The organization's project with the pack's project's key, if any.
async fn pack_project(
    conn: &mut PgConnection,
    pack: &Pack,
    org_id: Uuid,
) -> Result<Option<EngineProject>, InstallError> {
    let Some(project) = &pack.manifest.project else {
        return Ok(None);
    };
    engine_projects::by_key(conn, org_id, &project.key)
        .await
        .map_err(|e| InstallError::Content(e.to_string()))
}

/// What installing does with the pack's project and its pages.
async fn review_project(
    conn: &mut PgConnection,
    pack: &Pack,
    org_id: Uuid,
) -> Result<Option<ReviewProject>, InstallError> {
    let Some(manifest) = &pack.manifest.project else {
        return Ok(None);
    };
    let existing = pack_project(&mut *conn, pack, org_id).await?;
    let action = match &existing {
        None => "add",
        Some(p) if p.archived => "archived",
        Some(_) => "join",
    };
    let mut pages = Vec::new();
    for plan in plan_pages(&mut *conn, pack, existing.as_ref().map(|p| p.id)).await? {
        let files = plan
            .file
            .iter()
            .map(|(path, page)| {
                review_file(
                    path,
                    &huxley_packs::knowledge::render(&page.title, &page.body),
                )
            })
            .collect();
        let mut changes = Vec::new();
        if let (Some((path, page)), Some(here)) = (&plan.file, &plan.here) {
            let installed = huxley_packs::knowledge::render(&here.title, &here.body);
            let theirs = huxley_packs::knowledge::render(&page.title, &page.body);
            if installed != theirs {
                changes.push(FileChange {
                    path: path.clone(),
                    language: "markdown".to_owned(),
                    installed,
                    pack: theirs,
                });
            }
        }
        pages.push(ReviewPage {
            slug: plan.slug,
            title: plan.title,
            action: plan.action.to_owned(),
            files,
            changes,
        });
    }
    Ok(Some(ReviewProject {
        key: manifest.key.clone(),
        name: manifest.name.clone(),
        description: manifest.description.clone(),
        action: action.to_owned(),
        existing_name: existing.map(|p| p.name),
        pages,
    }))
}

/// The kinds of items that go in a project, and their folder kinds.
const PROJECT_KINDS: [(&str, FolderKind); 9] = [
    ("workflows", FolderKind::Workflow),
    ("forms", FolderKind::Form),
    ("scripts", FolderKind::Script),
    ("snippets", FolderKind::Snippet),
    ("reports", FolderKind::Report),
    ("report_blocks", FolderKind::ReportBlock),
    ("widgets", FolderKind::Widget),
    ("dashboards", FolderKind::Dashboard),
    ("datasets", FolderKind::Dataset),
];

/// The report store's kind for a pack kind: reports, report blocks or
/// widgets.
fn report_store_kind(kind: &str) -> huxley_reports::store::Kind {
    match kind {
        "reports" => huxley_reports::store::Kind::Report,
        "widgets" => huxley_reports::store::Kind::Widget,
        _ => huxley_reports::store::Kind::Block,
    }
}

/// The pack's project: made if the organization has none with its key
/// (an archived one refuses the install). Checked before anything is
/// installed.
async fn ensure_project(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    pack: &Pack,
    org_id: Uuid,
) -> Result<Option<EngineProject>, InstallError> {
    let Some(manifest) = &pack.manifest.project else {
        return Ok(None);
    };
    let bad = |e: &dyn std::fmt::Display| InstallError::Content(format!("project: {e}"));
    match pack_project(&mut *conn, pack, org_id).await? {
        Some(p) if p.archived => Err(InstallError::ArchivedProject(p.key)),
        Some(p) => Ok(Some(p)),
        None => {
            let input = engine_projects::NewEngineProject {
                key: manifest.key.clone(),
                name: manifest.name.clone(),
                description: manifest.description.clone(),
            };
            engine_projects::create(&mut *conn, ctx, org_id, &input)
                .await
                .map(Some)
                .map_err(|e| bad(&e))
        }
    }
}

/// Puts the pack's items in `project`: those in no project (one moved to
/// another project here stays there), and writes its pages as
/// [`plan_pages`] says.
async fn install_project(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    pack: &Pack,
    project: &EngineProject,
    items: &Items,
    origin: &PackOrigin,
) -> Result<(), InstallError> {
    let bad = |e: &dyn std::fmt::Display| InstallError::Content(format!("project: {e}"));
    for (kind, folder_kind) in PROJECT_KINDS {
        let mut joining = Vec::new();
        for key in keys(pack, kind) {
            let Some(id) = items.get(kind).and_then(|m| m.get(key)).copied() else {
                continue;
            };
            let membership = engine_projects::membership(&mut *conn, folder_kind, id)
                .await
                .map_err(|e| bad(&e))?;
            if membership.project_id.is_none() && !membership.system {
                joining.push(id);
            }
        }
        if !joining.is_empty() {
            engine_projects::set_items(&mut *conn, ctx, folder_kind, &joining, Some(project.id))
                .await
                .map_err(|e| bad(&e))?;
        }
    }
    for plan in plan_pages(&mut *conn, pack, Some(project.id)).await? {
        let page_err = |e: engine_project_pages::PageError| {
            InstallError::Content(format!("knowledge page {}: {e}", plan.slug))
        };
        let id = match (plan.action, &plan.file, &plan.here) {
            ("add", Some((_, page)), _) => {
                let input = engine_project_pages::NewPage {
                    slug: page.slug.clone(),
                    title: page.title.clone(),
                    body: page.body.clone(),
                };
                engine_project_pages::create(&mut *conn, ctx, project.id, &input)
                    .await
                    .map_err(page_err)?
                    .id
            }
            ("update", Some((_, page)), Some(here)) => {
                let changes = engine_project_pages::PageChanges {
                    revision: here.revision,
                    title: Some(page.title.clone()),
                    slug: None,
                    body: Some(page.body.clone()),
                };
                engine_project_pages::update(&mut *conn, ctx, project.id, &here.slug, &changes)
                    .await
                    .map_err(page_err)?
                    .id
            }
            // Still the pack's, as it was: now this version's.
            ("same", _, Some(here)) => here.id,
            // Changed here, someone else's, or gone from the pack: it stays.
            _ => continue,
        };
        engine_project_pages::stamp(&mut *conn, id, origin)
            .await
            .map_err(page_err)?;
    }
    Ok(())
}

/// What identifies a trigger in a document: its `id`, or else its type.
fn trigger_id(trigger: &Json) -> Option<&str> {
    trigger["id"].as_str().or_else(|| trigger["type"].as_str())
}

/// The triggers switched on in a workflow's published version (none if
/// it was never published).
async fn live_triggers(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<BTreeSet<String>, InstallError> {
    let document: Option<Json> = sqlx::query_scalar(
        "SELECT v.document FROM workflows w \
           JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version \
          WHERE w.id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?;
    Ok(document
        .iter()
        .flat_map(|d| {
            d["spec"]["triggers"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|t| t["disabled"] != json!(true))
        .filter_map(|t| trigger_id(&t).map(str::to_owned))
        .collect())
}

/// Switches off a pack workflow's triggers, but `manual` ones and those on
/// in the live version (`live`), so nothing new runs on its own.
fn switch_off_triggers(document: &mut Json, live: &BTreeSet<String>) {
    let Some(triggers) = document["spec"]["triggers"].as_array_mut() else {
        return;
    };
    for trigger in triggers {
        if trigger["type"] == "manual" {
            continue;
        }
        let on = trigger_id(trigger).is_some_and(|id| live.contains(id));
        if let Some(fields) = trigger.as_object_mut() {
            if on {
                fields.remove("disabled");
            } else {
                fields.insert("disabled".into(), json!(true));
            }
        }
    }
}

/// Publishes a pack workflow's draft (just saved, with the pack as its
/// origin), unless it's the live version already, or it has problems
/// (then it stays a draft, for someone to fix).
async fn publish_installed(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    expr: &huxley_expr::Engine,
    id: Uuid,
    origin: &PackOrigin,
) -> Result<(), InstallError> {
    let detail = match huxley_workflows::get(&mut *conn, expr, id).await {
        Ok(detail) => detail,
        Err(huxley_workflows::WorkflowError::Db(e)) => return Err(e.into()),
        Err(_) => return Ok(()),
    };
    if !detail.diagnostics.is_empty() {
        return Ok(());
    }
    if let Some(current) = detail.summary.current_version {
        match huxley_workflows::version(&mut *conn, id, current).await {
            Ok(live) if live.document == detail.draft => return Ok(()),
            Err(huxley_workflows::WorkflowError::Db(e)) => return Err(e.into()),
            _ => {}
        }
    }
    // Integration actions it calls must be there (as publishing checks).
    if let Ok(workflow) = serde_json::from_value::<huxley_hwf::Workflow>(detail.draft.clone()) {
        let problems =
            huxley_integrations::usage::check_actions(&mut *conn, detail.summary.org_id, &workflow)
                .await?;
        if !problems.is_empty() {
            return Ok(());
        }
    }
    let notes = format!("From pack {} {}", origin.key, origin.version);
    match huxley_workflows::publish(conn, ctx, expr, id, Some(&notes)).await {
        Ok(_) => Ok(()),
        Err(huxley_workflows::WorkflowError::Db(e)) => Err(e.into()),
        Err(e) => {
            tracing::warn!(%id, error = %e, "a pack workflow stays a draft");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::host;

    #[test]
    fn hosts_from_urls() {
        assert_eq!(
            host("https://graph.microsoft.com/v1.0").as_deref(),
            Some("graph.microsoft.com")
        );
        assert_eq!(
            host("http://u:p@API.example.com:8080/x").as_deref(),
            Some("api.example.com")
        );
        assert_eq!(host("https://{{ vars.host }}/x"), None);
        assert_eq!(host("not a url"), None);
    }
}
