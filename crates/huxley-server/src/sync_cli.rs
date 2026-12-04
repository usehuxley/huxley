//! `huxley sync`: an organization's published items as files, in the
//! layout Git sync commits (ADR-116): `workflows/`, `forms/`, `scripts/`,
//! `snippets/`, `integrations/` and `kb-templates/`. Pull them into a
//! repository, see how it differs, and push its changes back, from CI or
//! by hand.
//!
//! The server renders the files (the same code Git sync uses), so pulled
//! files match committed ones byte for byte. Push compares parsed values,
//! so a file that only differs in formatting saves nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use clap::Subcommand;
use serde_json::{Value as Json, json};

use crate::workflow_cli::{Client, Connection, file_as, show_tags, tag_names};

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

/// Every file under the kinds' directories in `dir`, skipping hidden ones
/// and workflow tests.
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
    println!(
        "{} file(s) of {} item(s) pulled.",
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

fn load(file: &Path) -> anyhow::Result<Json> {
    let text = std::fs::read_to_string(file)
        .with_context(|| format!("failed to read {}", file.display()))?;
    serde_saphyr::from_str(&text).with_context(|| format!("{} isn't valid YAML", file.display()))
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
    let there: Json = there
        .and_then(|t| serde_saphyr::from_str(t).ok())
        .unwrap_or(Json::Null);
    fields.iter().any(|f| here[*f] != there[*f])
}

async fn push(
    client: &Client,
    dir: &Path,
    publish: bool,
    notes: Option<&str>,
) -> anyhow::Result<()> {
    let workflows = dir.join("workflows");
    if workflows.is_dir() {
        crate::workflow_cli::push(client, &[workflows], publish, notes).await?;
    }
    let remote = remote(client, true).await?;
    let local = local(dir)?;
    let mut items: BTreeMap<(&'static str, &str), Vec<&Local>> = BTreeMap::new();
    for l in local.iter().filter(|l| l.kind != "workflow") {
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
        if matches!(kind, "form" | "script" | "snippet") {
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
        }
    }
    println!("{saved_count} item(s) saved besides workflows.");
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

async fn push_template(
    client: &Client,
    item: &Pushing<'_>,
    existing: Option<&Json>,
) -> anyhow::Result<Json> {
    let v = load(&item.main()?.file)?;
    let fields = json!({
        "name": v["name"], "description": v["description"], "title": v["title"],
        "body": v["body"], "visibility": v["visibility"], "tags": v["tags"],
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
            "name: New starter\ndescription: Who is joining\nschema:\n  type: object\n  properties:\n    name: { type: string }\n",
        );
        write(
            here,
            "scripts/make-mailbox.yaml",
            "name: Make a mailbox\nlanguage: python\nparameters: { type: object, properties: {} }\n",
        );
        write(here, "scripts/make-mailbox.py", "print('hello')\n");
        write(
            here,
            "snippets/welcome.yaml",
            "name: Welcome\ntags: [Onboarding, Nightly]\nformat: markdown\ncontent: |\n  # Welcome\n",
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
            "name: Welcome\ntags: [Nightly, Onboarding]\nformat: markdown\ncontent: |\n  # Welcome aboard\n",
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
            "name: Welcome\ntags: [Onboarding]\nformat: markdown\ncontent: |\n  # Welcome aboard\n",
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
}
