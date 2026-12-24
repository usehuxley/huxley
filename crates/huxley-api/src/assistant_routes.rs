//! `/api/v1/assistant` (design doc §10.3): your conversations with the
//! built-in assistant. It uses the organization's AI provider and acts with
//! your own permissions; tools that change something wait for your say.
//! Needs `ai:use` at the organization.

use std::convert::Infallible;
use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use huxley_authz::permissions;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::assistant::{self, Conversation, ConversationSummary, Decisions, Progress};
use crate::authz::Authed;
use crate::mcp::{Caller, Internal};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/conversations", get(list).post(start))
        .route("/availability", get(availability))
        .route("/conversations/{id}", get(detail).delete(remove))
        .route("/conversations/{id}/messages", post(message))
        .route("/conversations/{id}/decisions", post(decide))
}

fn user(authed: &Authed) -> Uuid {
    authed.user.auth.user.id
}

/// Its organization, after checking the caller may still use it there.
async fn allowed(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<Conversation> {
    let conversation = assistant::view(state, user(authed), id).await?;
    authed
        .require_at(state, permissions::AI_USE, conversation.org_id)
        .await?;
    // A conversation shows what its tools found: it stays readable only
    // while the user still has the access it drew on.
    let now = current_access(state, authed).await?;
    let before = still_there(state, assistant::access(state, id).await?).await?;
    if !now.covers(&before) {
        return Err(locked());
    }
    assistant::record_access(state, id, &now.union(&before)).await?;
    Ok(conversation)
}

/// What a conversation drew on, less organizations since deleted and
/// permissions that no longer exist (their data is gone with them).
async fn still_there(
    state: &AppState,
    mut access: assistant::Access,
) -> ApiResult<assistant::Access> {
    access.permissions.retain(|p| permissions::is_known(p));
    if !access.orgs.is_empty() {
        let ids: Vec<Uuid> = access.orgs.iter().copied().collect();
        let mut tx = huxley_db::begin_scoped(&state.db, &huxley_db::OrgScope::System)
            .await
            .map_err(|e| ApiError::internal(&e))?;
        let found: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM organizations WHERE id = ANY($1)")
                .bind(&ids)
                .fetch_all(&mut *tx)
                .await
                .map_err(|e| ApiError::internal(&e))?;
        tx.commit().await.map_err(|e| ApiError::internal(&e))?;
        access.orgs.retain(|o| found.contains(o));
    }
    Ok(access)
}

/// The permissions and organizations the caller holds now.
async fn current_access(state: &AppState, authed: &Authed) -> ApiResult<assistant::Access> {
    let orgs = match authed.scope(state).await? {
        huxley_db::OrgScope::System => std::collections::BTreeSet::default(),
        huxley_db::OrgScope::Orgs(orgs) => orgs.into_iter().collect(),
    };
    Ok(assistant::Access {
        permissions: authed
            .principal
            .granted_anywhere()
            .into_iter()
            .map(str::to_owned)
            .collect(),
        orgs,
    })
}

fn locked() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "conversation-locked",
        "This conversation used access you no longer have",
    )
    .with_detail("Delete it, or start a new one.")
}

/// What to do before answering.
enum Work {
    Say(String),
    Decide(Decisions),
}

/// Whether the client asked for the answer as a stream of events.
fn wants_stream(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/event-stream"))
}

/// Does `work`, lets the assistant answer, and returns the conversation;
/// or, when the client asks for `text/event-stream`, streams the answer
/// as it's written ([`Progress`] events, `done` last). A streamed answer
/// runs to the end and is saved even if the client goes away.
/// The request the assistant's tool calls are made on behalf of.
struct Origin {
    internal: axum::Router,
    headers: HeaderMap,
    peer: Option<ConnectInfo<SocketAddr>>,
}

impl Origin {
    fn new(
        internal: axum::Router,
        headers: HeaderMap,
        peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    ) -> Self {
        Self {
            internal,
            headers,
            peer: peer.map(|Extension(p)| p),
        }
    }
}

async fn answer(
    state: AppState,
    origin: Origin,
    authed: &Authed,
    id: Uuid,
    work: Work,
    status: StatusCode,
) -> ApiResult<Response> {
    let Origin {
        internal,
        headers,
        peer,
    } = origin;
    let workflows = crate::mcp::workflow_tools(&state, authed).await;
    let user_id = user(authed);
    if !wants_stream(&headers) {
        let caller = Caller::new(&internal, &headers, peer);
        match &work {
            Work::Say(text) => {
                assistant::say(&state, &caller, &workflows, user_id, id, text, &None).await?;
            }
            Work::Decide(decisions) => {
                assistant::decide(&state, &caller, &workflows, user_id, id, decisions, &None)
                    .await?;
            }
        }
        let conversation = assistant::view(&state, user_id, id).await?;
        return Ok((status, Json(conversation)).into_response());
    }
    let (sink, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let caller = Caller::new(&internal, &headers, peer);
        let progress = Some(sink.clone());
        let result = match &work {
            Work::Say(text) => {
                assistant::say(&state, &caller, &workflows, user_id, id, text, &progress).await
            }
            Work::Decide(decisions) => {
                assistant::decide(
                    &state, &caller, &workflows, user_id, id, decisions, &progress,
                )
                .await
            }
        };
        let last = match result {
            Ok(()) => match assistant::view(&state, user_id, id).await {
                Ok(conversation) => Progress::Done {
                    conversation: Box::new(conversation),
                },
                Err(problem) => Progress::Failed {
                    problem: Box::new(problem),
                },
            },
            Err(problem) => Progress::Failed {
                problem: Box::new(problem),
            },
        };
        let _ = sink.send(last);
    });
    // Ends after `done` or `failed`.
    let stream = futures_util::stream::unfold((rx, false), |(mut rx, finished)| async move {
        if finished {
            return None;
        }
        let progress = rx.recv().await?;
        let last = matches!(progress, Progress::Done { .. } | Progress::Failed { .. });
        let value = serde_json::to_value(&progress).unwrap_or_default();
        let kind = value["type"].as_str().unwrap_or("progress").to_owned();
        let event = Event::default().event(kind).json_data(&value).ok()?;
        Some((Ok::<_, Infallible>(event), (rx, last)))
    });
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response())
}

const MAX_TEXT: usize = 20_000;

fn check_text(text: &str) -> ApiResult<&str> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_TEXT {
        return Err(
            ApiError::validation().with_field_error("text", format!("1 to {MAX_TEXT} characters"))
        );
    }
    Ok(text)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct ListQuery {
    /// Only conversations about this kind of thing (`ticket`, `client` or
    /// `engine_project`), with `contextId`.
    #[serde(default)]
    pub context_kind: Option<String>,
    /// Only conversations about this ticket, client or engine project.
    #[serde(default)]
    pub context_id: Option<Uuid>,
}

/// Your conversations, newest first. With `contextKind` and `contextId`,
/// only those opened from that ticket, client or engine project.
#[utoipa::path(get, path = "/api/v1/assistant/conversations", operation_id = "list_assistant_conversations", tag = "assistant",
    params(ListQuery),
    responses((status = 200, body = Vec<ConversationSummary>), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn list(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<Vec<ConversationSummary>>> {
    let about = match (&query.context_kind, query.context_id) {
        (None, None) => None,
        (Some(kind), Some(id)) => Some((kind.as_str(), id)),
        _ => {
            return Err(ApiError::validation()
                .with_field_error("contextKind", "give contextKind and contextId together"));
        }
    };
    let now = current_access(&state, &authed).await?;
    let mut list = assistant::list(&state, user(&authed), about).await?;
    for c in &mut list {
        let before: assistant::Access = c
            .access
            .take()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        c.locked = !now.covers(&still_there(&state, before).await?);
    }
    Ok(Json(list))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartConversation {
    /// The organization it works in (whose AI provider it uses).
    pub org_id: Uuid,
    pub text: String,
    /// What it's about, when opened from a ticket or a client.
    #[serde(default)]
    pub context: Option<ContextRef>,
}

/// A ticket, client or engine project a conversation is about.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContextRef {
    /// `ticket`, `client` or `engine_project`.
    pub kind: String,
    pub id: Uuid,
}

/// Checks the caller may read what a conversation is about, and names it:
/// `{ kind, id, label }`.
async fn context_of(
    state: &AppState,
    authed: &Authed,
    c: &ContextRef,
) -> ApiResult<serde_json::Value> {
    let mut tx = huxley_db::begin_scoped(&state.db, &huxley_db::OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let (org, label, permission): (Option<Uuid>, Option<String>, &str) = match c.kind.as_str() {
        "ticket" => {
            let row: Option<(Uuid, String)> = sqlx::query_as(
                "SELECT org_id, number_prefix || '-' || number || ' “' || title || '”' FROM sd_tickets WHERE id = $1",
            )
            .bind(c.id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| ApiError::internal(&e))?;
            (
                row.as_ref().map(|r| r.0),
                row.map(|r| r.1),
                permissions::TICKET_READ,
            )
        }
        "client" => {
            let name: Option<String> =
                sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
                    .bind(c.id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| ApiError::internal(&e))?;
            (name.is_some().then_some(c.id), name, permissions::CRM_READ)
        }
        "engine_project" => {
            let row: Option<(Uuid, String)> =
                sqlx::query_as("SELECT org_id, name FROM engine_projects WHERE id = $1")
                    .bind(c.id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| ApiError::internal(&e))?;
            (
                row.as_ref().map(|r| r.0),
                row.map(|r| r.1),
                permissions::ENGINE_PROJECT_READ,
            )
        }
        _ => {
            return Err(ApiError::validation()
                .with_field_error("/context/kind", "ticket, client or engine_project"));
        }
    };
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    let (Some(org), Some(label)) = (org, label) else {
        return Err(ApiError::not_found());
    };
    authed.require_at(state, permission, org).await?;
    Ok(serde_json::json!({ "kind": c.kind, "id": c.id, "label": label }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SayRequest {
    pub text: String,
}

/// Starts a conversation with a first message, and returns it answered
/// (or waiting for your approval of an action). With
/// `Accept: text/event-stream`, streams the answer as it's written.
#[utoipa::path(post, path = "/api/v1/assistant/conversations", operation_id = "start_assistant_conversation", tag = "assistant",
    request_body = StartConversation,
    responses((status = 201, body = Conversation), (status = 502, body = ApiError, content_type = "application/problem+json")))]
pub async fn start(
    State(state): State<AppState>,
    Extension(Internal(internal)): Extension<Internal>,
    authed: Authed,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<StartConversation>,
) -> ApiResult<Response> {
    authed
        .require_at(&state, permissions::AI_USE, body.org_id)
        .await?;
    let text = check_text(&body.text)?;
    // Say so up front, rather than start a conversation that can't answer.
    if !has_provider(&state, body.org_id).await? {
        return Err(ApiError::conflict(
            "Set up an AI provider first (Settings → AI): the assistant uses your own key.",
        ));
    }
    let context = match &body.context {
        Some(c) => Some(context_of(&state, &authed, c).await?),
        None => None,
    };
    let title: String = text.chars().take(80).collect();
    let id =
        assistant::create(&state, user(&authed), body.org_id, &title, context.as_ref()).await?;
    assistant::record_access(&state, id, &current_access(&state, &authed).await?).await?;
    let origin = Origin::new(internal, headers, peer);
    let work = Work::Say(text.to_owned());
    answer(state, origin, &authed, id, work, StatusCode::CREATED).await
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct AvailabilityQuery {
    pub org_id: Uuid,
}

/// Whether the assistant can answer at an organization.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AssistantAvailability {
    /// An AI provider is set up there or above.
    pub provider: bool,
}

/// Whether the assistant can answer at an organization (an AI provider is
/// set up there or above), so a page can say so before you ask. Needs
/// `ai:use` there.
#[utoipa::path(get, path = "/api/v1/assistant/availability", operation_id = "get_assistant_availability", tag = "assistant",
    params(AvailabilityQuery),
    responses((status = 200, body = AssistantAvailability), (status = 403, body = ApiError, content_type = "application/problem+json")))]
pub async fn availability(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<AvailabilityQuery>,
) -> ApiResult<Json<AssistantAvailability>> {
    authed
        .require_at(&state, permissions::AI_USE, query.org_id)
        .await?;
    Ok(Json(AssistantAvailability {
        provider: has_provider(&state, query.org_id).await?,
    }))
}

/// Whether an AI model is chosen for the platform at `org_id` (Settings →
/// AI, or the `ai_model` variable).
async fn has_provider(state: &AppState, org_id: Uuid) -> ApiResult<bool> {
    let mut tx = huxley_db::begin_scoped(&state.db, &huxley_db::OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let provider = huxley_ai::settings::effective(&mut tx, org_id, huxley_ai::Use::Chat)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(provider.is_some())
}

/// One of your conversations.
#[utoipa::path(get, path = "/api/v1/assistant/conversations/{id}", operation_id = "get_assistant_conversation", tag = "assistant",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Conversation), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn detail(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Conversation>> {
    Ok(Json(allowed(&state, &authed, id).await?))
}

/// Sends a message, and returns the conversation answered (or waiting for
/// your approval of an action). With `Accept: text/event-stream`, streams
/// the answer as it's written: `text`, `turn_ended`, `tool_started` and
/// `tool_finished` events, then `done` (the conversation) or `failed`.
#[utoipa::path(post, path = "/api/v1/assistant/conversations/{id}/messages", operation_id = "send_assistant_message", tag = "assistant",
    params(("id" = Uuid, Path)), request_body = SayRequest,
    responses((status = 200, body = Conversation), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 502, body = ApiError, content_type = "application/problem+json")))]
pub async fn message(
    State(state): State<AppState>,
    Extension(Internal(internal)): Extension<Internal>,
    authed: Authed,
    Path(id): Path<Uuid>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<SayRequest>,
) -> ApiResult<Response> {
    allowed(&state, &authed, id).await?;
    let work = Work::Say(check_text(&body.text)?.to_owned());
    let origin = Origin::new(internal, headers, peer);
    answer(state, origin, &authed, id, work, StatusCode::OK).await
}

/// Approves or denies the actions waiting for you, and lets the assistant
/// carry on. With `Accept: text/event-stream`, streams the rest of the
/// answer.
#[utoipa::path(post, path = "/api/v1/assistant/conversations/{id}/decisions", operation_id = "decide_assistant_actions", tag = "assistant",
    params(("id" = Uuid, Path)), request_body = Decisions,
    responses((status = 200, body = Conversation), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn decide(
    State(state): State<AppState>,
    Extension(Internal(internal)): Extension<Internal>,
    authed: Authed,
    Path(id): Path<Uuid>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Decisions>,
) -> ApiResult<Response> {
    allowed(&state, &authed, id).await?;
    let origin = Origin::new(internal, headers, peer);
    answer(
        state,
        origin,
        &authed,
        id,
        Work::Decide(body),
        StatusCode::OK,
    )
    .await
}

/// Deletes one of your conversations.
#[utoipa::path(delete, path = "/api/v1/assistant/conversations/{id}", operation_id = "delete_assistant_conversation", tag = "assistant",
    params(("id" = Uuid, Path)), responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn remove(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    assistant::delete(&state, user(&authed), id).await?;
    Ok(StatusCode::NO_CONTENT)
}
