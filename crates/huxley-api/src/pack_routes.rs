//! `/api/v1/packs` (ADR-028): upload a pack, review what it would add to
//! an organization, install or upgrade it, and list what's installed.
//!
//! Installing needs `pack:install` *and* the permissions for what the pack
//! adds (managing integrations, forms, scripts, datasets; writing
//! workflows), so a
//! pack never lets anyone do more than they could by hand.

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};

use crate::pack_connections::{BindError, InstallConnections};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_packs::{Pack, PackError};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::packs::{ExportRequest, InstallError, Items, Review};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list_installed))
        .route("/uploads", post(upload))
        .route("/export", post(export))
        .route("/builtin", get(list_builtin))
        .route("/builtin/{owner}/{name}", post(review_builtin))
        .route("/uploads/{id}", get(review))
        .route("/uploads/{id}/install", post(install))
        .route("/registry", get(browse_registries))
        .route("/registry/review", post(review_from_registry))
        .route("/history", get(list_history))
        .route("/history/{id}/review", post(review_from_history))
        .route("/connections", get(list_connections).put(set_connection))
        .route("/module-packs/{module}", get(module_packs))
        .route(
            "/module-packs/{module}/{owner}/{name}",
            post(install_module_pack),
        )
        .layer(DefaultBodyLimit::max(huxley_packs::MAX_BYTES + 1024))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn pack_err(e: PackError) -> ApiError {
    match e {
        PackError::TooLarge => ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "pack-too-large",
            "The pack is too large",
        )
        .with_detail(e.to_string()),
        other => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid-pack",
            "That isn't a valid pack",
        )
        .with_detail(other.to_string()),
    }
}

fn install_err(e: InstallError) -> ApiError {
    match e {
        InstallError::Conflict { .. } | InstallError::ArchivedProject(_) => {
            ApiError::conflict(e.to_string())
        }
        InstallError::Content(message) => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid-pack",
            "The pack's contents aren't valid",
        )
        .with_detail(message),
        InstallError::Db(e) => ApiError::internal(&e),
    }
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct OrgQuery {
    pub org_id: Uuid,
}

/// The permissions needed to install `pack`.
fn needed(pack: &Pack) -> Vec<&'static str> {
    let c = &pack.manifest.contents;
    let mut out = vec![permissions::PACK_INSTALL];
    if !c.integrations.is_empty() {
        out.push(permissions::INTEGRATION_MANAGE);
    }
    if !c.forms.is_empty() {
        out.push(permissions::FORM_MANAGE);
    }
    if !c.scripts.is_empty() {
        out.push(permissions::SCRIPT_MANAGE);
    }
    if !c.snippets.is_empty() {
        out.push(permissions::SNIPPET_MANAGE);
    }
    if !c.datasets.is_empty() {
        out.push(permissions::DATASET_MANAGE);
    }
    if pack.manifest.project.is_some() {
        out.push(permissions::ENGINE_PROJECT_MANAGE);
    }
    if !c.workflows.is_empty() || !c.templates.is_empty() {
        out.push(permissions::WORKFLOW_WRITE);
    }
    out
}

/// The caller's upload, read and checked. Uploads belong to whoever made
/// them: anyone else gets a 404.
async fn load(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<Pack> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let bytes: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT bytes FROM pack_uploads WHERE id = $1 AND uploaded_by = $2 \
           AND created_at > now() - interval '1 day'",
    )
    .bind(id)
    .bind(authed.user.ctx.actor.id())
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Pack::read(&bytes.ok_or_else(ApiError::not_found)?).map_err(pack_err)
}

async fn review_for(state: &AppState, id: Uuid, pack: &Pack, org_id: Uuid) -> ApiResult<Review> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let review = crate::packs::review(
        &mut tx,
        state.engine.expr(),
        id,
        pack,
        org_id,
        &state.trusted_pack_keys,
    )
    .await
    .map_err(install_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(review)
}

/// Uploads a `.hxpack` (the request body) and returns what installing it in
/// `orgId` would do. Nothing is installed yet.
#[utoipa::path(post, path = "/api/v1/packs/uploads", operation_id = "upload_pack", tag = "packs",
    params(OrgQuery), request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 201, body = Review),
              (status = 413, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn upload(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<Review>)> {
    authed
        .require_at(&state, permissions::PACK_INSTALL, query.org_id)
        .await?;
    let pack = Pack::read(&body).map_err(pack_err)?;
    let id = store_upload(&state, &authed, &body).await?;
    let review = review_for(&state, id, &pack, query.org_id).await?;
    Ok((StatusCode::CREATED, Json(review)))
}

/// Keeps an uploaded pack for its uploader to review and install.
async fn store_upload(state: &AppState, authed: &Authed, body: &[u8]) -> ApiResult<Uuid> {
    let id = huxley_core::new_id();
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    // Old uploads are only for reviewing: clear them out as we go.
    sqlx::query("DELETE FROM pack_uploads WHERE created_at < now() - interval '1 day'")
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    sqlx::query("INSERT INTO pack_uploads (id, uploaded_by, bytes) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(authed.user.ctx.actor.id())
        .bind(body)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(id)
}

/// What installing an uploaded pack in `orgId` would do.
#[utoipa::path(get, path = "/api/v1/packs/uploads/{id}", operation_id = "review_pack", tag = "packs",
    params(("id" = Uuid, Path), OrgQuery),
    responses((status = 200, body = Review), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(query): Query<OrgQuery>,
) -> ApiResult<Json<Review>> {
    authed
        .require_at(&state, permissions::PACK_INSTALL, query.org_id)
        .await?;
    let pack = load(&state, &authed, id).await?;
    Ok(Json(review_for(&state, id, &pack, query.org_id).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstallRequest {
    pub org_id: Uuid,
    /// The version you reviewed: installing fails if the upload isn't it.
    pub version: String,
    /// On an upgrade, integrations (by key) whose overlay to replace with
    /// the pack's. The rest keep the overlay they have.
    #[serde(default)]
    pub replace_overlays: Vec<String>,
    /// Items (`kind/key`) with unpublished changes to replace with the
    /// pack's version; the rest keep their draft and aren't upgraded.
    #[serde(default)]
    pub replace_drafts: Vec<String>,
    /// Forms and snippets (`kind/key`) whose name, description and (a form)
    /// where it's offered take the pack's; the rest keep theirs.
    #[serde(default)]
    pub replace_settings: Vec<String>,
    /// Items (`kind/key`) this version no longer has, to archive; the rest
    /// stay as they are.
    #[serde(default)]
    pub archive_removed: Vec<String>,
    /// The connection to bind each of the pack's connections to, by alias.
    /// The rest get the one the review suggested.
    #[serde(default)]
    #[schema(value_type = std::collections::HashMap<String, Uuid>)]
    pub connections: std::collections::BTreeMap<String, Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub key: String,
    pub version: String,
    /// What was created or updated, by kind then key.
    #[schema(value_type = std::collections::HashMap<String, std::collections::HashMap<String, Uuid>>)]
    pub items: Items,
}

/// Installs (or upgrades) an uploaded pack in an organization. Workflows
/// arrive as drafts, to review and publish.
#[utoipa::path(post, path = "/api/v1/packs/uploads/{id}/install", operation_id = "install_pack", tag = "packs",
    params(("id" = Uuid, Path)), request_body = InstallRequest,
    responses((status = 201, body = Installed),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn install(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<InstallRequest>,
) -> ApiResult<(StatusCode, Json<Installed>)> {
    authed
        .require_at(&state, permissions::PACK_INSTALL, body.org_id)
        .await?;
    let pack = load(&state, &authed, id).await?;
    for permission in needed(&pack) {
        authed.require_at(&state, permission, body.org_id).await?;
    }
    if pack.manifest.version != body.version {
        return Err(ApiError::conflict(format!(
            "this upload is version {}, not {}",
            pack.manifest.version, body.version
        )));
    }
    let trust = pack.trust(&state.trusted_pack_keys);
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let items = crate::packs::install(
        &mut tx,
        &authed.user.ctx,
        state.engine.expr(),
        &pack,
        body.org_id,
        &trust,
        &crate::packs::InstallChoices {
            replace_overlays: body.replace_overlays.iter().cloned().collect(),
            replace_drafts: body.replace_drafts.iter().cloned().collect(),
            replace_settings: body.replace_settings.iter().cloned().collect(),
            archive_removed: body.archive_removed.iter().cloned().collect(),
            connections: body.connections.clone(),
            triggers_on: false,
        },
    )
    .await
    .map_err(install_err)?;
    // Kept, to roll back to later: this version (the five most recent).
    sqlx::query(
        "INSERT INTO pack_install_history (id, org_id, pack_key, version, bytes, installed_by) \
         SELECT $1, $2, $3, $4, bytes, $5 FROM pack_uploads WHERE id = $6 \
         ON CONFLICT (org_id, pack_key, version) DO UPDATE \
             SET bytes = EXCLUDED.bytes, installed_by = EXCLUDED.installed_by, installed_at = now()",
    )
    .bind(huxley_core::new_id())
    .bind(body.org_id)
    .bind(&pack.manifest.key)
    .bind(&pack.manifest.version)
    .bind(authed.user.ctx.actor.id())
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    sqlx::query(
        "DELETE FROM pack_install_history WHERE org_id = $1 AND pack_key = $2 AND id NOT IN ( \
           SELECT id FROM pack_install_history WHERE org_id = $1 AND pack_key = $2 \
            ORDER BY installed_at DESC LIMIT 5)",
    )
    .bind(body.org_id)
    .bind(&pack.manifest.key)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    sqlx::query("DELETE FROM pack_uploads WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((
        StatusCode::CREATED,
        Json(Installed {
            key: pack.manifest.key.clone(),
            version: pack.manifest.version.clone(),
            items,
        }),
    ))
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPack {
    pub key: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    /// `trusted`, `unknown_signer` or `unsigned`, when installed.
    pub trust: String,
    #[serde(with = "time::serde::rfc3339")]
    pub installed_at: time::OffsetDateTime,
}

/// The packs installed in an organization.
#[utoipa::path(get, path = "/api/v1/packs", operation_id = "list_installed_packs", tag = "packs",
    params(OrgQuery), responses((status = 200, body = Vec<InstalledPack>)))]
pub async fn list_installed(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
) -> ApiResult<Json<Vec<InstalledPack>>> {
    authed
        .require_at(&state, permissions::INTEGRATION_READ, query.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let rows: Vec<InstalledPack> = sqlx::query_as(
        "SELECT pack_key AS key, name, version, publisher, trust, installed_at \
           FROM pack_installs WHERE org_id = $1 ORDER BY name",
    )
    .bind(query.org_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(rows))
}

/// Builds an unsigned pack of an organization's integrations, workflows
/// (their drafts), forms, scripts, snippets, knowledge templates and
/// datasets (their definitions, not their rows). Sign it with
/// `huxley pack sign`.
/// Connections and secrets are never included.
#[utoipa::path(post, path = "/api/v1/packs/export", operation_id = "export_pack", tag = "packs",
    request_body = ExportRequest,
    responses((status = 200, content_type = "application/octet-stream", body = Vec<u8>),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn export(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<ExportRequest>,
) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse as _;
    let mut needed = vec![permissions::PACK_INSTALL];
    if !body.integrations.is_empty() {
        needed.push(permissions::INTEGRATION_READ);
    }
    if !body.workflows.is_empty() {
        needed.push(permissions::WORKFLOW_READ);
    }
    if !body.forms.is_empty() {
        needed.push(permissions::FORM_MANAGE);
    }
    if !body.scripts.is_empty() {
        needed.push(permissions::SCRIPT_READ);
    }
    if !body.snippets.is_empty() {
        needed.push(permissions::SNIPPET_READ);
    }
    if !body.kb_templates.is_empty() {
        needed.push(permissions::KB_WRITE);
    }
    if !body.datasets.is_empty() {
        needed.push(permissions::DATASET_READ);
    }
    if body.project_id.is_some() {
        needed.push(permissions::ENGINE_PROJECT_READ);
    }
    for permission in needed {
        authed.require_at(&state, permission, body.org_id).await?;
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let bytes = crate::packs::export(&mut tx, state.engine.expr(), &body)
        .await
        .map_err(install_err)?;
    tx.commit().await.map_err(db_err)?;
    let file = format!("{}-{}.hxpack", body.key.replace('/', "-"), body.version);
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "application/octet-stream".to_owned(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{file}\""),
            ),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuiltInPack {
    pub key: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub contents: huxley_packs::Contents,
}

/// The packs that ship with Huxley.
#[utoipa::path(get, path = "/api/v1/packs/builtin", operation_id = "list_builtin_packs", tag = "packs",
    responses((status = 200, body = Vec<BuiltInPack>)))]
pub async fn list_builtin(_authed: Authed) -> Json<Vec<BuiltInPack>> {
    Json(
        huxley_packs::builtin::list()
            .into_iter()
            .map(|p| BuiltInPack {
                key: p.manifest.key,
                name: p.manifest.name,
                version: p.manifest.version,
                description: p.manifest.description,
                contents: p.manifest.contents,
            })
            .collect(),
    )
}

/// Starts installing a built-in pack: like uploading it, returns the
/// review for `orgId`.
#[utoipa::path(post, path = "/api/v1/packs/builtin/{owner}/{name}", operation_id = "review_builtin_pack", tag = "packs",
    params(("owner" = String, Path), ("name" = String, Path), OrgQuery),
    responses((status = 201, body = Review), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn review_builtin(
    State(state): State<AppState>,
    authed: Authed,
    Path((owner, name)): Path<(String, String)>,
    Query(query): Query<OrgQuery>,
) -> ApiResult<(StatusCode, Json<Review>)> {
    authed
        .require_at(&state, permissions::PACK_INSTALL, query.org_id)
        .await?;
    let bytes =
        huxley_packs::builtin::bytes(&format!("{owner}/{name}")).ok_or_else(ApiError::not_found)?;
    let pack = Pack::read(bytes).map_err(pack_err)?;
    let id = store_upload(&state, &authed, bytes).await?;
    let review = review_for(&state, id, &pack, query.org_id).await?;
    Ok((StatusCode::CREATED, Json(review)))
}

/// A pack in a registry, with what the organization has installed.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegistryPack {
    pub key: String,
    pub name: String,
    pub description: String,
    pub publisher: String,
    /// Newest first.
    pub versions: Vec<huxley_packs::registry::IndexedVersion>,
    /// The version installed in the organization, if any.
    pub installed: Option<String>,
    /// The newest version is signed by a key this instance trusts.
    pub trusted: bool,
}

/// A registry and its packs, or why it couldn't be read.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegistryListing {
    /// Its position in `packs.registries` (for reviewing from it).
    pub registry: usize,
    pub name: String,
    pub url: String,
    /// The registry has a key: its index's signature was checked.
    pub signed: bool,
    pub error: Option<String>,
    pub packs: Vec<RegistryPack>,
}

/// The packs in the configured registries (`packs.registries`), with what
/// `orgId` has installed.
#[utoipa::path(get, path = "/api/v1/packs/registry", operation_id = "browse_pack_registries", tag = "packs",
    params(OrgQuery), responses((status = 200, body = Vec<RegistryListing>)))]
pub async fn browse_registries(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
) -> ApiResult<Json<Vec<RegistryListing>>> {
    authed
        .require_at(&state, permissions::PACK_INSTALL, query.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let installed: std::collections::HashMap<String, String> =
        sqlx::query_as::<_, (String, String)>(
            "SELECT pack_key, version FROM pack_installs WHERE org_id = $1",
        )
        .bind(query.org_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?
        .into_iter()
        .collect();
    tx.commit().await.map_err(db_err)?;
    let registries = &state.pack_registries;
    let mut out = Vec::new();
    for (n, config) in registries.configs.iter().enumerate() {
        let signed = config.key.as_deref().is_some_and(|k| !k.trim().is_empty());
        match registries.index(n).await {
            Ok(index) => out.push(RegistryListing {
                registry: n,
                name: index.name.clone(),
                url: config.url.clone(),
                signed,
                error: None,
                packs: index
                    .packs
                    .iter()
                    .map(|p| RegistryPack {
                        key: p.key.clone(),
                        name: p.name.clone(),
                        description: p.description.clone(),
                        publisher: p.publisher.clone(),
                        trusted: p.versions[0]
                            .signed_by
                            .as_deref()
                            .is_some_and(|k| state.trusted_pack_keys.iter().any(|t| t.trim() == k)),
                        installed: installed.get(&p.key).cloned(),
                        versions: p.versions.clone(),
                    })
                    .collect(),
            }),
            Err(error) => out.push(RegistryListing {
                registry: n,
                name: config.url.clone(),
                url: config.url.clone(),
                signed,
                error: Some(error),
                packs: Vec::new(),
            }),
        }
    }
    Ok(Json(out))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegistryReviewRequest {
    pub registry: usize,
    pub key: String,
    pub version: String,
}

/// Downloads a pack from a registry, checks it against the index, and
/// returns what installing it in `orgId` would do, as an upload does.
#[utoipa::path(post, path = "/api/v1/packs/registry/review", operation_id = "review_registry_pack", tag = "packs",
    params(OrgQuery), request_body = RegistryReviewRequest,
    responses((status = 201, body = Review),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 502, body = ApiError, content_type = "application/problem+json")))]
pub async fn review_from_registry(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
    Json(body): Json<RegistryReviewRequest>,
) -> ApiResult<(StatusCode, Json<Review>)> {
    authed
        .require_at(&state, permissions::PACK_INSTALL, query.org_id)
        .await?;
    let registries = &state.pack_registries;
    let unavailable = |e: String| {
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "registry",
            "Pack registry unavailable",
        )
        .with_detail(e)
    };
    let index = registries.index(body.registry).await.map_err(unavailable)?;
    let (_, version) = crate::pack_registry::find(&index, &body.key, &body.version)
        .ok_or_else(ApiError::not_found)?;
    let bytes = registries
        .download(body.registry, version)
        .await
        .map_err(unavailable)?;
    let pack = Pack::read(&bytes).map_err(pack_err)?;
    // The index and the pack must agree on what it is.
    if pack.manifest.key != body.key || pack.manifest.version != body.version {
        return Err(unavailable(format!(
            "the download is {} {}, not {} {}",
            pack.manifest.key, pack.manifest.version, body.key, body.version
        )));
    }
    let id = store_upload(&state, &authed, &bytes).await?;
    let review = review_for(&state, id, &pack, query.org_id).await?;
    Ok((StatusCode::CREATED, Json(review)))
}

/// A version of a pack installed here before, kept to roll back to.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PackHistoryEntry {
    pub id: Uuid,
    pub key: String,
    pub version: String,
    #[serde(with = "time::serde::rfc3339")]
    pub installed_at: time::OffsetDateTime,
}

/// The versions of packs installed in an organization that are kept (the
/// five most recent of each), newest first.
#[utoipa::path(get, path = "/api/v1/packs/history", operation_id = "list_pack_history", tag = "packs",
    params(OrgQuery), responses((status = 200, body = Vec<PackHistoryEntry>)))]
pub async fn list_history(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
) -> ApiResult<Json<Vec<PackHistoryEntry>>> {
    authed
        .require_at(&state, permissions::PACK_INSTALL, query.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let rows: Vec<PackHistoryEntry> = sqlx::query_as(
        "SELECT id, pack_key AS key, version, installed_at FROM pack_install_history \
          WHERE org_id = $1 ORDER BY pack_key, installed_at DESC",
    )
    .bind(query.org_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(rows))
}

/// Reviews a version installed here before, to roll back to it: it's read
/// and checked again, and installing it is an install like any other (the
/// review says it's older than what's installed).
#[utoipa::path(post, path = "/api/v1/packs/history/{id}/review", operation_id = "review_pack_from_history", tag = "packs",
    params(("id" = Uuid, Path), OrgQuery),
    responses((status = 201, body = Review), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn review_from_history(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(query): Query<OrgQuery>,
) -> ApiResult<(StatusCode, Json<Review>)> {
    authed
        .require_at(&state, permissions::PACK_INSTALL, query.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let bytes: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT bytes FROM pack_install_history WHERE id = $1 AND org_id = $2")
            .bind(id)
            .bind(query.org_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let bytes = bytes.ok_or_else(ApiError::not_found)?;
    let pack = Pack::read(&bytes).map_err(pack_err)?;
    let upload = store_upload(&state, &authed, &bytes).await?;
    let review = review_for(&state, upload, &pack, query.org_id).await?;
    Ok((StatusCode::CREATED, Json(review)))
}

/// The connections the packs installed in `orgId` need, and which
/// connection each uses.
#[utoipa::path(get, path = "/api/v1/packs/connections", operation_id = "list_pack_connections", tag = "packs",
    params(OrgQuery), responses((status = 200, body = Vec<InstallConnections>)))]
pub async fn list_connections(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
) -> ApiResult<Json<Vec<InstallConnections>>> {
    authed
        .require_at(&state, permissions::INTEGRATION_READ, query.org_id)
        .await?;
    authed
        .require_at(&state, permissions::CONNECTION_READ, query.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let list = crate::pack_connections::list(&mut tx, query.org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetPackConnection {
    pub org_id: Uuid,
    pub pack_key: String,
    /// The connection's alias in the pack.
    pub alias: String,
    /// The connection to use; null to choose none (runs then use the only
    /// usable connection, if there's exactly one).
    pub connection_id: Option<Uuid>,
}

/// Chooses which connection an installed pack uses for one of the
/// connections it needs.
#[utoipa::path(put, path = "/api/v1/packs/connections", operation_id = "set_pack_connection", tag = "packs",
    request_body = SetPackConnection,
    responses((status = 204),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_connection(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SetPackConnection>,
) -> ApiResult<StatusCode> {
    authed
        .require_at(&state, permissions::PACK_INSTALL, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    crate::pack_connections::set(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        &body.pack_key,
        &body.alias,
        body.connection_id,
    )
    .await
    .map_err(|e| match e {
        BindError::NotFound => ApiError::not_found(),
        BindError::Unusable(_) => {
            ApiError::validation().with_field_error("connectionId", e.to_string())
        }
        BindError::Db(e) => ApiError::internal(&e),
    })?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModulePacks {
    pub packs: Vec<crate::required_packs::RequiredPack>,
    /// Whether the caller may install them (at the top organization).
    pub can_install: bool,
}

/// The permissions that let someone use `module` (any one of them, and so
/// see whether its required packs are set up), for each module with
/// required packs.
fn module_permissions(module: &str) -> Option<&'static [&'static str]> {
    Some(match module {
        "billing" => &[permissions::BILLING_READ],
        "expenses" => &[permissions::EXPENSE_WRITE],
        "sales" | "storefront" => &[permissions::SALES_READ],
        "servicedesk" => &[permissions::TICKET_READ],
        "secret_links" => &[permissions::SECRET_LINK_CREATE],
        "signing" => &[permissions::SIGN_READ],
        // sc-363: the packs sc-333 moved code into.
        "inventory" => &[permissions::INVENTORY_READ, permissions::PROCUREMENT_READ],
        "workforce" => &[
            permissions::WORKFORCE_READ,
            permissions::TIMESHEET_SUBMIT,
            permissions::TIMESHEET_APPROVE,
        ],
        "development" => &[permissions::DEV_READ],
        "cmdb" => &[permissions::ASSET_READ, permissions::AGENT_READ],
        "marketing" => &[permissions::MARKETING_READ],
        "cx" => &[permissions::CRM_READ],
        // sc-374: agreement renewals, project budget alerts, knowledge reviews.
        "contracts" => &[permissions::AGREEMENT_READ],
        "projects" => &[permissions::PROJECT_READ],
        "knowledge" => &[permissions::KB_READ],
        // sc-333: compliance requests.
        "grc" => &[permissions::GRC_READ],
        _ => return None,
    })
}

/// Whether the built-in packs a module relies on (its required packs, such
/// as invoice review for `billing`) are installed and working.
#[utoipa::path(get, path = "/api/v1/packs/module-packs/{module}", operation_id = "list_module_packs", tag = "packs",
    params(("module" = String, Path)),
    responses((status = 200, body = ModulePacks), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn module_packs(
    State(state): State<AppState>,
    authed: Authed,
    Path(module): Path<String>,
) -> ApiResult<Json<ModulePacks>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let root: Uuid = sqlx::query_scalar("SELECT id FROM organizations WHERE parent_id IS NULL")
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let permissions = module_permissions(&module).ok_or_else(ApiError::not_found)?;
    // Anyone who can use the module somewhere may see whether it's set up.
    let mut allowed = false;
    for permission in permissions {
        match authed
            .permission_scope(&state, permission, Some(module.as_str()))
            .await?
        {
            OrgScope::Orgs(orgs) if orgs.is_empty() => {}
            _ => {
                allowed = true;
                break;
            }
        }
    }
    if !allowed {
        return Err(ApiError::forbidden());
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    // A module that's off relies on nothing yet (sc-363: Clients shows
    // Client health's, whether or not client experience is on).
    let on = huxley_modules::is_active(&mut tx, &module)
        .await
        .map_err(db_err)?;
    let packs = if on {
        crate::required_packs::status(&mut tx, &module)
            .await
            .map_err(db_err)?
    } else {
        Vec::new()
    };
    tx.commit().await.map_err(db_err)?;
    let can_install = authed
        .require_at(&state, permissions::PACK_INSTALL, root)
        .await
        .is_ok()
        && authed
            .require_at(&state, permissions::WORKFLOW_WRITE, root)
            .await
            .is_ok();
    Ok(Json(ModulePacks { packs, can_install }))
}

/// Installs (or reinstalls) a built-in pack a module relies on at the top
/// organization, with its triggers on, so it works straight away.
#[utoipa::path(post, path = "/api/v1/packs/module-packs/{module}/{owner}/{name}", operation_id = "install_module_pack", tag = "packs",
    params(("module" = String, Path), ("owner" = String, Path), ("name" = String, Path)),
    responses((status = 200, body = ModulePacks),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn install_module_pack(
    State(state): State<AppState>,
    authed: Authed,
    Path((module, owner, name)): Path<(String, String, String)>,
) -> ApiResult<Json<ModulePacks>> {
    let key = format!("{owner}/{name}");
    if !crate::required_packs::PACKS
        .iter()
        .any(|(m, k)| *m == module && *k == key)
    {
        return Err(ApiError::not_found());
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let root: Uuid = sqlx::query_scalar("SELECT id FROM organizations WHERE parent_id IS NULL")
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
    authed
        .require_at(&state, permissions::PACK_INSTALL, root)
        .await?;
    authed
        .require_at(&state, permissions::WORKFLOW_WRITE, root)
        .await?;
    crate::required_packs::install_at_root(&mut tx, &authed.user.ctx, state.engine.expr(), &key)
        .await
        .map_err(install_err)?;
    let packs = crate::required_packs::status(&mut tx, &module)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(ModulePacks {
        packs,
        can_install: true,
    }))
}

#[cfg(test)]
mod tests {
    /// Every module with required packs can say whether they're set up
    /// (sc-374), so its pages can show the "isn't set up" banner.
    #[test]
    fn every_module_with_required_packs_has_permissions() {
        for (module, key) in crate::required_packs::PACKS {
            assert!(
                super::module_permissions(module).is_some(),
                "{module} (for {key}) isn't in module_permissions"
            );
        }
    }
}
