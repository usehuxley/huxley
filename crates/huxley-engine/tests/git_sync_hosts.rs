//! Git sync (ADR-116) against small in-memory Gitea (Forgejo), Bitbucket
//! Cloud and Azure DevOps APIs. Each host runs the same story: published
//! workflows are committed, a new version and an archive change and
//! remove files, and in pull request mode one request stays open and a
//! new one starts from the branch once it's merged.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::git_sync::{self, ConnectionInput, Provider, SyncMode, blob_sha};
use huxley_engine::{EgressConfig, Engine, EngineConfig};
use serde_json::{Value, json};
use uuid::Uuid;

const TOKEN: &str = "good-token";

/// A commit: its parent, its files by path, and its message.
type Snapshot = (Option<String>, BTreeMap<String, String>, String);

/// A repository: commits, branches, and pull requests (head, base, open).
#[derive(Default)]
struct Repo {
    commits: HashMap<String, Snapshot>,
    branches: HashMap<String, String>,
    changes: Vec<(String, String, bool)>,
    next: u64,
}

type Shared = Arc<Mutex<Repo>>;

impl Repo {
    fn commit(
        &mut self,
        parent: Option<String>,
        files: BTreeMap<String, String>,
        message: &str,
    ) -> String {
        self.next += 1;
        let sha = format!("{:040x}", self.next);
        self.commits
            .insert(sha.clone(), (parent, files, message.to_owned()));
        sha
    }

    fn files(&self, branch: &str) -> BTreeMap<String, String> {
        self.commits[&self.branches[branch]].1.clone()
    }

    fn message(&self, branch: &str) -> String {
        self.commits[&self.branches[branch]].2.clone()
    }

    /// Commits `files` on `branch`, which must be at `parent` if given.
    fn advance(
        &mut self,
        branch: &str,
        parent: Option<&str>,
        files: BTreeMap<String, String>,
        message: &str,
    ) -> Result<String, String> {
        let tip = self.branches.get(branch).cloned().ok_or("no such branch")?;
        if parent.is_some_and(|p| p != tip) {
            return Err("the branch has moved".into());
        }
        let sha = self.commit(Some(tip), files, message);
        self.branches.insert(branch.to_owned(), sha.clone());
        Ok(sha)
    }

    fn open(&self, head: &str, base: &str) -> Option<usize> {
        self.changes
            .iter()
            .position(|(h, b, open)| *open && h == head && b == base)
    }
}

fn repo_with_readme() -> Shared {
    let mut repo = Repo::default();
    let first = repo.commit(
        None,
        [("README.md".to_owned(), "# Automations\n".to_owned())].into(),
        "Initial commit",
    );
    repo.branches.insert("main".into(), first);
    Arc::new(Mutex::new(repo))
}

/// Lets through requests whose Authorization is `expected`.
async fn authorized(
    State(expected): State<String>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Response {
    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some(expected.as_str()) {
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

fn refused(message: impl Into<String>) -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({ "message": message.into() })),
    )
        .into_response()
}

/// The files under `prefix`.
fn under(files: &BTreeMap<String, String>, prefix: &str) -> Vec<(String, String)> {
    files
        .iter()
        .filter(|(p, _)| p.starts_with(prefix))
        .map(|(p, c)| (p.clone(), c.clone()))
        .collect()
}

// ---- Gitea and Forgejo ----

type Rest = Path<(String, String, String)>;

async fn gt_repo() -> Json<Value> {
    Json(json!({ "full_name": "acme/automations" }))
}

async fn gt_branch(State(repo): State<Shared>, Path((_, _, branch)): Rest) -> Response {
    match repo.lock().unwrap().branches.get(&branch) {
        Some(sha) => Json(json!({ "name": branch, "commit": { "id": sha } })).into_response(),
        None => not_found(),
    }
}

async fn gt_delete_branch(State(repo): State<Shared>, Path((_, _, branch)): Rest) -> StatusCode {
    match repo.lock().unwrap().branches.remove(&branch) {
        Some(_) => StatusCode::NO_CONTENT,
        None => StatusCode::NOT_FOUND,
    }
}

async fn gt_new_branch(State(repo): State<Shared>, Json(body): Json<Value>) -> Response {
    let mut repo = repo.lock().unwrap();
    let name = body["new_branch_name"].as_str().unwrap().to_owned();
    if repo.branches.contains_key(&name) {
        return refused("branch exists");
    }
    repo.branches
        .insert(name, body["old_ref_name"].as_str().unwrap().to_owned());
    StatusCode::CREATED.into_response()
}

/// Two entries a page, to exercise paging.
async fn gt_tree(
    State(repo): State<Shared>,
    Path((_, _, sha)): Rest,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let repo = repo.lock().unwrap();
    let Some((_, files, _)) = repo.commits.get(&sha) else {
        return not_found();
    };
    let page: usize = q["page"].parse().unwrap();
    let all: Vec<Value> = files
        .iter()
        .map(|(p, c)| json!({ "path": p, "type": "blob", "sha": blob_sha(c) }))
        .collect();
    let tree: Vec<Value> = all.iter().skip((page - 1) * 2).take(2).cloned().collect();
    // Two a page, whatever was asked: the client pages by total_count.
    Json(json!({ "tree": tree, "total_count": all.len(), "page": page })).into_response()
}

async fn gt_contents(State(repo): State<Shared>, Json(body): Json<Value>) -> Response {
    let mut repo = repo.lock().unwrap();
    let branch = body["branch"].as_str().unwrap().to_owned();
    let mut files = repo.files(&branch);
    for f in body["files"].as_array().unwrap() {
        let path = f["path"].as_str().unwrap().to_owned();
        let current = files.get(&path).map(|c| blob_sha(c));
        match f["operation"].as_str().unwrap() {
            "create" if current.is_none() => {}
            "update" | "delete" if current.as_deref() == f["sha"].as_str() => {}
            op => return refused(format!("{op} {path}: sha doesn't match")),
        }
        if f["operation"] == "delete" {
            files.remove(&path);
        } else {
            let content = base64::engine::general_purpose::STANDARD
                .decode(f["content"].as_str().unwrap())
                .unwrap();
            files.insert(path, String::from_utf8(content).unwrap());
        }
    }
    let sha = repo
        .advance(&branch, None, files, body["message"].as_str().unwrap())
        .unwrap();
    (StatusCode::CREATED, Json(json!({ "commit": { "sha": sha, "html_url": format!("https://git.example/acme/automations/commit/{sha}") } }))).into_response()
}

async fn gt_pulls(State(repo): State<Shared>) -> Json<Value> {
    let repo = repo.lock().unwrap();
    Json(json!(repo
        .changes
        .iter()
        .enumerate()
        .filter(|(_, c)| c.2)
        .map(|(i, (h, b, _))| json!({ "html_url": format!("https://git.example/acme/automations/pulls/{}", i + 1), "head": { "ref": h }, "base": { "ref": b } }))
        .collect::<Vec<_>>()))
}

async fn gt_new_pull(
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
        Json(json!({ "html_url": format!("https://git.example/acme/automations/pulls/{n}") })),
    )
}

fn gitea(repo: Shared) -> Router {
    let base = "/api/v1/repos/{o}/{r}";
    Router::new()
        .route(base, get(gt_repo))
        .route(&format!("{base}/branches"), post(gt_new_branch))
        .route(
            &format!("{base}/branches/{{*branch}}"),
            get(gt_branch).delete(gt_delete_branch),
        )
        .route(&format!("{base}/git/trees/{{sha}}"), get(gt_tree))
        .route(&format!("{base}/contents"), post(gt_contents))
        .route(&format!("{base}/pulls"), get(gt_pulls).post(gt_new_pull))
        .layer(middleware::from_fn_with_state(
            format!("token {TOKEN}"),
            authorized,
        ))
        .with_state(repo)
}

// ---- Bitbucket Cloud ----

async fn bb_branch(State(repo): State<Shared>, Path((_, _, branch)): Rest) -> Response {
    match repo.lock().unwrap().branches.get(&branch) {
        Some(sha) => Json(json!({ "name": branch, "target": { "hash": sha } })).into_response(),
        None => not_found(),
    }
}

async fn bb_new_branch(State(repo): State<Shared>, Json(body): Json<Value>) -> Response {
    let mut repo = repo.lock().unwrap();
    let name = body["name"].as_str().unwrap().to_owned();
    if repo.branches.contains_key(&name) {
        return refused("branch exists");
    }
    repo.branches
        .insert(name, body["target"]["hash"].as_str().unwrap().to_owned());
    StatusCode::CREATED.into_response()
}

/// A folder's files (a path ending in `/`, two a page) or a file's text.
async fn bb_src(
    State(repo): State<Shared>,
    Path((w, r, commit, path)): Path<(String, String, String, String)>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let repo = repo.lock().unwrap();
    let Some((_, files, _)) = repo.commits.get(&commit) else {
        return not_found();
    };
    if !path.is_empty() && !path.ends_with('/') {
        return match files.get(&path) {
            Some(text) => text.clone().into_response(),
            None => not_found(),
        };
    }
    let found = under(files, &path);
    if found.is_empty() && !path.is_empty() {
        return not_found();
    }
    let page: usize = q.get("page").map_or(1, |p| p.parse().unwrap());
    let values: Vec<Value> = found
        .iter()
        .skip((page - 1) * 2)
        .take(2)
        .map(|(p, _)| json!({ "type": "commit_file", "path": p }))
        .collect();
    let mut body = json!({ "values": values });
    if page * 2 < found.len() {
        let host = headers["host"].to_str().unwrap();
        body["next"] = json!(format!(
            "http://{host}/2.0/repositories/{w}/{r}/src/{commit}/{path}?page={}",
            page + 1
        ));
    }
    Json(body).into_response()
}

async fn bb_src_top(
    state: State<Shared>,
    Path((w, r, commit)): Path<(String, String, String)>,
    q: Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    bb_src(state, Path((w, r, commit, String::new())), q, headers).await
}

async fn bb_commit(State(repo): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    assert_eq!(headers["content-type"], "application/x-www-form-urlencoded");
    let form = reqwest::Url::parse(&format!(
        "form:x?{}",
        String::from_utf8(body.to_vec()).unwrap()
    ))
    .unwrap();
    let pairs: Vec<(String, String)> = form.query_pairs().into_owned().collect();
    let field = |k: &str| {
        pairs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.clone())
            .unwrap()
    };
    let mut repo = repo.lock().unwrap();
    let branch = field("branch");
    let mut files = repo.files(&branch);
    for (name, value) in &pairs {
        match name.as_str() {
            "message" | "branch" | "parents" => {}
            "files" => {
                files.remove(value);
            }
            path => {
                files.insert(path.to_owned(), value.clone());
            }
        }
    }
    match repo.advance(&branch, Some(&field("parents")), files, &field("message")) {
        Ok(sha) => (
            StatusCode::CREATED,
            [(
                "location",
                format!("https://api.bitbucket.org/2.0/repositories/acme/automations/commit/{sha}"),
            )],
        )
            .into_response(),
        Err(e) => refused(e),
    }
}

async fn bb_pulls(
    State(repo): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    assert_eq!(q["state"], "OPEN");
    let repo = repo.lock().unwrap();
    let names: Vec<&str> = q["q"].split('"').skip(1).step_by(2).collect();
    let values: Vec<Value> = repo
        .open(names[0], names[1])
        .map(|i| json!({ "links": { "html": { "href": format!("https://bitbucket.org/acme/automations/pull-requests/{}", i + 1) } } }))
        .into_iter()
        .collect();
    Json(json!({ "values": values }))
}

async fn bb_new_pull(
    State(repo): State<Shared>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut repo = repo.lock().unwrap();
    repo.changes.push((
        body["source"]["branch"]["name"]
            .as_str()
            .unwrap()
            .to_owned(),
        body["destination"]["branch"]["name"]
            .as_str()
            .unwrap()
            .to_owned(),
        true,
    ));
    let n = repo.changes.len();
    (
        StatusCode::CREATED,
        Json(
            json!({ "links": { "html": { "href": format!("https://bitbucket.org/acme/automations/pull-requests/{n}") } } }),
        ),
    )
}

fn bitbucket(repo: Shared) -> Router {
    let base = "/2.0/repositories/{w}/{r}";
    Router::new()
        .route(base, get(gt_repo))
        .route(&format!("{base}/refs/branches"), post(bb_new_branch))
        .route(
            &format!("{base}/refs/branches/{{branch}}"),
            get(bb_branch).delete(gt_delete_branch),
        )
        .route(&format!("{base}/src"), post(bb_commit))
        .route(&format!("{base}/src/{{commit}}/"), get(bb_src_top))
        .route(&format!("{base}/src/{{commit}}/{{*path}}"), get(bb_src))
        .route(
            &format!("{base}/pullrequests"),
            get(bb_pulls).post(bb_new_pull),
        )
        .layer(middleware::from_fn_with_state(
            format!("Bearer {TOKEN}"),
            authorized,
        ))
        .with_state(repo)
}

// ---- Azure DevOps ----

type AzPath = Path<(String, String, String)>;

async fn az_refs(
    State(repo): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    assert_eq!(q["api-version"], "7.1");
    let repo = repo.lock().unwrap();
    let prefix = format!("refs/{}", q["filter"]);
    let value: Vec<Value> = repo
        .branches
        .iter()
        .map(|(b, sha)| (format!("refs/heads/{b}"), sha))
        .filter(|(name, _)| name.starts_with(&prefix))
        .map(|(name, sha)| json!({ "name": name, "objectId": sha }))
        .collect();
    Json(json!({ "value": value }))
}

async fn az_update_refs(State(repo): State<Shared>, Json(body): Json<Value>) -> Json<Value> {
    let mut repo = repo.lock().unwrap();
    let update = &body[0];
    let branch = update["name"]
        .as_str()
        .unwrap()
        .trim_start_matches("refs/heads/")
        .to_owned();
    let current = repo
        .branches
        .get(&branch)
        .cloned()
        .unwrap_or_else(|| "0".repeat(40));
    if current != update["oldObjectId"].as_str().unwrap() {
        return Json(
            json!({ "value": [{ "success": false, "updateStatus": "staleOldObjectId" }] }),
        );
    }
    repo.branches
        .insert(branch, update["newObjectId"].as_str().unwrap().to_owned());
    Json(json!({ "value": [{ "success": true, "updateStatus": "succeeded" }] }))
}

async fn az_items(
    State(repo): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let repo = repo.lock().unwrap();
    assert_eq!(q["recursionLevel"], "Full");
    let Some((_, files, _)) = repo.commits.get(&q["versionDescriptor.version"]) else {
        return not_found();
    };
    let scope = q["scopePath"].trim_start_matches('/');
    let prefix = if scope.is_empty() {
        String::new()
    } else {
        format!("{scope}/")
    };
    let found = under(files, &prefix);
    if found.is_empty() && !scope.is_empty() {
        return not_found();
    }
    let value: Vec<Value> = found
        .iter()
        .map(|(p, c)| json!({ "path": format!("/{p}"), "gitObjectType": "blob", "objectId": blob_sha(c) }))
        .collect();
    Json(json!({ "value": value })).into_response()
}

async fn az_push(
    State(repo): State<Shared>,
    Path((org, project, _)): AzPath,
    Json(body): Json<Value>,
) -> Response {
    assert_eq!((org.as_str(), project.as_str()), ("acme", "Ops Team"));
    let mut repo = repo.lock().unwrap();
    let update = &body["refUpdates"][0];
    let branch = update["name"]
        .as_str()
        .unwrap()
        .trim_start_matches("refs/heads/")
        .to_owned();
    let mut files = repo.files(&branch);
    let commit = &body["commits"][0];
    for change in commit["changes"].as_array().unwrap() {
        let path = change["item"]["path"]
            .as_str()
            .unwrap()
            .trim_start_matches('/')
            .to_owned();
        let exists = files.contains_key(&path);
        match (change["changeType"].as_str().unwrap(), exists) {
            ("add", false) | ("edit", true) => {
                assert_eq!(change["newContent"]["contentType"], "rawtext");
                files.insert(
                    path,
                    change["newContent"]["content"].as_str().unwrap().to_owned(),
                );
            }
            ("delete", true) => {
                files.remove(&path);
            }
            (kind, _) => return refused(format!("{kind} {path}")),
        }
    }
    match repo.advance(
        &branch,
        update["oldObjectId"].as_str(),
        files,
        commit["comment"].as_str().unwrap(),
    ) {
        Ok(sha) => (
            StatusCode::CREATED,
            Json(json!({ "commits": [{ "commitId": sha }] })),
        )
            .into_response(),
        Err(e) => refused(e),
    }
}

async fn az_pulls(
    State(repo): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    assert_eq!(q["searchCriteria.status"], "active");
    let repo = repo.lock().unwrap();
    let head = q["searchCriteria.sourceRefName"].trim_start_matches("refs/heads/");
    let base = q["searchCriteria.targetRefName"].trim_start_matches("refs/heads/");
    let value: Vec<Value> = repo
        .open(head, base)
        .map(|i| json!({ "pullRequestId": i + 1 }))
        .into_iter()
        .collect();
    Json(json!({ "value": value }))
}

async fn az_new_pull(
    State(repo): State<Shared>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut repo = repo.lock().unwrap();
    repo.changes.push((
        body["sourceRefName"]
            .as_str()
            .unwrap()
            .trim_start_matches("refs/heads/")
            .to_owned(),
        body["targetRefName"]
            .as_str()
            .unwrap()
            .trim_start_matches("refs/heads/")
            .to_owned(),
        true,
    ));
    let n = repo.changes.len();
    (StatusCode::CREATED, Json(json!({ "pullRequestId": n })))
}

fn azure(repo: Shared) -> Router {
    let base = "/{org}/{project}/_apis/git/repositories/{repo}";
    let basic = base64::engine::general_purpose::STANDARD.encode(format!(":{TOKEN}"));
    Router::new()
        .route(&format!("{base}/refs"), get(az_refs).post(az_update_refs))
        .route(&format!("{base}/items"), get(az_items))
        .route(&format!("{base}/pushes"), post(az_push))
        .route(
            &format!("{base}/pullrequests"),
            get(az_pulls).post(az_new_pull),
        )
        .layer(middleware::from_fn_with_state(
            format!("Basic {basic}"),
            authorized,
        ))
        .with_state(repo)
}

// ---- the story ----

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://localhost:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

fn engine(pools: &TestPools) -> Engine {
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

/// Publishes `key` (creating it the first time) with `message`.
async fn publish(pools: &TestPools, org: Uuid, key: &str, message: &str) -> Uuid {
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
    huxley_workflows::publish(&mut tx, &ctx, &expr, id, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    id
}

async fn archive(pools: &TestPools, id: Uuid) {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE workflows SET status = 'archived' WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn connection(engine: &Engine, org: Uuid) -> git_sync::GitConnection {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await.unwrap();
    git_sync::get(&mut tx, org).await.unwrap().unwrap()
}

fn file(key: &str, message: &str) -> String {
    huxley_hwf::yaml::to_file(&document(key, message)).unwrap()
}

/// Merges the open pull request; the next change starts again from main,
/// in a new request.
async fn after_merge(pools: &TestPools, org: Uuid, engine: &Engine, repo: &Shared) {
    {
        let mut repo = repo.lock().unwrap();
        let head = repo.branches[git_sync::SYNC_BRANCH].clone();
        repo.branches.insert("main".into(), head);
        repo.changes[0].2 = false;
    }
    publish(pools, org, "gamma", "three").await;
    assert_eq!(
        engine.sync_git().await.unwrap(),
        1,
        "{:?}",
        connection(engine, org).await.last_error
    );
    let repo = repo.lock().unwrap();
    assert_eq!(repo.changes.len(), 2);
    let main = repo.branches["main"].clone();
    let sync = repo.branches[git_sync::SYNC_BRANCH].clone();
    assert_eq!(
        repo.commits[&sync].0.as_ref(),
        Some(&main),
        "started from main"
    );
    assert!(
        repo.files(git_sync::SYNC_BRANCH)
            .contains_key("huxley/workflows/gamma.yaml")
    );
}

/// The same story on any host: `app` serves `repo` for `provider`.
async fn story(
    name: &str,
    provider: Provider,
    mode: SyncMode,
    repository: &str,
    token: &str,
    app: fn(Shared) -> Router,
) {
    let Some(db) = isolated(name).await else {
        return;
    };
    let pools = db.pools.clone();
    let org = ensure_root(&pools).await;
    let engine = engine(&pools);
    let ctx = RequestContext::system(Via::System);
    let repo = repo_with_readme();
    let base = serve(app(repo.clone())).await;
    let branch = match mode {
        SyncMode::Direct => "main",
        SyncMode::PullRequest => git_sync::SYNC_BRANCH,
    };

    publish(&pools, org, "alpha", "one").await;
    let beta = publish(&pools, org, "beta", "two").await;
    let input = ConnectionInput {
        provider,
        api_url: Some(base),
        repository: repository.into(),
        branch: "main".into(),
        folder: Some("huxley".into()),
        mode,
        include_system: false,
        token: Some(token.into()),
        enabled: true,
    };
    engine.save_git_connection(&ctx, org, &input).await.unwrap();
    let checked = engine.test_git_connection(org).await.unwrap().unwrap();
    assert!(
        checked
            .as_ref()
            .is_ok_and(|m| m.starts_with("Connected. main is at ")),
        "{checked:?}"
    );

    // Both, in one commit; the README stays.
    assert_eq!(
        engine.sync_git().await.unwrap(),
        2,
        "{:?}",
        connection(&engine, org).await.last_error
    );
    {
        let repo = repo.lock().unwrap();
        let files = repo.files(branch);
        assert_eq!(files["README.md"], "# Automations\n");
        assert_eq!(files["huxley/workflows/alpha.yaml"], file("alpha", "one"));
        assert_eq!(files["huxley/workflows/beta.yaml"], file("beta", "two"));
        assert!(repo.message(branch).starts_with("Sync 2 items from Huxley"));
        assert_eq!(
            repo.message(branch).ends_with("[skip ci]"),
            mode == SyncMode::Direct
        );
        if mode == SyncMode::PullRequest {
            assert_eq!(repo.files("main").len(), 1, "main is untouched");
            assert_eq!(repo.changes.len(), 1);
        }
    }
    let c = connection(&engine, org).await;
    assert!(c.last_commit_url.is_some_and(|u| u.contains("/commit")));
    assert_eq!(c.change_url.is_some(), mode == SyncMode::PullRequest);
    assert_eq!(engine.sync_git().await.unwrap(), 0, "nothing new");

    // A new version, and an archived workflow's file goes.
    publish(&pools, org, "alpha", "one, again").await;
    archive(&pools, beta).await;
    assert_eq!(
        engine.sync_git().await.unwrap(),
        2,
        "{:?}",
        connection(&engine, org).await.last_error
    );
    {
        let repo = repo.lock().unwrap();
        let files = repo.files(branch);
        assert_eq!(
            files["huxley/workflows/alpha.yaml"],
            file("alpha", "one, again")
        );
        assert!(!files.contains_key("huxley/workflows/beta.yaml"));
        if mode == SyncMode::PullRequest {
            assert_eq!(repo.changes.len(), 1, "the same pull request");
        }
    }
    if mode == SyncMode::Direct {
        return;
    }

    after_merge(&pools, org, &engine, &repo).await;
}

#[tokio::test]
async fn gitea_direct() {
    story(
        "git_hosts_gitea",
        Provider::Gitea,
        SyncMode::Direct,
        "acme/automations",
        TOKEN,
        gitea,
    )
    .await;
}

#[tokio::test]
async fn forgejo_pull_requests() {
    story(
        "git_hosts_forgejo",
        Provider::Forgejo,
        SyncMode::PullRequest,
        "acme/automations",
        TOKEN,
        gitea,
    )
    .await;
}

#[tokio::test]
async fn bitbucket_direct() {
    story(
        "git_hosts_bb_direct",
        Provider::Bitbucket,
        SyncMode::Direct,
        "acme/automations",
        TOKEN,
        bitbucket,
    )
    .await;
}

#[tokio::test]
async fn bitbucket_pull_requests() {
    story(
        "git_hosts_bb_pr",
        Provider::Bitbucket,
        SyncMode::PullRequest,
        "acme/automations",
        TOKEN,
        bitbucket,
    )
    .await;
}

#[tokio::test]
async fn azure_devops_direct() {
    story(
        "git_hosts_az_direct",
        Provider::AzureDevops,
        SyncMode::Direct,
        "acme/Ops Team/automations",
        TOKEN,
        azure,
    )
    .await;
}

#[tokio::test]
async fn azure_devops_pull_requests() {
    story(
        "git_hosts_az_pr",
        Provider::AzureDevops,
        SyncMode::PullRequest,
        "acme/Ops Team/automations",
        TOKEN,
        azure,
    )
    .await;
}
