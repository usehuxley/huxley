//! Git sync (ADR-116) against small in-memory GitHub and GitLab APIs:
//! published workflows are committed in one commit per pass, in the CLI's
//! layout; only what changed is committed again; moves, archiving and a
//! resync are followed; other files are left alone; a refused token backs
//! off with its error shown; and pull request mode keeps one request open,
//! starting again after it's merged.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::git_sync::{self, ConnectionInput, Provider, SyncMode, blob_sha};
use huxley_engine::{EgressConfig, Engine, EngineConfig};
use serde_json::{Value, json};
use uuid::Uuid;

const TOKEN: &str = "good-token";

/// A repository: commits (parents, files, message), branches, pull/merge
/// requests (head, base, open), and GitHub's trees made before commits.
/// A commit: its parents, its files by path, and its message.
type Snapshot = (Vec<String>, BTreeMap<String, String>, String);

#[derive(Default)]
struct Repo {
    commits: HashMap<String, Snapshot>,
    branches: HashMap<String, String>,
    trees: HashMap<String, BTreeMap<String, String>>,
    changes: Vec<(String, String, bool)>,
    next: u64,
}

type Shared = Arc<Mutex<Repo>>;

impl Repo {
    fn id(&mut self) -> String {
        self.next += 1;
        format!("{:040x}", self.next)
    }

    fn commit(
        &mut self,
        parents: Vec<String>,
        files: BTreeMap<String, String>,
        message: &str,
    ) -> String {
        let sha = self.id();
        self.commits
            .insert(sha.clone(), (parents, files, message.to_owned()));
        sha
    }

    fn files(&self, branch: &str) -> BTreeMap<String, String> {
        self.commits[&self.branches[branch]].1.clone()
    }

    fn message(&self, branch: &str) -> String {
        self.commits[&self.branches[branch]].2.clone()
    }

    fn history(&self, branch: &str) -> usize {
        let mut n = 0;
        let mut at = self.branches.get(branch).cloned();
        while let Some(sha) = at {
            n += 1;
            at = self.commits[&sha].0.first().cloned();
        }
        n
    }
}

fn repo_with_readme() -> Shared {
    let mut repo = Repo::default();
    let first = repo.commit(
        Vec::new(),
        [("README.md".to_owned(), "# Automations\n".to_owned())].into(),
        "Initial commit",
    );
    repo.branches.insert("main".into(), first);
    Arc::new(Mutex::new(repo))
}

async fn authorized(headers: HeaderMap, request: Request, next: Next) -> Response {
    if headers.get("authorization").and_then(|v| v.to_str().ok())
        != Some(&format!("Bearer {TOKEN}"))
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": "Bad credentials" })),
        )
            .into_response();
    }
    next.run(request).await
}

fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "Not Found" })),
    )
        .into_response()
}

// GitHub

async fn gh_repo() -> Json<Value> {
    Json(json!({ "full_name": "acme/automations" }))
}

async fn gh_ref(
    State(repo): State<Shared>,
    Path((_, _, branch)): Path<(String, String, String)>,
) -> Response {
    match repo.lock().unwrap().branches.get(&branch) {
        Some(sha) => Json(json!({ "object": { "sha": sha } })).into_response(),
        None => not_found(),
    }
}

async fn gh_tree(
    State(repo): State<Shared>,
    Path((_, _, sha)): Path<(String, String, String)>,
) -> Response {
    let repo = repo.lock().unwrap();
    let Some((_, files, _)) = repo.commits.get(&sha) else {
        return not_found();
    };
    let tree: Vec<Value> = files
        .iter()
        .map(|(path, content)| json!({ "path": path, "type": "blob", "sha": blob_sha(content) }))
        .collect();
    Json(json!({ "tree": tree, "truncated": false })).into_response()
}

async fn gh_commit(
    State(repo): State<Shared>,
    Path((_, _, sha)): Path<(String, String, String)>,
) -> Response {
    if repo.lock().unwrap().commits.contains_key(&sha) {
        Json(json!({ "sha": sha, "tree": { "sha": format!("tree:{sha}") } })).into_response()
    } else {
        not_found()
    }
}

async fn gh_new_tree(State(repo): State<Shared>, Json(body): Json<Value>) -> Json<Value> {
    let mut repo = repo.lock().unwrap();
    let base = body["base_tree"]
        .as_str()
        .unwrap()
        .trim_start_matches("tree:");
    let mut files = repo.commits[base].1.clone();
    for entry in body["tree"].as_array().unwrap() {
        let path = entry["path"].as_str().unwrap().to_owned();
        if let Some(content) = entry["content"].as_str() {
            files.insert(path, content.to_owned());
        } else {
            assert!(entry["sha"].is_null());
            assert!(
                files.remove(&path).is_some(),
                "deleting {path}, which isn't there"
            );
        }
    }
    let id = repo.id();
    repo.trees.insert(id.clone(), files);
    Json(json!({ "sha": id }))
}

async fn gh_new_commit(State(repo): State<Shared>, Json(body): Json<Value>) -> Json<Value> {
    let mut repo = repo.lock().unwrap();
    let files = repo.trees[body["tree"].as_str().unwrap()].clone();
    let parents = vec![body["parents"][0].as_str().unwrap().to_owned()];
    let sha = repo.commit(parents, files, body["message"].as_str().unwrap());
    Json(
        json!({ "sha": sha, "html_url": format!("https://github.example/acme/automations/commit/{sha}") }),
    )
}

async fn gh_move_ref(
    State(repo): State<Shared>,
    Path((_, _, branch)): Path<(String, String, String)>,
    Json(body): Json<Value>,
) -> Response {
    let mut repo = repo.lock().unwrap();
    let sha = body["sha"].as_str().unwrap().to_owned();
    if body["force"] != true {
        // A fast-forward: the commit's parent is the branch's tip.
        let tip = repo.branches.get(&branch).cloned();
        if repo.commits[&sha].0.first() != tip.as_ref() {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "message": "Update is not a fast forward" })),
            )
                .into_response();
        }
    }
    repo.branches.insert(branch, sha);
    Json(json!({})).into_response()
}

async fn gh_new_ref(State(repo): State<Shared>, Json(body): Json<Value>) -> Response {
    let mut repo = repo.lock().unwrap();
    let branch = body["ref"]
        .as_str()
        .unwrap()
        .trim_start_matches("refs/heads/")
        .to_owned();
    if repo.branches.contains_key(&branch) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "Reference already exists" })),
        )
            .into_response();
    }
    repo.branches
        .insert(branch, body["sha"].as_str().unwrap().to_owned());
    StatusCode::CREATED.into_response()
}

async fn gh_pulls(
    State(repo): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let repo = repo.lock().unwrap();
    let head = q["head"].trim_start_matches("acme:");
    let open: Vec<Value> = repo
        .changes
        .iter()
        .enumerate()
        .filter(|(_, (h, b, open))| *open && h == head && *b == q["base"])
        .map(|(i, _)| json!({ "html_url": format!("https://github.example/acme/automations/pull/{}", i + 1) }))
        .collect();
    Json(json!(open))
}

async fn gh_new_pull(
    State(repo): State<Shared>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut repo = repo.lock().unwrap();
    repo.changes.push((
        body["head"].as_str().unwrap().to_owned(),
        body["base"].as_str().unwrap().to_owned(),
        true,
    ));
    let n = repo.changes.len();
    (
        StatusCode::CREATED,
        Json(json!({ "html_url": format!("https://github.example/acme/automations/pull/{n}") })),
    )
}

fn github(repo: Shared) -> Router {
    Router::new()
        .route("/repos/{o}/{r}", get(gh_repo))
        .route("/repos/{o}/{r}/git/ref/heads/{*branch}", get(gh_ref))
        .route("/repos/{o}/{r}/git/trees", post(gh_new_tree))
        .route("/repos/{o}/{r}/git/trees/{sha}", get(gh_tree))
        .route("/repos/{o}/{r}/git/commits", post(gh_new_commit))
        .route("/repos/{o}/{r}/git/commits/{sha}", get(gh_commit))
        .route("/repos/{o}/{r}/git/refs", post(gh_new_ref))
        .route(
            "/repos/{o}/{r}/git/refs/heads/{*branch}",
            axum::routing::patch(gh_move_ref),
        )
        .route("/repos/{o}/{r}/pulls", get(gh_pulls).post(gh_new_pull))
        .layer(middleware::from_fn(authorized))
        .with_state(repo)
}

// GitLab

async fn gl_project() -> Json<Value> {
    Json(json!({ "path_with_namespace": "acme/ops/automations" }))
}

async fn gl_branch(
    State(repo): State<Shared>,
    Path((_, branch)): Path<(String, String)>,
) -> Response {
    match repo.lock().unwrap().branches.get(&branch) {
        Some(sha) => Json(json!({ "name": branch, "commit": { "id": sha } })).into_response(),
        None => not_found(),
    }
}

async fn gl_delete_branch(
    State(repo): State<Shared>,
    Path((_, branch)): Path<(String, String)>,
) -> StatusCode {
    match repo.lock().unwrap().branches.remove(&branch) {
        Some(_) => StatusCode::NO_CONTENT,
        None => StatusCode::NOT_FOUND,
    }
}

async fn gl_new_branch(
    State(repo): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let mut repo = repo.lock().unwrap();
    if repo.branches.contains_key(&q["branch"]) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "message": "Branch already exists" })),
        )
            .into_response();
    }
    repo.branches.insert(q["branch"].clone(), q["ref"].clone());
    (StatusCode::CREATED, Json(json!({ "name": q["branch"] }))).into_response()
}

/// Two entries a page, to exercise paging.
async fn gl_tree(State(repo): State<Shared>, Query(q): Query<HashMap<String, String>>) -> Response {
    let repo = repo.lock().unwrap();
    let Some((_, files, _)) = repo.commits.get(&q["ref"]) else {
        return not_found();
    };
    let prefix = q.get("path").map(|p| format!("{p}/")).unwrap_or_default();
    let entries: Vec<Value> = files
        .iter()
        .filter(|(path, _)| path.starts_with(&prefix))
        .map(|(path, content)| json!({ "path": path, "type": "blob", "id": blob_sha(content) }))
        .collect();
    if entries.is_empty() && !prefix.is_empty() {
        return not_found();
    }
    let page: usize = q["page"].parse().unwrap();
    let chunk: Vec<Value> = entries
        .iter()
        .skip((page - 1) * 2)
        .take(2)
        .cloned()
        .collect();
    let mut response = Json(json!(chunk)).into_response();
    if page * 2 < entries.len() {
        response
            .headers_mut()
            .insert("x-next-page", (page + 1).to_string().parse().unwrap());
    }
    response
}

async fn gl_commit(State(repo): State<Shared>, Json(body): Json<Value>) -> Response {
    let mut repo = repo.lock().unwrap();
    let branch = body["branch"].as_str().unwrap().to_owned();
    let parent = repo.branches[&branch].clone();
    let mut files = repo.commits[&parent].1.clone();
    for action in body["actions"].as_array().unwrap() {
        let path = action["file_path"].as_str().unwrap().to_owned();
        let exists = files.contains_key(&path);
        let ok = match action["action"].as_str().unwrap() {
            "create" => !exists,
            "update" | "delete" => exists,
            _ => false,
        };
        if !ok {
            return (StatusCode::BAD_REQUEST, Json(json!({ "message": format!("A file with this name {} exist", if exists { "already" } else { "doesn't" }) }))).into_response();
        }
        match action["content"].as_str() {
            Some(content) => {
                files.insert(path, content.to_owned());
            }
            None => {
                files.remove(&path);
            }
        }
    }
    let sha = repo.commit(
        vec![parent],
        files,
        body["commit_message"].as_str().unwrap(),
    );
    repo.branches.insert(branch, sha.clone());
    (StatusCode::CREATED, Json(json!({ "id": sha, "web_url": format!("https://gitlab.example/acme/ops/automations/-/commit/{sha}") }))).into_response()
}

async fn gl_mrs(
    State(repo): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let repo = repo.lock().unwrap();
    let open: Vec<Value> = repo
        .changes
        .iter()
        .enumerate()
        .filter(|(_, (h, b, open))| *open && *h == q["source_branch"] && *b == q["target_branch"])
        .map(|(i, _)| json!({ "web_url": format!("https://gitlab.example/acme/ops/automations/-/merge_requests/{}", i + 1) }))
        .collect();
    Json(json!(open))
}

async fn gl_new_mr(
    State(repo): State<Shared>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut repo = repo.lock().unwrap();
    repo.changes.push((
        body["source_branch"].as_str().unwrap().to_owned(),
        body["target_branch"].as_str().unwrap().to_owned(),
        true,
    ));
    let n = repo.changes.len();
    (
        StatusCode::CREATED,
        Json(
            json!({ "web_url": format!("https://gitlab.example/acme/ops/automations/-/merge_requests/{n}") }),
        ),
    )
}

fn gitlab(repo: Shared) -> Router {
    Router::new()
        .route("/api/v4/projects/{p}", get(gl_project))
        .route(
            "/api/v4/projects/{p}/repository/branches",
            post(gl_new_branch),
        )
        .route(
            "/api/v4/projects/{p}/repository/branches/{b}",
            get(gl_branch).delete(gl_delete_branch),
        )
        .route("/api/v4/projects/{p}/repository/tree", get(gl_tree))
        .route("/api/v4/projects/{p}/repository/commits", post(gl_commit))
        .route(
            "/api/v4/projects/{p}/merge_requests",
            get(gl_mrs).post(gl_new_mr),
        )
        .layer(middleware::from_fn(authorized))
        .with_state(repo)
}

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://localhost:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

fn engine(pools: &huxley_db::testing::TestPools) -> Engine {
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    Engine::with_config(pools.app.clone(), crypto, &config)
}

fn document(key: &str, message: &str) -> Value {
    json!({
        "apiVersion": "usehuxley.io/v1",
        "kind": "Workflow",
        "metadata": { "key": key, "name": key },
        "spec": { "steps": [{ "id": "say", "type": "transform", "output": message }] }
    })
}

/// Publishes `key` (creating it the first time) with `message`, and
/// returns its id.
async fn publish(
    pools: &huxley_db::testing::TestPools,
    org: Uuid,
    key: &str,
    message: &str,
) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let existing: Option<(Uuid, i32)> =
        sqlx::query_as("SELECT id, revision FROM workflows WHERE org_id = $1 AND key = $2")
            .bind(org)
            .bind(key)
            .fetch_optional(&mut *tx)
            .await
            .unwrap();
    let id = match existing {
        Some((id, revision)) => {
            huxley_workflows::save_draft(
                &mut tx,
                &ctx,
                &expr,
                id,
                revision,
                document(key, message),
            )
            .await
            .unwrap();
            id
        }
        None => {
            huxley_workflows::create(&mut tx, &ctx, &expr, org, document(key, message))
                .await
                .unwrap()
                .summary
                .id
        }
    };
    huxley_workflows::publish(&mut tx, &ctx, &expr, id, Some("A note on this version"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    id
}

async fn exec(pools: &huxley_db::testing::TestPools, sql: &'static str, a: Uuid, b: Option<Uuid>) {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(sql)
        .bind(a)
        .bind(b)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn connection(engine: &Engine, org: Uuid) -> git_sync::GitConnection {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await.unwrap();
    git_sync::get(&mut tx, org).await.unwrap().unwrap()
}

/// Makes the next pass due now (a failure backs off).
async fn due(pools: &huxley_db::testing::TestPools) {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE git_connections SET next_attempt_at = now()")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

fn file(key: &str, message: &str) -> String {
    huxley_hwf::yaml::to_file(&document(key, message)).unwrap()
}

fn github_input(base: &str) -> ConnectionInput {
    ConnectionInput {
        provider: Provider::Github,
        api_url: Some(base.to_owned()),
        repository: "acme/automations".into(),
        branch: "main".into(),
        folder: Some("huxley".into()),
        mode: SyncMode::Direct,
        include_system: false,
        token: Some(TOKEN.into()),
        enabled: true,
    }
}

/// Files workflow `id` in a new folder named `name`.
async fn file_in(pools: &huxley_db::testing::TestPools, id: Uuid, name: &str) {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let folder = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO folders (id, org_id, kind, name) \
         VALUES ($1, (SELECT org_id FROM workflows WHERE id = $2), 'workflow', $3)",
    )
    .bind(folder)
    .bind(id)
    .bind(name)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE workflows SET folder_id = $1 WHERE id = $2")
        .bind(folder)
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn published_workflows_are_committed_to_github() {
    let Some(db) = isolated("git_sync_github").await else {
        return;
    };
    let pools = db.pools.clone();
    let org = ensure_root(&pools).await;
    let engine = engine(&pools);
    let ctx = RequestContext::system(Via::System);
    let repo = repo_with_readme();
    let base = serve(github(repo.clone())).await;

    let alpha = publish(&pools, org, "alpha", "one").await;
    let beta = publish(&pools, org, "beta", "two").await;
    let input = github_input(&base);
    let saved = engine.save_git_connection(&ctx, org, &input).await.unwrap();
    assert!(saved.resync);
    let tested = engine.test_git_connection(org).await.unwrap().unwrap();
    assert!(tested.unwrap().starts_with("Connected. main is at "));

    // Both, in one commit; the README stays.
    assert_eq!(engine.sync_git().await.unwrap(), 2);
    {
        let repo = repo.lock().unwrap();
        let files = repo.files("main");
        assert_eq!(files["README.md"], "# Automations\n");
        assert_eq!(files["huxley/workflows/alpha.yaml"], file("alpha", "one"));
        assert_eq!(files["huxley/workflows/beta.yaml"], file("beta", "two"));
        assert_eq!(repo.history("main"), 2);
        let message = repo.message("main");
        assert!(message.starts_with("Sync 2 items from Huxley"), "{message}");
        assert!(message.contains("- Publish workflow alpha v1"), "{message}");
        assert!(message.ends_with("[skip ci]"), "{message}");
    }
    let c = connection(&engine, org).await;
    assert!(!c.resync);
    assert_eq!(c.files, 2);
    assert!(c.last_commit_url.unwrap().contains("/commit/"));

    // Nothing new: no commit.
    assert_eq!(engine.sync_git().await.unwrap(), 0);
    assert_eq!(repo.lock().unwrap().history("main"), 2);

    // A new version.
    publish(&pools, org, "alpha", "one, again").await;
    assert_eq!(engine.sync_git().await.unwrap(), 1);
    {
        let repo = repo.lock().unwrap();
        assert_eq!(
            repo.files("main")["huxley/workflows/alpha.yaml"],
            file("alpha", "one, again")
        );
        let message = repo.message("main");
        assert!(
            message.starts_with("Publish workflow alpha v2\n\nA note on this version"),
            "{message}"
        );
    }

    // Moving to a folder moves the file; archiving removes it.
    file_in(&pools, beta, "Ops/Daily").await;
    exec(
        &pools,
        "UPDATE workflows SET status = 'archived' WHERE id = $1",
        alpha,
        None,
    )
    .await;
    assert_eq!(engine.sync_git().await.unwrap(), 2);
    {
        let repo = repo.lock().unwrap();
        let files: Vec<String> = repo.files("main").into_keys().collect();
        assert_eq!(files, ["README.md", "huxley/workflows/Ops-Daily/beta.yaml"]);
    }
    let log = {
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        git_sync::log(&mut tx, org, 10).await.unwrap()
    };
    assert_eq!(log.len(), 3);
    let actions: Vec<&str> = log[0].changes.iter().map(|c| c.action.as_str()).collect();
    assert_eq!(actions, ["moved", "removed"]);

    // A file deleted in the repository comes back with Sync everything.
    {
        let mut repo = repo.lock().unwrap();
        let mut files = repo.files("main");
        files.remove("huxley/workflows/Ops-Daily/beta.yaml");
        let tip = repo.branches["main"].clone();
        let sha = repo.commit(vec![tip], files, "Tidy up");
        repo.branches.insert("main".into(), sha);
    }
    assert_eq!(
        engine.sync_git().await.unwrap(),
        0,
        "nothing changed in Huxley"
    );
    assert!(engine.resync_git(&ctx, org).await.unwrap());
    assert_eq!(engine.sync_git().await.unwrap(), 1);
    assert!(
        repo.lock()
            .unwrap()
            .files("main")
            .contains_key("huxley/workflows/Ops-Daily/beta.yaml")
    );
}

#[tokio::test]
async fn tag_changes_are_committed() {
    let Some(db) = isolated("git_sync_tags").await else {
        return;
    };
    let pools = db.pools.clone();
    let org = ensure_root(&pools).await;
    let engine = engine(&pools);
    let ctx = RequestContext::system(Via::System);
    let repo = repo_with_readme();
    let base = serve(github(repo.clone())).await;
    let alpha = publish(&pools, org, "alpha", "one").await;
    engine
        .save_git_connection(&ctx, org, &github_input(&base))
        .await
        .unwrap();
    assert_eq!(engine.sync_git().await.unwrap(), 1);

    // Tags aren't versioned, but changing them commits the file again.
    let tag = Uuid::now_v7();
    {
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        sqlx::query("INSERT INTO tags (id, name) VALUES ($1, $2)")
            .bind(tag)
            .bind(format!("Nightly {tag}"))
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    exec(
        &pools,
        "INSERT INTO entity_tags (tag_id, entity_type, entity_id, org_id) \
         SELECT $2, 'workflow', id, org_id FROM workflows WHERE id = $1",
        alpha,
        Some(tag),
    )
    .await;
    assert_eq!(engine.sync_git().await.unwrap(), 1);
    {
        let repo = repo.lock().unwrap();
        let text = &repo.files("main")["huxley/workflows/alpha.yaml"];
        let parsed: serde_json::Value = serde_saphyr::from_str(text).unwrap();
        assert_eq!(
            parsed["metadata"]["tags"],
            json!([format!("Nightly {tag}")])
        );
    }
    exec(
        &pools,
        "DELETE FROM entity_tags WHERE entity_id = $1 AND tag_id = $2",
        alpha,
        Some(tag),
    )
    .await;
    assert_eq!(engine.sync_git().await.unwrap(), 1);
    assert_eq!(
        repo.lock().unwrap().files("main")["huxley/workflows/alpha.yaml"],
        file("alpha", "one")
    );
}

#[tokio::test]
async fn pull_request_mode_keeps_one_merge_request_open_on_gitlab() {
    let Some(db) = isolated("git_sync_gitlab").await else {
        return;
    };
    let pools = db.pools.clone();
    let org = ensure_root(&pools).await;
    let engine = engine(&pools);
    let ctx = RequestContext::system(Via::System);
    let repo = repo_with_readme();
    let base = serve(gitlab(repo.clone())).await;

    publish(&pools, org, "alpha", "one").await;
    publish(&pools, org, "beta", "two").await;
    publish(&pools, org, "gamma", "three").await;
    engine
        .save_git_connection(
            &ctx,
            org,
            &ConnectionInput {
                provider: Provider::Gitlab,
                api_url: Some(base),
                repository: "acme/ops/automations".into(),
                branch: "main".into(),
                folder: None,
                mode: SyncMode::PullRequest,
                include_system: false,
                token: Some(TOKEN.into()),
                enabled: true,
            },
        )
        .await
        .unwrap();

    // The first pass: huxley/sync from main, a commit, one merge request.
    assert_eq!(engine.sync_git().await.unwrap(), 3);
    {
        let repo = repo.lock().unwrap();
        assert_eq!(repo.files("main").len(), 1, "main is untouched");
        let files = repo.files("huxley/sync");
        assert_eq!(files.len(), 4);
        assert_eq!(files["workflows/beta.yaml"], file("beta", "two"));
        assert!(!repo.message("huxley/sync").contains("[skip ci]"));
        assert_eq!(repo.changes.len(), 1);
    }
    let c = connection(&engine, org).await;
    assert!(c.change_url.unwrap().ends_with("/merge_requests/1"));

    // More changes go on the same request. The tree is read in pages.
    publish(&pools, org, "alpha", "one, again").await;
    assert_eq!(engine.sync_git().await.unwrap(), 1);
    {
        let repo = repo.lock().unwrap();
        assert_eq!(repo.history("huxley/sync"), 3);
        assert_eq!(repo.changes.len(), 1);
        assert_eq!(
            repo.files("huxley/sync")["workflows/alpha.yaml"],
            file("alpha", "one, again")
        );
    }

    // Once it's merged, the next change starts again from main.
    {
        let mut repo = repo.lock().unwrap();
        let head = repo.branches["huxley/sync"].clone();
        repo.branches.insert("main".into(), head);
        repo.changes[0].2 = false;
    }
    assert_eq!(engine.sync_git().await.unwrap(), 0, "everything is merged");
    publish(&pools, org, "beta", "two, again").await;
    assert_eq!(engine.sync_git().await.unwrap(), 1);
    {
        let repo = repo.lock().unwrap();
        assert_eq!(repo.changes.len(), 2);
        assert!(repo.changes[1].2);
        let main = repo.branches["main"].clone();
        let sync = repo.branches["huxley/sync"].clone();
        assert_eq!(repo.commits[&sync].0, vec![main], "started from main");
    }
    assert!(
        connection(&engine, org)
            .await
            .change_url
            .unwrap()
            .ends_with("/merge_requests/2")
    );
}

#[tokio::test]
async fn a_refused_token_backs_off_and_catches_up() {
    let Some(db) = isolated("git_sync_refused").await else {
        return;
    };
    let pools = db.pools.clone();
    let org = ensure_root(&pools).await;
    let engine = engine(&pools);
    let ctx = RequestContext::system(Via::System);
    let repo = repo_with_readme();
    let base = serve(github(repo.clone())).await;

    publish(&pools, org, "alpha", "one").await;
    let input = github_input(&base);
    engine.save_git_connection(&ctx, org, &input).await.unwrap();
    assert_eq!(engine.sync_git().await.unwrap(), 1);

    // A refused token: the error is shown and logged once, and it backs off.
    engine
        .save_git_connection(
            &ctx,
            org,
            &ConnectionInput {
                token: Some("expired".into()),
                ..input.clone()
            },
        )
        .await
        .unwrap();
    publish(&pools, org, "gamma", "three").await;
    assert_eq!(engine.sync_git().await.unwrap(), 0);
    let c = connection(&engine, org).await;
    assert_eq!(c.failures, 1);
    let error = c.last_error.unwrap();
    assert!(
        error.contains("401") && error.contains("The token was refused"),
        "{error}"
    );
    assert_eq!(engine.sync_git().await.unwrap(), 0, "backing off");
    due(&pools).await;
    engine.sync_git().await.unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let log = git_sync::log(&mut tx, org, 10).await.unwrap();
    assert_eq!(log.iter().filter(|l| l.error.is_some()).count(), 1);
    drop(tx);

    // A good token again: it catches up.
    engine.save_git_connection(&ctx, org, &input).await.unwrap();
    assert_eq!(engine.sync_git().await.unwrap(), 1);
    assert!(
        repo.lock()
            .unwrap()
            .files("main")
            .contains_key("huxley/workflows/gamma.yaml")
    );
    assert_eq!(connection(&engine, org).await.failures, 0);

    // Disconnecting leaves the repository as it is.
    assert!(engine.delete_git_connection(&ctx, org).await.unwrap());
    assert_eq!(repo.lock().unwrap().files("main").len(), 3);
}

/// Runs `sql` with `org` as $1.
async fn run(pools: &huxley_db::testing::TestPools, org: Uuid, sql: &'static str) {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    // Our own id, quoted: nothing from outside the test.
    sqlx::raw_sql(sqlx::AssertSqlSafe(
        sql.replace("$ORG", &format!("'{org}'")),
    ))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// A form, a script in a folder, a snippet, a knowledge template, an
/// integration and a built-in one.
const SEED: &str = "INSERT INTO folders (id, org_id, kind, name) VALUES ('00000000-0000-7000-8000-00000000f001', $ORG, 'script', 'Onboarding');
         INSERT INTO forms (id, org_id, key, name, description, draft_schema, current_version) VALUES
           ('00000000-0000-7000-8000-000000000001', $ORG, 'new-starter', 'New starter', 'Who is joining',
            '{\"type\": \"object\", \"properties\": {\"name\": {\"type\": \"string\"}}}', 1);
         INSERT INTO form_versions (form_id, version, org_id, schema) VALUES
           ('00000000-0000-7000-8000-000000000001', 1, $ORG,
            '{\"type\": \"object\", \"properties\": {\"name\": {\"type\": \"string\"}}}');
         INSERT INTO scripts (id, org_id, key, name, language, current_version, folder_id, draft_source, draft_parameters) VALUES
           ('00000000-0000-7000-8000-000000000002', $ORG, 'make-mailbox', 'Make a mailbox', 'python', 1,
            '00000000-0000-7000-8000-00000000f001', E'print(\"hello\")\\n', '{\"type\": \"object\"}');
         INSERT INTO script_versions (script_id, version, org_id, source, parameters) VALUES
           ('00000000-0000-7000-8000-000000000002', 1, $ORG, E'print(\"hello\")\\n', '{\"type\": \"object\"}');
         INSERT INTO snippets (id, org_id, key, name, format, current_version, draft) VALUES
           ('00000000-0000-7000-8000-000000000003', $ORG, 'welcome', 'Welcome', 'markdown', 1,
            E'# Welcome\\n\\nGlad you''re here.\\n');
         INSERT INTO snippet_versions (snippet_id, version, org_id, content) VALUES
           ('00000000-0000-7000-8000-000000000003', 1, $ORG, E'# Welcome\\n\\nGlad you''re here.\\n');
         INSERT INTO kb_templates (id, org_id, key, name, title, body, tags) VALUES
           ('00000000-0000-7000-8000-000000000004', $ORG, 'runbook', 'Runbook', 'Runbook: ', E'## Steps\\n', '{ops}');
         INSERT INTO integrations (id, org_id, key, name, current_version) VALUES
           ('00000000-0000-7000-8000-000000000005', $ORG, 'psa', 'PSA', 1),
           ('00000000-0000-7000-8000-000000000006', $ORG, 'graph', 'Graph', 1);
         INSERT INTO integration_versions (integration_id, version, org_id, source_format, spec, definition) VALUES
           ('00000000-0000-7000-8000-000000000005', 1, $ORG, 'openapi3', '{\"openapi\": \"3.0.0\", \"info\": {\"title\": \"PSA\"}, \"paths\": {}}', '{}'),
           ('00000000-0000-7000-8000-000000000006', 1, $ORG, 'openapi3', '{\"openapi\": \"3.0.0\", \"info\": {\"title\": \"Graph\"}, \"paths\": {}}', '{}');
         INSERT INTO pack_installs (id, org_id, pack_key, name, version, trust, items) VALUES
           ('00000000-0000-7000-8000-0000000000a1', $ORG, 'huxley/graph', 'Graph', '1.0.0', 'built_in',
            '{\"integrations\": {\"graph\": \"00000000-0000-7000-8000-000000000006\"}}');";

/// A script in another language, an overlay, an archived form and a
/// changed template.
const CHANGES: &str = "UPDATE scripts SET language = 'javascript', current_version = 2 WHERE key = 'make-mailbox';
         INSERT INTO script_versions (script_id, version, org_id, source, parameters) VALUES
           ('00000000-0000-7000-8000-000000000002', 2, $ORG, E'console.log(\"hello\");\\n', '{\"type\": \"object\"}');
         UPDATE integrations SET overlay = '{\"baseUrl\": \"https://psa.example\"}' WHERE key = 'psa';
         UPDATE forms SET archived = true WHERE key = 'new-starter';
         UPDATE kb_templates SET body = E'## Steps\\n\\n## Rollback\\n', version = version + 1 WHERE key = 'runbook';";

#[tokio::test]
async fn every_kind_is_committed_in_its_folder() {
    let Some(db) = isolated("git_sync_kinds").await else {
        return;
    };
    let pools = db.pools.clone();
    let org = ensure_root(&pools).await;
    let engine = engine(&pools);
    let ctx = RequestContext::system(Via::System);
    let repo = repo_with_readme();
    let base = serve(github(repo.clone())).await;

    run(&pools, org, SEED).await;
    engine
        .save_git_connection(&ctx, org, &github_input(&base))
        .await
        .unwrap();
    assert_eq!(engine.sync_git().await.unwrap(), 5);
    {
        let repo = repo.lock().unwrap();
        let files = repo.files("main");
        let paths: Vec<&str> = files.keys().map(String::as_str).collect();
        assert_eq!(
            paths,
            [
                "README.md",
                "huxley/forms/new-starter.yaml",
                "huxley/integrations/psa.yaml",
                "huxley/kb-templates/runbook.yaml",
                "huxley/scripts/Onboarding/make-mailbox.py",
                "huxley/scripts/Onboarding/make-mailbox.yaml",
                "huxley/snippets/welcome.yaml",
            ],
            "the built-in integration is left out"
        );
        assert_eq!(
            files["huxley/scripts/Onboarding/make-mailbox.py"],
            "print(\"hello\")\n"
        );
        assert!(
            files["huxley/scripts/Onboarding/make-mailbox.yaml"].starts_with(
                "apiVersion: usehuxley.io/v1\nkind: Script\nmetadata:\n  key: make-mailbox\n  name: Make a mailbox\n"
            )
        );
        let snippet = &files["huxley/snippets/welcome.yaml"];
        assert!(
            snippet.contains("  content: |\n    # Welcome\n\n    Glad you're here.\n"),
            "{snippet}"
        );
        let form = &files["huxley/forms/new-starter.yaml"];
        assert!(
            form.starts_with(
                "apiVersion: usehuxley.io/v1\nkind: Form\nmetadata:\n  key: new-starter\n  name: New starter\n  description: Who is joining\n"
            ),
            "{form}"
        );
        assert!(files["huxley/integrations/psa.yaml"].starts_with("openapi: \"3.0.0\"\ninfo:\n"));
        assert!(files["huxley/kb-templates/runbook.yaml"].contains("tags:\n- ops\n"));
        let message = repo.message("main");
        assert!(
            message.contains("- Publish script make-mailbox v1"),
            "{message}"
        );
        assert!(
            message.contains("- Update knowledge template runbook"),
            "{message}"
        );
    }

    // A script in another language moves its source; an overlay is a
    // second file; an archived form goes; a changed template is rewritten.
    run(&pools, org, CHANGES).await;
    assert_eq!(engine.sync_git().await.unwrap(), 4);
    let repo = repo.lock().unwrap();
    let files = repo.files("main");
    let paths: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(
        paths,
        [
            "README.md",
            "huxley/integrations/psa.overlay.yaml",
            "huxley/integrations/psa.yaml",
            "huxley/kb-templates/runbook.yaml",
            "huxley/scripts/Onboarding/make-mailbox.js",
            "huxley/scripts/Onboarding/make-mailbox.yaml",
            "huxley/snippets/welcome.yaml",
        ]
    );
    assert_eq!(
        files["huxley/integrations/psa.overlay.yaml"],
        "baseUrl: https://psa.example\n"
    );
    assert!(files["huxley/scripts/Onboarding/make-mailbox.yaml"].contains("language: javascript"));
    assert!(files["huxley/kb-templates/runbook.yaml"].contains("## Rollback"));
    let message = repo.message("main");
    assert!(message.contains("- Remove form new-starter"), "{message}");
    assert!(
        message.contains("- Publish script make-mailbox v2"),
        "{message}"
    );
}

/// A project with two knowledge pages, holding the workflow `alpha`.
const PROJECT: &str = "INSERT INTO engine_projects (id, org_id, key, name, description) VALUES
           ('00000000-0000-7000-8000-0000000000e1', $ORG, 'new-starters', 'New starters', 'Onboarding');
         INSERT INTO engine_project_pages (id, project_id, org_id, slug, title, body, position) VALUES
           ('00000000-0000-7000-8000-0000000000e2', '00000000-0000-7000-8000-0000000000e1', $ORG,
            'overview', 'Overview', E'# New starters\\n', 0),
           ('00000000-0000-7000-8000-0000000000e3', '00000000-0000-7000-8000-0000000000e1', $ORG,
            'conventions', 'Conventions: ours', E'- kebab-case keys\\n', 1);
         UPDATE workflows SET project_id = '00000000-0000-7000-8000-0000000000e1' WHERE key = 'alpha';";

#[tokio::test]
async fn engine_projects_are_committed_with_their_pages() {
    let Some(db) = isolated("git_sync_projects").await else {
        return;
    };
    let pools = db.pools.clone();
    let org = ensure_root(&pools).await;
    let engine = engine(&pools);
    let ctx = RequestContext::system(Via::System);
    let repo = repo_with_readme();
    let base = serve(github(repo.clone())).await;
    publish(&pools, org, "alpha", "one").await;
    run(&pools, org, PROJECT).await;
    engine
        .save_git_connection(&ctx, org, &github_input(&base))
        .await
        .unwrap();
    assert_eq!(engine.sync_git().await.unwrap(), 2);
    {
        let repo = repo.lock().unwrap();
        let files = repo.files("main");
        assert_eq!(
            files["huxley/engine-projects/new-starters/project.yaml"],
            "name: New starters\ndescription: Onboarding\narchived: false\n"
        );
        assert_eq!(
            files["huxley/engine-projects/new-starters/knowledge/01-overview.md"],
            "---\ntitle: Overview\n---\n# New starters\n"
        );
        assert_eq!(
            files["huxley/engine-projects/new-starters/knowledge/02-conventions.md"],
            "---\ntitle: \"Conventions: ours\"\n---\n- kebab-case keys\n"
        );
        let workflow: Value =
            serde_saphyr::from_str(&files["huxley/workflows/alpha.yaml"]).unwrap();
        assert_eq!(workflow["metadata"]["project"], "new-starters");
        assert!(
            repo.message("main")
                .contains("- Update engine project new-starters")
        );
    }

    // Reordered, one page deleted and the other changed: the numbers follow
    // the order, and the deleted page's file goes.
    run(
        &pools,
        org,
        "UPDATE engine_project_pages SET position = 5, body = E'# New starters\\n\\nUpdated.\\n', \
                revision = revision + 1 WHERE slug = 'overview';
         INSERT INTO engine_project_pages (id, project_id, org_id, slug, title, body, position) VALUES
           ('00000000-0000-7000-8000-0000000000e4', '00000000-0000-7000-8000-0000000000e1', $ORG,
            'glossary', 'Glossary', E'HR: people\\n', 2);
         DELETE FROM engine_project_pages WHERE slug = 'conventions';",
    )
    .await;
    assert_eq!(engine.sync_git().await.unwrap(), 1);
    {
        let repo = repo.lock().unwrap();
        let files = repo.files("main");
        let pages: Vec<&str> = files
            .keys()
            .filter(|p| p.contains("/knowledge/"))
            .map(String::as_str)
            .collect();
        assert_eq!(
            pages,
            [
                "huxley/engine-projects/new-starters/knowledge/01-glossary.md",
                "huxley/engine-projects/new-starters/knowledge/02-overview.md",
            ]
        );
        assert!(
            files["huxley/engine-projects/new-starters/knowledge/02-overview.md"]
                .ends_with("Updated.\n")
        );
    }

    // Taking the workflow out of the project commits it again, without it.
    run(
        &pools,
        org,
        "UPDATE workflows SET project_id = NULL WHERE key = 'alpha';",
    )
    .await;
    assert_eq!(engine.sync_git().await.unwrap(), 1);
    assert_eq!(
        repo.lock().unwrap().files("main")["huxley/workflows/alpha.yaml"],
        file("alpha", "one")
    );

    // Deleting the project removes its files.
    run(
        &pools,
        org,
        "DELETE FROM engine_projects WHERE key = 'new-starters';",
    )
    .await;
    assert_eq!(engine.sync_git().await.unwrap(), 1);
    let repo = repo.lock().unwrap();
    assert!(
        !repo
            .files("main")
            .keys()
            .any(|p| p.contains("engine-projects/")),
        "{:?}",
        repo.files("main").keys()
    );
}

/// A report in a folder and the report block it includes.
const REPORTS: &str = "INSERT INTO folders (id, org_id, kind, name) VALUES ('00000000-0000-7000-8000-00000000f0b1', $ORG, 'report', 'Clients');
         INSERT INTO reports (id, org_id, key, name, description, draft, current_version, folder_id) VALUES
           ('00000000-0000-7000-8000-0000000000b1', $ORG, 'monthly', 'Monthly', 'For clients',
            '{\"blocks\": [{\"type\": \"block\", \"key\": \"letterhead\"}]}', 1, '00000000-0000-7000-8000-00000000f0b1');
         INSERT INTO report_versions (report_id, version, org_id, spec) VALUES
           ('00000000-0000-7000-8000-0000000000b1', 1, $ORG,
            '{\"page\": {\"size\": \"a4\", \"orientation\": \"portrait\"}, \"blocks\": [{\"type\": \"block\", \"key\": \"letterhead\"}]}');
         INSERT INTO report_blocks (id, org_id, key, name, draft, current_version) VALUES
           ('00000000-0000-7000-8000-0000000000b2', $ORG, 'letterhead', 'Letterhead',
            '{\"blocks\": [{\"type\": \"text\", \"text\": \"Acme\"}]}', 1);
         INSERT INTO report_block_versions (block_id, version, org_id, spec) VALUES
           ('00000000-0000-7000-8000-0000000000b2', 1, $ORG, '{\"blocks\": [{\"type\": \"text\", \"text\": \"Acme\"}]}');";

#[tokio::test]
async fn reports_and_report_blocks_are_committed() {
    let Some(db) = isolated("git_sync_reports").await else {
        return;
    };
    let pools = db.pools.clone();
    let org = ensure_root(&pools).await;
    let engine = engine(&pools);
    let ctx = RequestContext::system(Via::System);
    let repo = repo_with_readme();
    let base = serve(github(repo.clone())).await;
    run(&pools, org, REPORTS).await;
    engine
        .save_git_connection(&ctx, org, &github_input(&base))
        .await
        .unwrap();
    assert_eq!(engine.sync_git().await.unwrap(), 2);
    let repo = repo.lock().unwrap();
    let files = repo.files("main");
    let report = &files["huxley/reports/Clients/monthly.yaml"];
    assert!(
        report.starts_with(
            "apiVersion: usehuxley.io/v1\nkind: Report\nmetadata:\n  key: monthly\n  name: Monthly\n  description: For clients\n"
        ),
        "{report}"
    );
    assert!(
        report.contains("  page:\n") && report.contains("key: letterhead"),
        "{report}"
    );
    let block = &files["huxley/report-blocks/letterhead.yaml"];
    assert!(block.contains("kind: ReportBlock"), "{block}");
}

/// A widget, and shared and personal dashboards that place it (ADR-134).
const DASHBOARDS: &str = "INSERT INTO widgets (id, org_id, key, name, draft, current_version) VALUES
           ('00000000-0000-7000-8000-0000000000c1', $ORG, 'open-tickets', 'Open tickets',
            '{\"query\": {\"source\": \"tickets\", \"measures\": [{\"fn\": \"count\"}]}, \"visual\": {\"type\": \"number\"}}', 1);
         INSERT INTO widget_versions (widget_id, version, org_id, spec) VALUES
           ('00000000-0000-7000-8000-0000000000c1', 1, $ORG,
            '{\"query\": {\"source\": \"tickets\", \"measures\": [{\"fn\": \"count\"}]}, \"visual\": {\"type\": \"number\"}}');
         INSERT INTO dashboards (id, org_id, key, name, description, draft, current_version) VALUES
           ('00000000-0000-7000-8000-0000000000c2', $ORG, 'ops', 'Ops', 'The desk',
            '{\"range\": \"last_7_days\", \"cells\": []}', 1);
         INSERT INTO dashboard_versions (dashboard_id, version, org_id, spec) VALUES
           ('00000000-0000-7000-8000-0000000000c2', 1, $ORG,
            '{\"range\": \"last_7_days\", \"cells\": [{\"id\": \"a\", \"x\": 0, \"y\": 0, \"w\": 3, \"h\": 2, \"widget\": \"open-tickets\"}]}');
         INSERT INTO users (id, email, display_name) VALUES ('00000000-0000-7000-8000-0000000000c9', 'dash@example.com', 'Dash');
         INSERT INTO dashboards (id, org_id, owner_user_id, key, name, draft, current_version) VALUES
           ('00000000-0000-7000-8000-0000000000c3', $ORG, '00000000-0000-7000-8000-0000000000c9', 'mine', 'Mine',
            '{\"cells\": []}', 1);
         INSERT INTO dashboard_versions (dashboard_id, version, org_id, spec) VALUES
           ('00000000-0000-7000-8000-0000000000c3', 1, $ORG, '{\"cells\": []}');";

#[tokio::test]
async fn widgets_and_shared_dashboards_are_committed() {
    let Some(db) = isolated("git_sync_dashboards").await else {
        return;
    };
    let pools = db.pools.clone();
    let org = ensure_root(&pools).await;
    let engine = engine(&pools);
    let ctx = RequestContext::system(Via::System);
    let repo = repo_with_readme();
    let base = serve(github(repo.clone())).await;
    run(&pools, org, DASHBOARDS).await;
    engine
        .save_git_connection(&ctx, org, &github_input(&base))
        .await
        .unwrap();
    assert_eq!(engine.sync_git().await.unwrap(), 2, "not the personal one");
    let repo = repo.lock().unwrap();
    let files = repo.files("main");
    let dashboard = &files["huxley/dashboards/ops.yaml"];
    assert!(
        dashboard.starts_with(
            "apiVersion: usehuxley.io/v1\nkind: Dashboard\nmetadata:\n  key: ops\n  name: Ops\n  description: The desk\n"
        ),
        "{dashboard}"
    );
    assert!(
        dashboard.contains("range: last_7_days") && dashboard.contains("widget: open-tickets"),
        "{dashboard}"
    );
    let widget = &files["huxley/widgets/open-tickets.yaml"];
    assert!(widget.contains("kind: Widget"), "{widget}");
}
