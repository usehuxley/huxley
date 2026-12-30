//! `/api/v1/setup`: first-run setup (ADR-119). The wizard's own steps are
//! here: the account step (the owner's name and a new password), exact
//! module choices, and finishing. The company name, email (ADR-121) and
//! packs use their ordinary APIs. Everything but reading the state is for root owners, and
//! only until setup is complete.

use axum::extract::State;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use http::StatusCode;
use huxley_auth::AuthError;
use huxley_db::{OrgScope, begin_scoped};
use huxley_orgs::setup::{self, SetupState};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth_routes::map_auth_error;
use crate::authz::{Authed, map_org};
use crate::session::CurrentUser;
use crate::{ApiError, ApiResult, AppState};

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/setup", get(status))
        .route("/setup/account", post(account))
        .route("/setup/modules", put(modules))
        .route("/setup/complete", post(complete))
}

/// Setup's state, for the signed-in user.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    #[serde(flatten)]
    pub state: SetupState,
    /// Setup isn't complete and this user is the one to do it (a root
    /// owner): the app takes them to the wizard.
    pub required: bool,
}

async fn load_state(state: &AppState) -> ApiResult<SetupState> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let setup = setup::state(&mut tx).await.map_err(map_org)?;
    tx.commit().await.map_err(db_err)?;
    Ok(setup)
}

/// A root owner, while setup is still open.
pub(crate) async fn owner_during_setup(state: &AppState, authed: &Authed) -> ApiResult<SetupState> {
    if !authed.principal.is_owner() {
        return Err(ApiError::forbidden());
    }
    let setup = load_state(state).await?;
    if setup.is_complete() {
        return Err(ApiError::conflict(
            "Setup is already complete. Change these under Settings.",
        ));
    }
    Ok(setup)
}

/// Where first-run setup is.
#[utoipa::path(get, path = "/api/v1/setup", operation_id = "get_setup", tag = "setup",
    responses((status = 200, body = SetupStatus)))]
pub async fn status(State(state): State<AppState>, authed: Authed) -> ApiResult<Json<SetupStatus>> {
    let setup = load_state(&state).await?;
    Ok(Json(SetupStatus {
        required: !setup.is_complete() && authed.principal.is_owner(),
        state: setup,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupAccountRequest {
    pub display_name: String,
    /// The password the owner was given.
    #[schema(format = Password)]
    pub current_password: String,
    #[schema(format = Password)]
    pub new_password: String,
}

/// The account step: sets the owner's name and replaces the password they
/// were given. Signs out their other sessions.
#[utoipa::path(post, path = "/api/v1/setup/account", operation_id = "setup_account", tag = "setup",
    request_body = SetupAccountRequest,
    responses((status = 204, description = "Name set and password changed"),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn account(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<SetupAccountRequest>,
) -> ApiResult<StatusCode> {
    let session_id = user.auth.session_id;
    let authed = Authed::load(user, &state).await?;
    owner_during_setup(&state, &authed).await?;
    if body.display_name.trim().is_empty() {
        return Err(ApiError::validation().with_field_error("/displayName", "Give your name."));
    }
    if body.new_password == body.current_password {
        return Err(ApiError::validation().with_field_error(
            "/newPassword",
            "Choose a new password, not the one you were given.",
        ));
    }
    let ctx = &authed.user.ctx;
    let user_id = authed.user.auth.user.id;
    state
        .auth
        .change_password(
            ctx,
            user_id,
            session_id,
            &body.current_password,
            &body.new_password,
        )
        .await
        .map_err(|e| match e {
            AuthError::WrongCurrentPassword => ApiError::validation()
                .with_field_error("/currentPassword", "The current password is incorrect."),
            other => map_auth_error(other),
        })?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_auth::update_user(&mut tx, ctx, user_id, Some(&body.display_name), None)
        .await
        .map_err(map_auth_error)?;
    setup::account_done(&mut tx, ctx, user_id)
        .await
        .map_err(map_org)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupModulesRequest {
    /// The modules to have on. Modules they require are turned on too, and
    /// every other module is turned off.
    pub enabled: Vec<String>,
}

/// Sets exactly which feature modules are on.
#[utoipa::path(put, path = "/api/v1/setup/modules", operation_id = "setup_modules", tag = "setup",
    request_body = SetupModulesRequest,
    responses((status = 200, body = Vec<huxley_modules::ModuleState>),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn modules(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SetupModulesRequest>,
) -> ApiResult<Json<Vec<huxley_modules::ModuleState>>> {
    owner_during_setup(&state, &authed).await?;
    let ctx = &authed.user.ctx;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_modules::set_exactly(&mut tx, ctx, &body.enabled)
        .await
        .map_err(crate::module_routes::map_set)?;
    let modules = huxley_modules::states(&mut tx).await.map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    // Modules rely on built-in packs: installed now (sc-197, sc-333).
    crate::required_packs::ensure(&state.db).await;
    Ok(Json(modules))
}

/// Finishes setup. Needs the account step done and email set up first.
#[utoipa::path(post, path = "/api/v1/setup/complete", operation_id = "complete_setup", tag = "setup",
    responses((status = 200, body = SetupStatus),
              (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn complete(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<SetupStatus>> {
    let setup = owner_during_setup(&state, &authed).await?;
    if setup.account_done_at.is_none() {
        return Err(ApiError::conflict(
            "Set your name and a new password first.",
        ));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    if !huxley_auth::system_email::configured(&mut tx)
        .await
        .map_err(map_auth_error)?
    {
        return Err(ApiError::conflict(
            "Set up email first: Huxley needs it for password resets, invitations and notifications.",
        ));
    }
    setup::complete(&mut tx, &authed.user.ctx, Some(authed.user.auth.user.id))
        .await
        .map_err(map_org)?;
    let setup = setup::state(&mut tx).await.map_err(map_org)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(SetupStatus {
        state: setup,
        required: false,
    }))
}
