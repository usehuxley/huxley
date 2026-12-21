//! `huxley sync`: an organization's published items as files, in the
//! layout Git sync commits (ADR-116): `workflows/`, `forms/`, `scripts/`,
//! `snippets/`, `integrations/`, `kb-templates/` and `engine-projects/`
//! (ADR-127). Pull them into a repository, see how it differs, and push its
//! changes back, from CI or by hand.
//!
//! The server renders the files (the same code Git sync uses), so pulled
//! files match committed ones byte for byte. Push compares parsed values,
//! so a file that only differs in formatting saves nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use clap::Subcommand;
use huxley_hwf::item::ItemKind;
use serde_json::{Value as Json, json};

use crate::workflow_cli::{Client, Connection, Projects, file_as, show_tags, tag_names};

#[derive(Debug, Subcommand)]
pub enum SyncCommand {
    /// Write the organization's published items as files, as Git sync
    /// commits them.
    Pull {
        #[command(flatten)]
        server: Connection,
        /// Where to write them.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Built-in items too (System folders, built-in packs' integrations).
        #[arg(long)]
        include_system: bool,
    },
    /// Show how local files differ from what's published. Exits 1 if any
    /// differ.
    Diff {
        #[command(flatten)]
        server: Connection,
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        include_system: bool,
    },
    /// Save local files to the server: new items are created, changed ones
    /// get a new version, and files in folders move the items there.
    /// Nothing is deleted. Workflows are saved as drafts and published only
    /// with `--publish`; other kinds take effect when saved.
    Push {
        #[command(flatten)]
        server: Connection,
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Publish workflows after saving them (needs `workflow:publish`).
        #[arg(long)]
        publish: bool,
        /// Notes for new versions.
        #[arg(long)]
        notes: Option<String>,
    },
}

pub async fn run(command: SyncCommand) -> anyhow::Result<()> {
    match command {
        SyncCommand::Pull {
            server,
            dir,
            include_system,
        } => pull(&Client::new(&server).await?, &dir, include_system).await,
        SyncCommand::Diff {
            server,
            dir,
            include_system,
        } => {
            let client = Client::new(&server).await?;
            let differences = diff(&client, &dir, include_system).await?;
            if differences > 0 {
                bail!("{differences} file(s) differ");
            }
            println!("No differences.");
            Ok(())
        }
        SyncCommand::Push {
            server,
            dir,
            publish,
            notes,
        } => {
            push(
                &Client::new(&server).await?,
                &dir,
                publish,
                notes.as_deref(),
            )
            .await
        }
    }
}

/// The kinds' directories, and the kind each holds.
const KIND_DIRS: &[(&str, &str)] = &[
    ("workflows", "workflow"),
    ("forms", "form"),
    ("scripts", "script"),
    ("snippets", "snippet"),
    ("reports", "report"),
    ("report-blocks", "report_block"),
    ("widgets", "widget"),
    ("dashboards", "dashboard"),
    ("integrations", "integration"),
    ("kb-templates", "kb_template"),
];

/// A file as the server renders it.
#[derive(Debug, Clone)]
struct Remote {
    kind: String,
    key: String,
    content: String,
}

/// The server's files, by path.
async fn remote(client: &Client, include_system: bool) -> anyhow::Result<BTreeMap<String, Remote>> {
    let files = client
        .get(&format!(
            "/api/v1/git-sync/files?orgId={}&includeSystem={include_system}",
            client.org_id
        ))
        .await?;
    Ok(files
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            (
                f["path"].as_str().unwrap_or_default().to_owned(),
                Remote {
                    kind: f["kind"].as_str().unwrap_or_default().to_owned(),
                    key: f["key"].as_str().unwrap_or_default().to_owned(),
                    content: f["content"].as_str().unwrap_or_default().to_owned(),
                },
            )
        })
        .collect())
}

/// A file found locally under one of the kinds' directories.
#[derive(Debug, Clone)]
struct Local {
    /// From the top of the layout, with `/`.
    path: String,
    kind: &'static str,
    key: String,
    /// The folders between the kind's directory and the file.
    folder: Vec<String>,
    file: PathBuf,
}

/// An item's key from its file's name: up to the first dot.
fn key_of(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

/// Where engine projects go: `engine-projects/<key>/project.yaml` and
/// `engine-projects/<key>/knowledge/<NN>-<slug>.md`.
const PROJECTS_DIR: &str = "engine-projects";

/// Each engine project's files in `dir`: its `project.yaml` and knowledge
/// pages. Anything else in its folder (a README) isn't Huxley's.
fn local_projects(dir: &Path) -> anyhow::Result<Vec<Local>> {
    let mut out = Vec::new();
    let root = dir.join(PROJECTS_DIR);
    if !root.is_dir() {
        return Ok(out);
    }
    let mut projects: Vec<_> = std::fs::read_dir(&root)
        .with_context(|| format!("failed to read {}", root.display()))?
        .collect::<Result<_, _>>()?;
    projects.sort_by_key(std::fs::DirEntry::file_name);
    for project in projects {
        let key = project.file_name().to_string_lossy().into_owned();
        if key.starts_with('.') || !project.file_type()?.is_dir() {
            continue;
        }
        let mut add = |rel: String, file: PathBuf| {
            out.push(Local {
                path: format!("{PROJECTS_DIR}/{key}/{rel}"),
                kind: "engine_project",
                key: key.clone(),
                folder: Vec::new(),
                file,
            });
        };
        let main = project.path().join("project.yaml");
        if main.is_file() {
            add("project.yaml".to_owned(), main);
        }
        let pages = project.path().join(huxley_packs::knowledge::FOLDER);
        if pages.is_dir() {
            let mut entries: Vec<_> = std::fs::read_dir(&pages)
                .with_context(|| format!("failed to read {}", pages.display()))?
                .collect::<Result<_, _>>()?;
            entries.sort_by_key(std::fs::DirEntry::file_name);
            for entry in entries {
                let name = entry.file_name().to_string_lossy().into_owned();
                let markdown = entry.path().extension().is_some_and(|e| e == "md");
                if !name.starts_with('.') && markdown && entry.file_type()?.is_file() {
                    add(format!("knowledge/{name}"), entry.path());
                }
            }
        }
    }
    Ok(out)
}

/// Every file under the kinds' directories in `dir`, skipping hidden ones
/// and workflow tests, and each engine project's files.
fn local(dir: &Path) -> anyhow::Result<Vec<Local>> {
    fn walk(
        root: &Path,
        at: &Path,
        kind: &'static str,
        folder: &mut Vec<String>,
        out: &mut Vec<Local>,
    ) -> anyhow::Result<()> {
        let mut entries: Vec<_> = std::fs::read_dir(at)
            .with_context(|| format!("failed to read {}", at.display()))?
            .collect::<Result<_, _>>()?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                folder.push(name);
                walk(root, &path, kind, folder, out)?;
                folder.pop();
            } else if !(name.ends_with(".test.yaml") || name.ends_with(".test.yml")) {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push(Local {
                    path: rel,
                    kind,
                    key: key_of(&name).to_owned(),
                    folder: folder.clone(),
                    file: path,
                });
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    for (name, kind) in KIND_DIRS {
        let at = dir.join(name);
        if at.is_dir() {
            walk(dir, &at, kind, &mut Vec::new(), &mut out)?;
        }
    }
    out.extend(local_projects(dir)?);
    Ok(out)
}

fn is_data(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e, "yaml" | "yml" | "json"))
}

/// `value` with null fields left out: a field left out of a file means
/// the same as one set to null.
fn without_nulls(value: Json) -> Json {
    match value {
        Json::Object(map) => Json::Object(
            map.into_iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k, without_nulls(v)))
                .collect(),
        ),
        Json::Array(items) => Json::Array(items.into_iter().map(without_nulls).collect()),
        other => other,
    }
}

/// Whether two versions of a file say the same: YAML and JSON compared as
/// values, anything else (script sources) as text.
fn same(path: &str, a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if is_data(path) {
        let parse = |s: &str| serde_saphyr::from_str::<Json>(s).ok().map(without_nulls);
        if let (Some(x), Some(y)) = (parse(a), parse(b)) {
            return x == y;
        }
    }
    false
}

async fn pull(client: &Client, dir: &Path, include_system: bool) -> anyhow::Result<()> {
    let remote = remote(client, include_system).await?;
    let before = local(dir)?;
    for (path, file) in &remote {
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, &file.content)
            .with_context(|| format!("failed to write {}", target.display()))?;
    }
    // An item whose files moved (another folder, another language) leaves
    // its old ones.
    let items: BTreeSet<(&str, &str)> = remote
        .values()
        .map(|f| (f.kind.as_str(), f.key.as_str()))
        .collect();
    for old in &before {
        if items.contains(&(old.kind, old.key.as_str())) && !remote.contains_key(&old.path) {
            std::fs::remove_file(&old.file)
                .with_context(|| format!("failed to remove {}", old.file.display()))?;
            println!("removed {} (it moved)", old.path);
        }
    }
    let projects = items.iter().filter(|(k, _)| *k == "engine_project").count();
    println!(
        "{} file(s) of {} item(s) pulled, {projects} of them engine projects.",
        remote.len(),
        items.len()
    );
    Ok(())
}

async fn diff(client: &Client, dir: &Path, include_system: bool) -> anyhow::Result<usize> {
    let remote = remote(client, include_system).await?;
    let local: BTreeMap<String, Local> = local(dir)?
        .into_iter()
        .map(|l| (l.path.clone(), l))
        .collect();
    let mut differences = 0;
    for (path, file) in &remote {
        match local.get(path) {
            None => {
                println!("only on the server: {path}");
                differences += 1;
            }
            Some(here) => {
                let text = std::fs::read_to_string(&here.file)
                    .with_context(|| format!("failed to read {}", here.file.display()))?;
                if !same(path, &text, &file.content) {
                    println!("changed: {path}");
                    differences += 1;
                }
            }
        }
    }
    for path in local.keys() {
        if !remote.contains_key(path) {
            println!("only here: {path}");
            differences += 1;
        }
    }
    Ok(differences)
}

/// The organization's items of a kind, by key, from its list.
async fn listed(client: &Client, path: &str) -> anyhow::Result<BTreeMap<String, Json>> {
    let all = client.get(path).await?;
    Ok(all
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["orgId"] == client.org_id.as_str())
        .map(|i| (i["key"].as_str().unwrap_or_default().to_owned(), i.clone()))
        .collect())
}

/// A file's YAML as the push code reads it: a form's, script's or
/// snippet's document (ADR-130) as its flat fields (`name`, `tags`, …,
/// then its spec's), checked against `key`; anything else as it is.
fn flat(text: &str, key: Option<&str>) -> anyhow::Result<Json> {
    let value: Json = serde_saphyr::from_str(text)?;
    let item = value
        .get("kind")
        .and_then(Json::as_str)
        .and_then(|k| match k {
            "Form" => Some(ItemKind::Form),
            "Script" => Some(ItemKind::Script),
            "Snippet" => Some(ItemKind::Snippet),
            "Report" => Some(ItemKind::Report),
            "ReportBlock" => Some(ItemKind::ReportBlock),
            "Widget" => Some(ItemKind::Widget),
            "Dashboard" => Some(ItemKind::Dashboard),
            _ => None,
        });
    match item {
        Some(kind) => huxley_hwf::item::flatten(kind, key, &value).map_err(anyhow::Error::msg),
        None => Ok(value),
    }
}

fn load(file: &Path) -> anyhow::Result<Json> {
    let text = std::fs::read_to_string(file)
        .with_context(|| format!("failed to read {}", file.display()))?;
    let key = file.file_name().and_then(|n| n.to_str()).map(key_of);
    flat(&text, key).with_context(|| format!("{} isn't a valid file", file.display()))
}

/// What pushing one item needs: its files here, and the server's.
struct Pushing<'a> {
    kind: &'static str,
    key: &'a str,
    files: Vec<&'a Local>,
    remote: Vec<(&'a String, &'a Remote)>,
    notes: Option<&'a str>,
}

impl Pushing<'_> {
    /// The file here that ends with `suffix` (`.yaml`, `.overlay.yaml`).
    fn here(&self, suffix: &str) -> Option<&Local> {
        self.files.iter().copied().find(|l| {
            l.path.ends_with(suffix) && (suffix != ".yaml" || !l.path.ends_with(".overlay.yaml"))
        })
    }

    /// The server's file that ends with `suffix`.
    fn there(&self, suffix: &str) -> Option<&str> {
        self.remote
            .iter()
            .find(|(p, _)| {
                p.ends_with(suffix) && (suffix != ".yaml" || !p.ends_with(".overlay.yaml"))
            })
            .map(|(_, r)| r.content.as_str())
    }

    fn main(&self) -> anyhow::Result<&Local> {
        self.here(".yaml")
            .with_context(|| format!("{} {} has no .yaml file", self.kind, self.key))
    }

    /// The folder its files are in.
    fn folder(&self) -> &[String] {
        self.files.first().map_or(&[][..], |l| l.folder.as_slice())
    }
}

/// Whether the parsed value differs from the server's file's in `fields`.
fn differs(here: &Json, there: Option<&str>, fields: &[&str]) -> bool {
    let there: Json = there.and_then(|t| flat(t, None).ok()).unwrap_or(Json::Null);
    fields.iter().any(|f| here[*f] != there[*f])
}

#[allow(clippy::too_many_lines)] // projects, workflows, then each kind of item, then archiving
async fn push(
    client: &Client,
    dir: &Path,
    publish: bool,
    notes: Option<&str>,
) -> anyhow::Result<()> {
    // Engine projects first, so items can go in the ones made here.
    let mut projects = Projects::load(client).await;
    let archiving = push_projects(client, dir, &mut projects).await?;
    let workflows = dir.join("workflows");
    if workflows.is_dir() {
        crate::workflow_cli::push(client, &[workflows], publish, notes, &projects).await?;
    }
    let remote = remote(client, true).await?;
    let local = local(dir)?;
    let mut items: BTreeMap<(&'static str, &str), Vec<&Local>> = BTreeMap::new();
    for l in local
        .iter()
        .filter(|l| l.kind != "workflow" && l.kind != "engine_project")
    {
        items.entry((l.kind, l.key.as_str())).or_default().push(l);
    }
    let mut lists: BTreeMap<&str, BTreeMap<String, Json>> = BTreeMap::new();
    let mut folders: BTreeMap<&str, Vec<Json>> = BTreeMap::new();
    let mut saved_count = 0;
    for ((kind, key), files) in items {
        let theirs: Vec<(&String, &Remote)> = remote
            .iter()
            .filter(|(_, r)| r.kind == kind && r.key == key)
            .collect();
        let unchanged = files.len() == theirs.len()
            && files.iter().all(|l| {
                theirs.iter().any(|(p, r)| {
                    **p == l.path
                        && std::fs::read_to_string(&l.file).is_ok_and(|t| same(p, &t, &r.content))
                })
            });
        if unchanged {
            continue;
        }
        let item = Pushing {
            kind,
            key,
            files,
            remote: theirs,
            notes,
        };
        if !lists.contains_key(kind) {
            let path = match kind {
                "form" => "/api/v1/forms",
                "script" => "/api/v1/scripts",
                "snippet" => "/api/v1/snippets",
                "report" => "/api/v1/reports",
                "report_block" => "/api/v1/report-blocks",
                "widget" => "/api/v1/widgets",
                "dashboard" => "/api/v1/dashboards",
                "integration" => "/api/v1/integrations",
                _ => "/api/v1/kb/templates",
            };
            match listed(client, path).await {
                Ok(list) => {
                    lists.insert(kind, list);
                }
                Err(e) => {
                    println!("couldn't save {kind} {key}: {e:#}");
                    continue;
                }
            }
        }
        let existing = lists[kind].get(key).cloned();
        let saved = match kind {
            "form" => push_form(client, &item, existing.as_ref()).await,
            "script" => push_script(client, &item, existing.as_ref()).await,
            "snippet" => push_snippet(client, &item, existing.as_ref()).await,
            "report" => push_report(client, &item, existing.as_ref(), ItemKind::Report).await,
            "report_block" => {
                push_report(client, &item, existing.as_ref(), ItemKind::ReportBlock).await
            }
            "widget" => push_report(client, &item, existing.as_ref(), ItemKind::Widget).await,
            "dashboard" => push_dashboard(client, &item, existing.as_ref()).await,
            "integration" => push_integration(client, &item, existing.as_ref()).await,
            _ => push_template(client, &item, existing.as_ref()).await,
        };
        let saved = match saved {
            Ok(saved) => saved,
            Err(e) => {
                println!("couldn't save {kind} {key}: {e:#}");
                continue;
            }
        };
        saved_count += 1;
        if matches!(
            kind,
            "form" | "script" | "snippet" | "report" | "report_block" | "widget" | "dashboard"
        ) {
            // Tags, by name, when the file's differ from the server's.
            let here = item.main().and_then(|m| load(&m.file));
            if let Ok(here) = here
                && differs(&here, item.there(".yaml"), &["tags"])
            {
                let wanted = tag_names(&here["tags"]);
                let id = saved["id"].as_str().unwrap_or_default();
                let path = format!("/api/v1/folders/tags/{kind}/{id}");
                let body = json!({ "names": wanted });
                match client.send(reqwest::Method::PUT, &path, Some(&body)).await {
                    Ok(_) => println!("tagged {kind} {key}: {}", show_tags(&wanted)),
                    Err(e) => println!("  couldn't tag {kind} {key}: {e:#}"),
                }
            }
            if !folders.contains_key(kind) {
                folders.insert(kind, client.folders_of(kind).await?);
            }
            let list = folders.get_mut(kind).expect("just loaded");
            file_as(client, kind, list, &saved, key, item.folder()).await?;
            // The engine project, by key, when the file's differs.
            if let Ok(here) = item.main().and_then(|m| load(&m.file))
                && differs(&here, item.there(".yaml"), &["project"])
            {
                let id = saved["id"].as_str().unwrap_or_default();
                let wanted = here["project"].as_str();
                projects
                    .place(client, kind, id, existing.as_ref(), key, wanted)
                    .await;
            }
        }
    }
    println!("{saved_count} item(s) saved besides workflows and engine projects.");
    // Archived last: an archived project takes no new items.
    for (key, id) in archiving {
        let body = json!({ "archived": true });
        let path = format!("/api/v1/engine-projects/{id}");
        match client
            .send(reqwest::Method::PATCH, &path, Some(&body))
            .await
        {
            Ok(_) => println!("archived engine project {key}"),
            Err(e) => println!("  couldn't archive engine project {key}: {e:#}"),
        }
    }
    Ok(())
}

/// A knowledge page as files have it.
type PageFile = huxley_packs::knowledge::PageFile;

/// The pages among an engine project's files (path, text), in order.
fn pages_of<'a>(files: impl Iterator<Item = (&'a str, &'a str)>) -> anyhow::Result<Vec<PageFile>> {
    let pages: Vec<(&str, &str)> = files
        .filter_map(|(path, text)| Some((path.rsplit_once("/knowledge/")?.1, text)))
        .collect();
    huxley_packs::knowledge::parse_all(pages).map_err(|e| anyhow::anyhow!(e))
}

/// Saves the engine projects in `engine-projects/` that differ from the
/// server's: made or changed (name, description, restored), their tags,
/// and their knowledge pages added, saved over (a page has no drafts: the
/// file wins, and its revision goes up), deleted when their files are gone,
/// and put in the files' order. Projects with no folder here are left
/// alone. Returns those to archive once their items are in them.
async fn push_projects(
    client: &Client,
    dir: &Path,
    projects: &mut Projects,
) -> anyhow::Result<Vec<(String, String)>> {
    let local = local_projects(dir)?;
    if local.is_empty() {
        return Ok(Vec::new());
    }
    let remote = remote(client, true).await?;
    let mut by_key: BTreeMap<&str, Vec<&Local>> = BTreeMap::new();
    for l in &local {
        by_key.entry(l.key.as_str()).or_default().push(l);
    }
    let mut archiving = Vec::new();
    let mut saved = 0;
    for (key, files) in by_key {
        let theirs: Vec<(&String, &Remote)> = remote
            .iter()
            .filter(|(_, r)| r.kind == "engine_project" && r.key == key)
            .collect();
        let unchanged = files.len() == theirs.len()
            && files.iter().all(|l| {
                theirs.iter().any(|(p, r)| {
                    **p == l.path
                        && std::fs::read_to_string(&l.file).is_ok_and(|t| same(p, &t, &r.content))
                })
            });
        if unchanged {
            continue;
        }
        match push_project(client, key, &files, &theirs, projects).await {
            Ok(archive) => {
                saved += 1;
                archiving.extend(archive);
            }
            Err(e) => println!("couldn't save engine project {key}: {e:#}"),
        }
    }
    println!("{saved} engine project(s) saved.");
    Ok(archiving)
}

#[allow(clippy::too_many_lines)] // the project, its tags, then its pages
async fn push_project(
    client: &Client,
    key: &str,
    files: &[&Local],
    theirs: &[(&String, &Remote)],
    projects: &mut Projects,
) -> anyhow::Result<Option<(String, String)>> {
    let main = files
        .iter()
        .find(|l| l.path.ends_with("/project.yaml"))
        .with_context(|| format!("{PROJECTS_DIR}/{key} has no project.yaml"))?;
    let v = load(&main.file)?;
    let name = v["name"]
        .as_str()
        .with_context(|| format!("{} has no name", main.path))?;
    let description = v["description"].as_str();
    let archived = v["archived"].as_bool().unwrap_or(false);
    let texts: Vec<(String, String)> = files
        .iter()
        .filter(|l| l.path.contains("/knowledge/"))
        .map(|l| Ok((l.path.clone(), std::fs::read_to_string(&l.file)?)))
        .collect::<anyhow::Result<_>>()?;
    let pages = pages_of(texts.iter().map(|(p, t)| (p.as_str(), t.as_str())))?;
    let there: Json = theirs
        .iter()
        .find(|(p, _)| p.ends_with("/project.yaml"))
        .and_then(|(_, r)| serde_saphyr::from_str(&r.content).ok())
        .unwrap_or(Json::Null);
    let their_pages =
        pages_of(theirs.iter().map(|(p, r)| (p.as_str(), r.content.as_str()))).unwrap_or_default();
    let was_archived = there["archived"].as_bool().unwrap_or(false);

    let id = if let Some(id) = projects.id_of(key) {
        let id = id.to_owned();
        let mut changes = serde_json::Map::new();
        if there["name"].as_str() != Some(name) {
            changes.insert("name".into(), json!(name));
        }
        if there["description"].as_str() != description {
            changes.insert("description".into(), json!(description.unwrap_or("")));
        }
        // Restored first, so its pages can change.
        if was_archived && !archived {
            changes.insert("archived".into(), json!(false));
        }
        if !changes.is_empty() {
            client
                .send(
                    reqwest::Method::PATCH,
                    &format!("/api/v1/engine-projects/{id}"),
                    Some(&Json::Object(changes)),
                )
                .await?;
            println!("saved engine project {key}");
        }
        id
    } else {
        let body = json!({ "orgId": client.org_id, "key": key, "name": name,
                           "description": description });
        let made = client.post("/api/v1/engine-projects", &body).await?;
        let id = made["id"].as_str().unwrap_or_default().to_owned();
        projects.add(key, &id);
        println!("created engine project {key}");
        id
    };

    // Tags, by name, when the file's differ from the server's.
    let tags_of = |v: &Json| {
        let mut names = tag_names(&v["tags"]);
        crate::workflow_cli::sort_tags(&mut names);
        names
    };
    let wanted = tags_of(&v);
    if wanted != tags_of(&there) {
        let path = format!("/api/v1/engine-projects/{id}/tags");
        let body = json!({ "names": wanted });
        match client.send(reqwest::Method::PUT, &path, Some(&body)).await {
            Ok(_) => println!("tagged engine project {key}: {}", show_tags(&wanted)),
            Err(e) => println!("  couldn't tag engine project {key}: {e:#}"),
        }
    }

    // Knowledge pages.
    let same_pages = pages.len() == their_pages.len()
        && pages
            .iter()
            .zip(&their_pages)
            .all(|(a, b)| a.slug == b.slug && a.title == b.title && a.body == b.body);
    if !same_pages {
        if was_archived && archived {
            println!("  engine project {key} is archived: restore it to change its pages");
        } else {
            push_pages(client, key, &id, &pages, &their_pages).await?;
        }
    }
    Ok((archived && !was_archived).then(|| (key.to_owned(), id)))
}

/// Makes the project's pages what the files say.
async fn push_pages(
    client: &Client,
    key: &str,
    id: &str,
    pages: &[PageFile],
    theirs: &[PageFile],
) -> anyhow::Result<()> {
    let base = format!("/api/v1/engine-projects/{id}/pages");
    let listed = client.get(&base).await?;
    let revisions: BTreeMap<&str, i64> = listed
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p["slug"].as_str()?, p["revision"].as_i64()?)))
        .collect();
    for page in pages {
        let result = match theirs.iter().find(|t| t.slug == page.slug) {
            None => {
                let body = json!({ "slug": page.slug, "title": page.title, "body": page.body });
                client
                    .post(&base, &body)
                    .await
                    .map(|_| format!("added page {} to {key}", page.slug))
            }
            Some(t) if t.title != page.title || t.body != page.body => {
                let revision = revisions.get(page.slug.as_str()).copied().unwrap_or(1);
                let body = json!({ "revision": revision, "title": page.title, "body": page.body });
                client
                    .send(
                        reqwest::Method::PATCH,
                        &format!("{base}/{}", page.slug),
                        Some(&body),
                    )
                    .await
                    .map(|saved| {
                        format!(
                            "saved page {} of {key} (revision {revision} → {})",
                            page.slug,
                            saved["revision"].as_i64().unwrap_or(revision + 1)
                        )
                    })
            }
            Some(_) => continue,
        };
        match result {
            Ok(done) => println!("{done}"),
            Err(e) => println!("  couldn't save page {} of {key}: {e:#}", page.slug),
        }
    }
    for gone in theirs
        .iter()
        .filter(|t| !pages.iter().any(|p| p.slug == t.slug))
    {
        match client
            .send(
                reqwest::Method::DELETE,
                &format!("{base}/{}", gone.slug),
                None,
            )
            .await
        {
            Ok(_) => println!("deleted page {} of {key} (its file is gone)", gone.slug),
            Err(e) => println!("  couldn't delete page {} of {key}: {e:#}", gone.slug),
        }
    }
    // The files' order, when the server's differs.
    let now = client.get(&base).await?;
    let order: Vec<&str> = now
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["slug"].as_str())
        .collect();
    let wanted: Vec<&str> = pages.iter().map(|p| p.slug.as_str()).collect();
    if order != wanted && order.len() == wanted.len() {
        match client
            .send(
                reqwest::Method::PUT,
                &format!("{base}/order"),
                Some(&json!({ "slugs": wanted })),
            )
            .await
        {
            Ok(_) => println!("put the pages of {key} in order"),
            Err(e) => println!("  couldn't put the pages of {key} in order: {e:#}"),
        }
    }
    Ok(())
}

async fn push_form(
    client: &Client,
    item: &Pushing<'_>,
    existing: Option<&Json>,
) -> anyhow::Result<Json> {
    let v = load(&item.main()?.file)?;
    let ui = if v["ui"].is_null() {
        json!({})
    } else {
        v["ui"].clone()
    };
    // Files hold published versions (ADR-122): the fields are published
    // when they differ; the name and description apply at once.
    let publish = |id: String| async move {
        client
            .post(
                &format!("/api/v1/forms/{id}/publish"),
                &json!({ "notes": item.notes }),
            )
            .await
    };
    if let Some(form) = existing {
        let id = form["id"].as_str().unwrap_or_default();
        let current = client.get(&format!("/api/v1/forms/{id}")).await?;
        let details = json!({
            "name": v["name"], "description": v["description"], "actionFor": current["actionFor"],
            "portal": current["portal"], "portalCategory": current["portalCategory"],
        });
        let mut saved = client
            .send(
                reqwest::Method::PUT,
                &format!("/api/v1/forms/{id}"),
                Some(&details),
            )
            .await?;
        if current["schema"] != v["schema"] || current["ui"] != ui {
            let draft = json!({ "schema": v["schema"], "ui": ui, "revision": current["revision"] });
            client
                .send(
                    reqwest::Method::PUT,
                    &format!("/api/v1/forms/{id}/draft"),
                    Some(&draft),
                )
                .await?;
            saved = publish(id.to_owned()).await?;
            println!("published form {} as a new version", item.key);
        } else {
            println!("saved form {}", item.key);
        }
        Ok(saved)
    } else {
        let body = json!({ "orgId": client.org_id, "form": {
            "key": item.key, "name": v["name"], "description": v["description"],
            "schema": v["schema"], "ui": ui,
        }});
        let saved = client.post("/api/v1/forms", &body).await?;
        let published = publish(saved["id"].as_str().unwrap_or_default().to_owned()).await?;
        println!("created form {}", item.key);
        Ok(published)
    }
}

async fn push_script(
    client: &Client,
    item: &Pushing<'_>,
    existing: Option<&Json>,
) -> anyhow::Result<Json> {
    let main = item.main()?;
    let meta = load(&main.file)?;
    let language = meta["language"].as_str().unwrap_or_default();
    let ext = match language {
        "pwsh" => "ps1",
        "python" => "py",
        "javascript" => "js",
        other => bail!("{} has an unknown language {other:?}", main.path),
    };
    let source_file = item.here(&format!(".{ext}")).with_context(|| {
        format!(
            "script {} has no .{ext} file for its {language} source",
            item.key
        )
    })?;
    let source = std::fs::read_to_string(&source_file.file)?;
    let Some(script) = existing else {
        let body = json!({ "orgId": client.org_id, "script": {
            "key": item.key, "name": meta["name"], "description": meta["description"],
            "language": language, "parameters": meta["parameters"], "source": source,
        }});
        let saved = client.post("/api/v1/scripts", &body).await?;
        // Files hold published versions: publish it (ADR-122).
        let id = saved["id"].as_str().unwrap_or_default();
        let published = client
            .post(
                &format!("/api/v1/scripts/{id}/publish"),
                &json!({ "notes": item.notes }),
            )
            .await?;
        println!("created script {}", item.key);
        return Ok(published);
    };
    let id = script["id"].as_str().unwrap_or_default();
    if script["language"] != language {
        bail!("its language can't change from {}", script["language"]);
    }
    if differs(&meta, item.there(".yaml"), &["name", "description"]) {
        println!(
            "  {}: a script's name and description are changed in Huxley, not from files",
            item.key
        );
    }
    let source_changed = item.there(&format!(".{ext}")) != Some(source.as_str());
    if source_changed || differs(&meta, item.there(".yaml"), &["parameters"]) {
        let body = json!({ "source": source, "parameters": meta["parameters"],
                           "revision": script["revision"] });
        client
            .send(
                reqwest::Method::PUT,
                &format!("/api/v1/scripts/{id}/draft"),
                Some(&body),
            )
            .await?;
        client
            .post(
                &format!("/api/v1/scripts/{id}/publish"),
                &json!({ "notes": item.notes }),
            )
            .await?;
        println!("published script {} as a new version", item.key);
    }
    Ok(script.clone())
}

async fn push_snippet(
    client: &Client,
    item: &Pushing<'_>,
    existing: Option<&Json>,
) -> anyhow::Result<Json> {
    let v = load(&item.main()?.file)?;
    let Some(snippet) = existing else {
        let body = json!({ "orgId": client.org_id, "snippet": {
            "key": item.key, "name": v["name"], "description": v["description"],
            "format": v["format"], "content": v["content"],
        }});
        let saved = client.post("/api/v1/snippets", &body).await?;
        // Files hold published versions: publish it (ADR-122).
        let id = saved["id"].as_str().unwrap_or_default();
        let published = client
            .post(
                &format!("/api/v1/snippets/{id}/publish"),
                &json!({ "notes": item.notes }),
            )
            .await?;
        println!("created snippet {}", item.key);
        return Ok(published);
    };
    let id = snippet["id"].as_str().unwrap_or_default();
    let there = item.there(".yaml");
    if differs(&v, there, &["name", "description", "format"]) {
        let body =
            json!({ "name": v["name"], "description": v["description"], "format": v["format"] });
        client
            .send(
                reqwest::Method::PATCH,
                &format!("/api/v1/snippets/{id}"),
                Some(&body),
            )
            .await?;
        println!("saved snippet {}'s details", item.key);
    }
    if differs(&v, there, &["content"]) {
        let body = json!({ "content": v["content"], "revision": snippet["revision"] });
        client
            .send(
                reqwest::Method::PUT,
                &format!("/api/v1/snippets/{id}/draft"),
                Some(&body),
            )
            .await?;
        client
            .post(
                &format!("/api/v1/snippets/{id}/publish"),
                &json!({ "notes": item.notes }),
            )
            .await?;
        println!("published snippet {} as a new version", item.key);
    }
    Ok(snippet.clone())
}

/// A shared dashboard (ADR-134): made (published, with the file's key), or
/// its name and description saved and a changed grid published as a new
/// version.
async fn push_dashboard(
    client: &Client,
    item: &Pushing<'_>,
    existing: Option<&Json>,
) -> anyhow::Result<Json> {
    let v = load(&item.main()?.file)?;
    let spec = json!({ "range": v.get("range").cloned().unwrap_or(json!("last_30_days")),
                       "cells": v.get("cells").cloned().unwrap_or(json!([])) });
    let Some(dashboard) = existing else {
        let body = json!({ "orgId": client.org_id, "shared": true, "key": item.key,
                           "dashboard": { "name": v["name"], "description": v["description"], "spec": spec } });
        let saved = client.post("/api/v1/dashboards", &body).await?;
        println!("created dashboard {}", item.key);
        return Ok(saved);
    };
    let id = dashboard["id"].as_str().unwrap_or_default();
    let base = format!("/api/v1/dashboards/{id}");
    if dashboard["name"] != v["name"] || dashboard["description"] != v["description"] {
        client
            .send(
                reqwest::Method::PATCH,
                &base,
                Some(&json!({ "name": v["name"], "description": v["description"] })),
            )
            .await?;
    }
    let now = client.get(&base).await?;
    if now["spec"] == spec {
        return Ok(now);
    }
    client
        .send(
            reqwest::Method::PUT,
            &format!("{base}/draft"),
            Some(&json!({ "revision": now["revision"], "spec": spec })),
        )
        .await?;
    let saved = client
        .post(&format!("{base}/publish"), &json!({ "notes": item.notes }))
        .await?;
    println!("published dashboard {} as a new version", item.key);
    Ok(saved)
}

/// A report or report block (ADR-133), or a widget (ADR-134): made and
/// published, or its name and description saved, and a changed spec
/// published as a new version.
async fn push_report(
    client: &Client,
    item: &Pushing<'_>,
    existing: Option<&Json>,
    kind: ItemKind,
) -> anyhow::Result<Json> {
    let (base, noun) = match kind {
        ItemKind::Report => ("/api/v1/reports", "report"),
        ItemKind::Widget => ("/api/v1/widgets", "widget"),
        _ => ("/api/v1/report-blocks", "report block"),
    };
    let v = load(&item.main()?.file)?;
    let spec = Json::Object(
        kind.spec_keys()
            .iter()
            .filter_map(|k| Some(((*k).to_owned(), v.get(*k)?.clone())))
            .filter(|(_, v)| !v.is_null())
            .collect(),
    );
    let Some(report) = existing else {
        let body = json!({ "orgId": client.org_id, "key": item.key, "name": v["name"],
                           "description": v["description"], "spec": spec, "publish": true });
        let saved = client.post(base, &body).await?;
        println!("created {noun} {}", item.key);
        return Ok(saved);
    };
    let id = report["id"].as_str().unwrap_or_default();
    let there = item.there(".yaml");
    if differs(&v, there, &["name", "description"]) {
        let body = json!({ "name": v["name"], "description": v["description"] });
        client
            .send(reqwest::Method::PATCH, &format!("{base}/{id}"), Some(&body))
            .await?;
        println!("saved {noun} {}'s details", item.key);
    }
    if differs(&v, there, kind.spec_keys()) {
        let body = json!({ "spec": spec, "revision": report["revision"] });
        client
            .send(
                reqwest::Method::PUT,
                &format!("{base}/{id}/draft"),
                Some(&body),
            )
            .await?;
        client
            .post(
                &format!("{base}/{id}/publish"),
                &json!({ "notes": item.notes }),
            )
            .await?;
        println!("published {noun} {} as a new version", item.key);
    }
    Ok(report.clone())
}

async fn push_template(
    client: &Client,
    item: &Pushing<'_>,
    existing: Option<&Json>,
) -> anyhow::Result<Json> {
    let v = load(&item.main()?.file)?;
    // `public` was merged into `clients`; older files may still say it.
    let visibility = match v["visibility"].as_str() {
        Some("public") => json!("clients"),
        _ => v["visibility"].clone(),
    };
    let fields = json!({
        "name": v["name"], "description": v["description"], "title": v["title"],
        "body": v["body"], "visibility": visibility, "tags": v["tags"],
    });
    if let Some(template) = existing {
        let id = template["id"].as_str().unwrap_or_default();
        let mut body = fields;
        body["categoryId"] = template["categoryId"].clone();
        body["version"] = template["version"].clone();
        let saved = client
            .send(
                reqwest::Method::PUT,
                &format!("/api/v1/kb/templates/{id}"),
                Some(&body),
            )
            .await?;
        println!("saved knowledge template {}", item.key);
        Ok(saved)
    } else {
        let mut template = fields;
        template["key"] = json!(item.key);
        let saved = client
            .post(
                "/api/v1/kb/templates",
                &json!({ "orgId": client.org_id, "template": template }),
            )
            .await?;
        println!("created knowledge template {}", item.key);
        Ok(saved)
    }
}

async fn push_integration(
    client: &Client,
    item: &Pushing<'_>,
    existing: Option<&Json>,
) -> anyhow::Result<Json> {
    let spec = std::fs::read_to_string(&item.main()?.file)?;
    let overlay = match item.here(".overlay.yaml") {
        Some(l) => load(&l.file)?,
        None => json!({}),
    };
    let saved = if let Some(integration) = existing {
        let id = integration["id"].as_str().unwrap_or_default();
        if !item
            .there(".yaml")
            .is_some_and(|t| same("spec.yaml", &spec, t))
        {
            let body = json!({ "spec": spec, "baseVersion": integration["currentVersion"] });
            client
                .send(
                    reqwest::Method::PUT,
                    &format!("/api/v1/integrations/{id}/spec"),
                    Some(&body),
                )
                .await?;
            println!("saved integration {}'s spec as a new version", item.key);
        }
        integration.clone()
    } else {
        let saved = client
            .post(
                "/api/v1/integrations",
                &json!({ "orgId": client.org_id, "key": item.key, "spec": spec }),
            )
            .await?;
        println!("imported integration {}", item.key);
        saved
    };
    let theirs: Json = item
        .there(".overlay.yaml")
        .and_then(|t| serde_saphyr::from_str(t).ok())
        .unwrap_or_else(|| json!({}));
    if overlay != theirs {
        let id = saved["id"].as_str().unwrap_or_default();
        client
            .send(
                reqwest::Method::PUT,
                &format!("/api/v1/integrations/{id}/overlay"),
                Some(&overlay),
            )
            .await?;
        println!("saved integration {}'s overlay", item.key);
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_come_from_file_names() {
        assert_eq!(key_of("onboard.yaml"), "onboard");
        assert_eq!(key_of("psa.overlay.yaml"), "psa");
        assert_eq!(key_of("make-mailbox.ps1"), "make-mailbox");
    }

    #[test]
    fn data_files_compare_as_values() {
        assert!(same("a.yaml", "name: A\nb: 1\n", "b: 1\nname: 'A'\n"));
        assert!(!same("a.yaml", "name: A\n", "name: B\n"));
        assert!(!same("a.py", "print(1)\n", "print(1)"));
        assert!(same("a.yaml", "name: A\ndescription: null\n", "name: A\n"));
    }

    /// A form's, script's or snippet's file (ADR-130) from its flat fields
    /// written as YAML.
    fn doc(kind: ItemKind, key: &str, flat: &str) -> String {
        let flat: Json = serde_saphyr::from_str(flat).unwrap();
        huxley_hwf::item::to_file(kind, key, &flat).unwrap()
    }

    fn write(dir: &Path, path: &str, text: &str) {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// One item of each kind, a form in a folder; the workflow and the
    /// snippet tagged.
    fn seed(here: &Path) {
        write(
            here,
            "workflows/hello.yaml",
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: { key: hello, name: Hello, tags: [Nightly] }\nspec:\n  steps:\n    - { id: x, type: transform, output: hi }\n",
        );
        write(
            here,
            "forms/Intake/new-starter.yaml",
            &doc(
                ItemKind::Form,
                "new-starter",
                "name: New starter\ndescription: Who is joining\nschema:\n  type: object\n  properties:\n    name: { type: string }\n",
            ),
        );
        write(
            here,
            "scripts/make-mailbox.yaml",
            &doc(
                ItemKind::Script,
                "make-mailbox",
                "name: Make a mailbox\nlanguage: python\nparameters: { type: object, properties: {} }\n",
            ),
        );
        write(here, "scripts/make-mailbox.py", "print('hello')\n");
        write(
            here,
            "snippets/welcome.yaml",
            &doc(
                ItemKind::Snippet,
                "welcome",
                "name: Welcome\ntags: [Onboarding, Nightly]\nformat: markdown\ncontent: |\n  # Welcome\n",
            ),
        );
        write(
            here,
            "integrations/psa.yaml",
            "openapi: 3.0.0\ninfo: { title: PSA, version: '1' }\nservers: [{ url: 'https://psa.example' }]\npaths:\n  /tickets:\n    get: { operationId: listTickets, responses: { '200': { description: ok } } }\n",
        );

        write(
            here,
            "kb-templates/runbook.yaml",
            "name: Runbook\ntitle: 'Runbook: '\nvisibility: internal\ntags: [ops]\nbody: |\n  ## Steps\n",
        );
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // one scenario, start to finish
    async fn items_round_trip_through_files() {
        let Some((_db, connection)) = crate::workflow_cli::folder_tests::server().await else {
            return;
        };
        let client = Client::new(&connection).await.unwrap();
        client
            .send(
                reqwest::Method::PUT,
                "/api/v1/modules/knowledge",
                Some(&json!({ "enabled": true })),
            )
            .await
            .unwrap();
        let here = std::env::temp_dir().join(format!("huxley-sync-{}", uuid::Uuid::now_v7()));
        seed(&here);
        push(&client, &here, true, Some("From Git")).await.unwrap();
        let workflows = client.get("/api/v1/workflows").await.unwrap();
        assert!(
            workflows
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["key"] == "hello" && w["currentVersion"] == 1)
        );
        let forms = listed(&client, "/api/v1/forms").await.unwrap();
        let folders = client.folders_of("form").await.unwrap();
        let intake = folders.iter().find(|f| f["name"] == "Intake").unwrap();
        assert_eq!(forms["new-starter"]["folderId"], intake["id"]);
        // Tags by name, made as they're needed.
        let snippets = listed(&client, "/api/v1/snippets").await.unwrap();
        let welcome = snippets["welcome"]["id"].as_str().unwrap().to_owned();
        let tags = client.tags_of("snippet").await.unwrap();
        assert_eq!(tags[&welcome], ["Nightly", "Onboarding"]);
        let hello = workflows
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["key"] == "hello")
            .unwrap();
        let tags = client.tags_of("workflow").await.unwrap();
        assert_eq!(tags[hello["id"].as_str().unwrap()], ["Nightly"]);
        let draft = client
            .get(&format!(
                "/api/v1/workflows/{}",
                hello["id"].as_str().unwrap()
            ))
            .await
            .unwrap();
        assert!(
            draft["draft"]["metadata"].get("tags").is_none(),
            "not in the document"
        );

        // Pulled elsewhere, the files say what was pushed.
        let there = std::env::temp_dir().join(format!("huxley-sync-{}", uuid::Uuid::now_v7()));
        pull(&client, &there, false).await.unwrap();
        for path in [
            "workflows/hello.yaml",
            "forms/Intake/new-starter.yaml",
            "scripts/make-mailbox.yaml",
            "scripts/make-mailbox.py",
            "snippets/welcome.yaml",
            "integrations/psa.yaml",
            "kb-templates/runbook.yaml",
        ] {
            assert!(there.join(path).is_file(), "{path}");
        }
        assert_eq!(diff(&client, &there, false).await.unwrap(), 0);
        assert_eq!(
            std::fs::read_to_string(there.join("scripts/make-mailbox.py")).unwrap(),
            "print('hello')\n"
        );
        let pulled = load(&there.join("snippets/welcome.yaml")).unwrap();
        assert_eq!(pulled["tags"], json!(["Nightly", "Onboarding"]));
        let pulled = load(&there.join("workflows/hello.yaml")).unwrap();
        assert_eq!(pulled["metadata"]["tags"], json!(["Nightly"]));

        // A change made in the files: seen, pushed as a new version, and
        // nothing else is saved again.
        write(
            &there,
            "snippets/welcome.yaml",
            &doc(
                ItemKind::Snippet,
                "welcome",
                "name: Welcome\ntags: [Nightly, Onboarding]\nformat: markdown\ncontent: |\n  # Welcome aboard\n",
            ),
        );
        write(&there, "scripts/make-mailbox.py", "print('hello again')\n");
        assert_eq!(diff(&client, &there, false).await.unwrap(), 2);
        push(&client, &there, false, None).await.unwrap();
        assert_eq!(diff(&client, &there, false).await.unwrap(), 0);
        let snippets = listed(&client, "/api/v1/snippets").await.unwrap();
        assert_eq!(snippets["welcome"]["currentVersion"], 2);
        let scripts = listed(&client, "/api/v1/scripts").await.unwrap();
        assert_eq!(scripts["make-mailbox"]["currentVersion"], 2);
        push(&client, &there, false, None).await.unwrap();
        let snippets = listed(&client, "/api/v1/snippets").await.unwrap();
        assert_eq!(
            snippets["welcome"]["currentVersion"], 2,
            "unchanged files save nothing"
        );

        // A tag taken off in the files comes off; nothing else changes.
        write(
            &there,
            "snippets/welcome.yaml",
            &doc(
                ItemKind::Snippet,
                "welcome",
                "name: Welcome\ntags: [Onboarding]\nformat: markdown\ncontent: |\n  # Welcome aboard\n",
            ),
        );
        push(&client, &there, false, None).await.unwrap();
        let tags = client.tags_of("snippet").await.unwrap();
        assert_eq!(tags[&welcome], ["Onboarding"]);
        let snippets = listed(&client, "/api/v1/snippets").await.unwrap();
        assert_eq!(snippets["welcome"]["currentVersion"], 2);
        assert_eq!(diff(&client, &there, false).await.unwrap(), 0);

        // An item moved to another folder in the files moves.
        std::fs::create_dir_all(there.join("forms/Leavers")).unwrap();
        std::fs::rename(
            there.join("forms/Intake/new-starter.yaml"),
            there.join("forms/Leavers/new-starter.yaml"),
        )
        .unwrap();
        push(&client, &there, false, None).await.unwrap();
        let forms = listed(&client, "/api/v1/forms").await.unwrap();
        let folders = client.folders_of("form").await.unwrap();
        let leavers = folders.iter().find(|f| f["name"] == "Leavers").unwrap();
        assert_eq!(forms["new-starter"]["folderId"], leavers["id"]);
    }

    /// A shared dashboard's tags travel by name: pushed from its file,
    /// pulled into it, and taken off when the file drops them (sc-172).
    #[tokio::test]
    async fn dashboard_tags_round_trip_through_files() {
        let Some((_db, connection)) = crate::workflow_cli::folder_tests::server().await else {
            return;
        };
        let client = Client::new(&connection).await.unwrap();
        let here = std::env::temp_dir().join(format!("huxley-sync-{}", uuid::Uuid::now_v7()));
        let board = |tags: &str| {
            doc(
                ItemKind::Dashboard,
                "desk",
                &format!(
                    "name: Desk\ntags: {tags}\nrange: last_7_days\ncells:\n  - {{ id: t, x: 0, y: 0, w: 9, h: 1, text: {{ heading: Hello }} }}\n"
                ),
            )
        };
        write(&here, "dashboards/Ops/desk.yaml", &board("[Nightly, Desk]"));
        push(&client, &here, true, None).await.unwrap();
        let boards = listed(&client, "/api/v1/dashboards").await.unwrap();
        let desk = boards["desk"]["id"].as_str().unwrap().to_owned();
        let folders = client.folders_of("dashboard").await.unwrap();
        let ops = folders.iter().find(|f| f["name"] == "Ops").unwrap();
        assert_eq!(boards["desk"]["folderId"], ops["id"]);
        let tags = client.tags_of("dashboard").await.unwrap();
        assert_eq!(tags[&desk], ["Desk", "Nightly"]);

        // Pulled elsewhere, the file has them; nothing differs.
        let there = std::env::temp_dir().join(format!("huxley-sync-{}", uuid::Uuid::now_v7()));
        pull(&client, &there, false).await.unwrap();
        let pulled = load(&there.join("dashboards/Ops/desk.yaml")).unwrap();
        assert_eq!(pulled["tags"], json!(["Desk", "Nightly"]));
        assert_eq!(diff(&client, &there, false).await.unwrap(), 0);

        // A tag taken off in the file comes off, without a new version.
        write(&there, "dashboards/Ops/desk.yaml", &board("[Desk]"));
        assert_eq!(diff(&client, &there, false).await.unwrap(), 1);
        push(&client, &there, false, None).await.unwrap();
        let tags = client.tags_of("dashboard").await.unwrap();
        assert_eq!(tags[&desk], ["Desk"]);
        let boards = listed(&client, "/api/v1/dashboards").await.unwrap();
        assert_eq!(boards["desk"]["currentVersion"], 1);
        assert_eq!(diff(&client, &there, false).await.unwrap(), 0);
    }

    /// The organization's project with `key`, archived ones too.
    async fn project(client: &Client, key: &str) -> Json {
        let all = client
            .get(&format!(
                "/api/v1/engine-projects?orgId={}&archived=true",
                client.org_id
            ))
            .await
            .unwrap();
        all.as_array()
            .unwrap()
            .iter()
            .find(|p| p["key"] == key)
            .cloned()
            .unwrap_or(Json::Null)
    }

    /// A project's pages: (slug, title, revision), in order.
    async fn pages(client: &Client, project: &Json) -> Vec<(String, String, i64)> {
        let id = project["id"].as_str().unwrap();
        let list = client
            .get(&format!("/api/v1/engine-projects/{id}/pages"))
            .await
            .unwrap();
        list.as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["slug"].as_str().unwrap().to_owned(),
                    p["title"].as_str().unwrap().to_owned(),
                    p["revision"].as_i64().unwrap(),
                )
            })
            .collect()
    }

    const PAGES: &str = "engine-projects/new-starters/knowledge";

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // one scenario, start to finish
    async fn engine_projects_round_trip_through_files() {
        let Some((_db, connection)) = crate::workflow_cli::folder_tests::server().await else {
            return;
        };
        let client = Client::new(&connection).await.unwrap();
        let here = std::env::temp_dir().join(format!("huxley-sync-{}", uuid::Uuid::now_v7()));
        write(
            &here,
            "engine-projects/new-starters/project.yaml",
            "name: New starters\ndescription: Onboarding\ntags: [Onboarding]\n",
        );
        write(
            &here,
            &format!("{PAGES}/01-overview.md"),
            "---\ntitle: Overview\n---\n# New starters\n",
        );
        write(
            &here,
            &format!("{PAGES}/02-conventions.md"),
            "---\ntitle: 'Conventions: ours'\n---\n- kebab-case keys\n",
        );
        write(
            &here,
            "workflows/hello.yaml",
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: { key: hello, name: Hello, project: new-starters }\nspec:\n  steps:\n    - { id: x, type: transform, output: hi }\n",
        );
        write(
            &here,
            "snippets/welcome.yaml",
            &doc(
                ItemKind::Snippet,
                "welcome",
                "name: Welcome\nproject: new-starters\nformat: markdown\ncontent: |\n  # Welcome\n",
            ),
        );
        // A project that isn't here, nor in the files: the script is saved,
        // in no project.
        write(
            &here,
            "scripts/make-mailbox.yaml",
            &doc(
                ItemKind::Script,
                "make-mailbox",
                "name: Make a mailbox\nproject: nowhere\nlanguage: python\nparameters: { type: object, properties: {} }\n",
            ),
        );
        write(&here, "scripts/make-mailbox.py", "print('hello')\n");
        push(&client, &here, true, None).await.unwrap();

        let made = project(&client, "new-starters").await;
        assert_eq!(made["name"], "New starters");
        assert_eq!(made["description"], "Onboarding");
        assert_eq!(made["counts"]["workflows"], 1);
        assert_eq!(made["counts"]["snippets"], 1);
        assert_eq!(made["counts"]["scripts"], 0);
        assert!(project(&client, "nowhere").await.is_null());
        assert_eq!(made["tagIds"].as_array().unwrap().len(), 1);
        assert_eq!(
            pages(&client, &made).await,
            [
                ("overview".into(), "Overview".into(), 1),
                ("conventions".into(), "Conventions: ours".into(), 1)
            ]
        );
        let workflow = client
            .get(&format!(
                "/api/v1/workflows/{}",
                client.workflows().await.unwrap()["hello"]["id"]
                    .as_str()
                    .unwrap()
            ))
            .await
            .unwrap();
        assert!(
            workflow["draft"]["metadata"].get("project").is_none(),
            "not in the document"
        );

        // Pulled elsewhere, the files say what was pushed.
        let there = std::env::temp_dir().join(format!("huxley-sync-{}", uuid::Uuid::now_v7()));
        pull(&client, &there, false).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(there.join(format!("{PAGES}/01-overview.md"))).unwrap(),
            "---\ntitle: Overview\n---\n# New starters\n"
        );
        let file = load(&there.join("engine-projects/new-starters/project.yaml")).unwrap();
        assert_eq!(
            file,
            json!({ "name": "New starters", "description": "Onboarding",
                    "tags": ["Onboarding"], "archived": false })
        );
        assert_eq!(
            load(&there.join("snippets/welcome.yaml")).unwrap()["project"],
            "new-starters"
        );
        assert_eq!(
            load(&there.join("workflows/hello.yaml")).unwrap()["metadata"]["project"],
            "new-starters"
        );
        assert!(load(&there.join("scripts/make-mailbox.yaml")).unwrap()["project"].is_null());
        assert_eq!(diff(&client, &there, false).await.unwrap(), 0);

        // Reordered, with the overview changed: the files' order, and the
        // page saved over (its revision goes up).
        std::fs::remove_file(there.join(format!("{PAGES}/01-overview.md"))).unwrap();
        std::fs::rename(
            there.join(format!("{PAGES}/02-conventions.md")),
            there.join(format!("{PAGES}/01-conventions.md")),
        )
        .unwrap();
        write(
            &there,
            &format!("{PAGES}/02-overview.md"),
            "---\ntitle: Overview\n---\n# New starters\n\nUpdated.\n",
        );
        push(&client, &there, false, None).await.unwrap();
        assert_eq!(
            pages(&client, &made).await,
            [
                ("conventions".into(), "Conventions: ours".into(), 1),
                ("overview".into(), "Overview".into(), 2)
            ]
        );
        assert_eq!(diff(&client, &there, false).await.unwrap(), 0);

        // A page whose file is gone is deleted; the snippet leaves the
        // project; the project is archived, after its items are saved.
        std::fs::remove_file(there.join(format!("{PAGES}/01-conventions.md"))).unwrap();
        write(
            &there,
            "snippets/welcome.yaml",
            &doc(
                ItemKind::Snippet,
                "welcome",
                "name: Welcome\nformat: markdown\ncontent: |\n  # Welcome\n",
            ),
        );
        write(
            &there,
            "engine-projects/new-starters/project.yaml",
            "name: New starters\ndescription: Onboarding\ntags: [Onboarding]\narchived: true\n",
        );
        push(&client, &there, false, None).await.unwrap();
        let made = project(&client, "new-starters").await;
        assert_eq!(made["archived"], true);
        assert_eq!(made["counts"]["snippets"], 0);
        assert_eq!(
            pages(&client, &made).await,
            [("overview".into(), "Overview".into(), 2)]
        );
        // Pulling numbers the pages again, and takes the old files away.
        pull(&client, &there, false).await.unwrap();
        assert!(there.join(format!("{PAGES}/01-overview.md")).is_file());
        assert!(!there.join(format!("{PAGES}/02-overview.md")).exists());
        assert_eq!(diff(&client, &there, false).await.unwrap(), 0);

        // A project with no folder here is left alone.
        std::fs::remove_dir_all(there.join("engine-projects")).unwrap();
        push(&client, &there, false, None).await.unwrap();
        assert_eq!(pages(&client, &made).await.len(), 1);
    }
}
