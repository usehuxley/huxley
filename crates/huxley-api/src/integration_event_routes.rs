//! Integration events (ADR-129).
//!
//! - `POST /hooks/c/{connectionId}/{token}`: callbacks from the vendor,
//!   outside `/api/v1`. The token and the integration's declared
//!   verification are the credentials; requests are rate-limited per
//!   connection.
//! - `/api/v1/connections/{id}/events…`: the connection's event inbox
//!   (`connection:read`), replaying an event (`workflow:run`), and its
//!   inbound URL and secret.

use std::collections::BTreeMap;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::events::{Secret, SubscribePer};
use huxley_triggers::integration_events::{self, NotReplayable, Outcome, Request};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::connection_routes::authorize;
use crate::{ApiError, ApiResult, AppState};

/// Routes under `/api/v1/connections`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/{id}/events", get(list_events))
        .route("/{id}/events/{event_id}", get(event_detail))
        .route("/{id}/events/{event_id}/replay", post(replay_event))
        .route("/{id}/event-endpoint", get(event_endpoint))
        .route("/{id}/event-endpoint/secret", post(reveal_event_secret))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// The inbound path for a connection.
pub fn hook_path(connection_id: Uuid, token: &str) -> String {
    format!("/hooks/c/{connection_id}/{token}")
}

// ------------------------------------------------------------------ inbound

/// A callback from an integration's vendor (ADR-129). Answers the declared
/// handshake (`200`, `text/plain`), or records the events and answers
/// `202` before any workflow runs.
#[utoipa::path(post, path = "/hooks/c/{connection_id}/{token}", operation_id = "receive_integration_event", tag = "integrations",
    params(("connection_id" = Uuid, Path), ("token" = String, Path)),
    request_body(content = String, description = "Whatever the vendor sends", content_type = "application/json"),
    responses(
        (status = 200, description = "A handshake answered: the token, as text/plain", body = String, content_type = "text/plain"),
        (status = 202, body = EventsReceived),
        (status = 400, body = ApiError, content_type = "application/problem+json"),
        (status = 401, body = ApiError, content_type = "application/problem+json"),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 429, body = ApiError, content_type = "application/problem+json")))]
pub async fn receive(
    State(state): State<AppState>,
    Path((connection_id, token)): Path<(Uuid, String)>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    match handle(&state, connection_id, &token, &query, &headers, &body).await {
        Ok(response) => response,
        Err(error) => error.into_response(),
    }
}

/// What a callback added to the inbox.
#[derive(Debug, Serialize, ToSchema)]
pub struct EventsReceived {
    /// Events recorded.
    pub received: usize,
    /// Events already received (by their dedupe id), not recorded again.
    pub duplicates: usize,
}

async fn handle(
    state: &AppState,
    connection_id: Uuid,
    token: &str,
    query: &BTreeMap<String, String>,
    headers: &HeaderMap,
    body: &[u8],
) -> ApiResult<Response> {
    if !state
        .event_limiter
        .check_key(&connection_id.to_string())
        .await
    {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate-limited",
            "Too many callbacks for this connection; try again in a minute",
        ));
    }
    let headers: BTreeMap<String, String> = headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    let request = Request {
        query,
        headers: &headers,
        body,
        now: OffsetDateTime::now_utc().unix_timestamp(),
    };
    let outcome =
        integration_events::receive(&state.engine, &state.crypto, connection_id, token, &request)
            .await
            .map_err(|e| ApiError::internal(&e))?;
    Ok(match outcome {
        Outcome::NotFound => return Err(ApiError::not_found()),
        Outcome::Handshake(token) => (
            StatusCode::OK,
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                ),
                (
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                ),
            ],
            token,
        )
            .into_response(),
        Outcome::Refused(_) => {
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "event-unverified",
                "The callback isn't signed as this integration's events must be",
            ));
        }
        Outcome::Invalid(message) => return Err(ApiError::bad_request(message)),
        Outcome::Accepted {
            received,
            duplicates,
        } => (
            StatusCode::ACCEPTED,
            Json(EventsReceived {
                received,
                duplicates,
            }),
        )
            .into_response(),
    })
}

/// `GET` on the inbound URL: only a handshake is answered.
pub async fn receive_get(
    State(state): State<AppState>,
    Path((connection_id, token)): Path<(Uuid, String)>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    let found = integration_events::endpoint(&state.engine, connection_id, &token).await;
    match found {
        Ok(Some(endpoint)) => match endpoint
            .events
            .handshake
            .as_ref()
            .and_then(|h| query.get(&h.query))
        {
            Some(value) if value.chars().count() <= integration_events::MAX_HANDSHAKE_CHARS => (
                StatusCode::OK,
                [
                    (
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("text/plain; charset=utf-8"),
                    ),
                    (
                        header::X_CONTENT_TYPE_OPTIONS,
                        HeaderValue::from_static("nosniff"),
                    ),
                ],
                value.clone(),
            )
                .into_response(),
            _ => ApiError::not_found().into_response(),
        },
        Ok(None) => ApiError::not_found().into_response(),
        Err(e) => ApiError::internal(&e).into_response(),
    }
}

// --------------------------------------------------------------------- inbox

/// A received event, as the inbox lists it.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationEventSummary {
    pub id: Uuid,
    pub connection_id: Uuid,
    pub integration_key: String,
    /// What the integration's type path gave; none if it found nothing.
    pub event_type: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub received_at: OffsetDateTime,
    /// Whether it passed verification. Refused callbacks are listed (with
    /// why) but their payload isn't kept.
    pub verified: bool,
    /// How it was verified (`hmac`, `header`, `client_state`), or why not.
    pub verification: String,
    /// `pending` (not dispatched yet), `dispatched` or `rejected`.
    pub status: String,
    pub dedupe_key: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub dispatched_at: Option<OffsetDateTime>,
    /// Runs it started, replays included.
    pub run_ids: Vec<Uuid>,
    pub replays: i32,
    /// Dispatched, but no workflow wanted it.
    pub unhandled: bool,
    pub last_error: Option<String>,
}

/// A received event with what it carried.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationEventDetail {
    #[serde(flatten)]
    pub summary: IntegrationEventSummary,
    /// The event (one of a batch, or the whole body).
    #[schema(value_type = Object)]
    pub payload: JsonValue,
    /// The callback's headers, credentials redacted.
    #[schema(value_type = Object)]
    pub headers: JsonValue,
}

const SUMMARY: &str = "id, connection_id, integration_key, event_type, received_at, verified, \
     verification, status::text AS status, dedupe_key, dispatched_at, run_ids, replays, \
     (status = 'dispatched' AND cardinality(run_ids) = 0) AS unhandled, last_error";

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct EventQuery {
    /// Only events of this type.
    #[serde(rename = "type")]
    pub event_type: Option<String>,
    /// `pending`, `dispatched`, `rejected`, or `unhandled` (dispatched
    /// but started no run).
    pub status: Option<String>,
    /// Only events received before this one (paging).
    pub before: Option<Uuid>,
    /// At most this many (default 50, at most 200).
    pub limit: Option<i64>,
}

/// A connection's received events, newest first.
#[utoipa::path(get, path = "/api/v1/connections/{id}/events", operation_id = "list_integration_events", tag = "integrations",
    params(("id" = Uuid, Path), EventQuery),
    responses((status = 200, body = Vec<IntegrationEventSummary>),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_events(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(query): Query<EventQuery>,
) -> ApiResult<Json<Vec<IntegrationEventSummary>>> {
    authorize(&state, &authed, permissions::CONNECTION_READ, id).await?;
    let status = query.status.as_deref().filter(|s| !s.is_empty());
    if let Some(s) = status
        && !matches!(s, "pending" | "dispatched" | "rejected" | "unhandled")
    {
        return Err(ApiError::validation()
            .with_field_error("status", "pending, dispatched, rejected or unhandled"));
    }
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let events: Vec<IntegrationEventSummary> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SUMMARY} FROM integration_events \
          WHERE connection_id = $1 \
            AND ($2::text IS NULL OR event_type = $2) \
            AND ($3::text IS NULL \
                 OR ($3 = 'unhandled' AND status = 'dispatched' AND cardinality(run_ids) = 0) \
                 OR status::text = $3) \
            AND ($4::uuid IS NULL OR (received_at, id) < \
                 (SELECT received_at, id FROM integration_events WHERE id = $4)) \
          ORDER BY received_at DESC, id DESC LIMIT $5"
    )))
    .bind(id)
    .bind(query.event_type.as_deref().filter(|t| !t.is_empty()))
    .bind(status)
    .bind(query.before)
    .bind(query.limit.unwrap_or(50).clamp(1, 200))
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(events))
}

/// One received event, with its payload.
#[utoipa::path(get, path = "/api/v1/connections/{id}/events/{event_id}", operation_id = "get_integration_event", tag = "integrations",
    params(("id" = Uuid, Path), ("event_id" = Uuid, Path)),
    responses((status = 200, body = IntegrationEventDetail),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn event_detail(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, event_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<IntegrationEventDetail>> {
    authorize(&state, &authed, permissions::CONNECTION_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let summary: Option<IntegrationEventSummary> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SUMMARY} FROM integration_events WHERE id = $1 AND connection_id = $2"
    )))
    .bind(event_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    let summary = summary.ok_or_else(ApiError::not_found)?;
    let (payload, payload_ref, headers): (Option<JsonValue>, Option<String>, JsonValue) =
        sqlx::query_as(
            "SELECT payload, payload_ref, headers FROM integration_events WHERE id = $1",
        )
        .bind(event_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let payload = match payload_ref {
        Some(key) => state
            .engine
            .load_payload(&key)
            .await
            .map_err(|e| ApiError::internal(&e))?,
        None => payload.unwrap_or(JsonValue::Null),
    };
    Ok(Json(IntegrationEventDetail {
        summary,
        payload,
        headers,
    }))
}

/// The runs a replay started.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReplayResult {
    pub run_ids: Vec<Uuid>,
}

/// Dispatches a received event again: workflows whose trigger matches it
/// now start runs, including ones published after it arrived. Needs
/// `workflow:run` in the connection's organization, where the runs happen.
#[utoipa::path(post, path = "/api/v1/connections/{id}/events/{event_id}/replay", operation_id = "replay_integration_event", tag = "integrations",
    params(("id" = Uuid, Path), ("event_id" = Uuid, Path)),
    responses((status = 200, body = ReplayResult),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn replay_event(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, event_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<ReplayResult>> {
    let view = authorize(&state, &authed, permissions::CONNECTION_READ, id).await?;
    authed
        .require_at(&state, permissions::WORKFLOW_RUN, view.org_id)
        .await?;
    // The event must be this connection's, and visible to the caller.
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM integration_events WHERE id = $1 AND connection_id = $2",
    )
    .bind(event_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    found.ok_or_else(ApiError::not_found)?;
    let runs = integration_events::replay(&state.engine, &state.crypto, event_id)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .map_err(|why| match why {
            NotReplayable::NotFound => ApiError::not_found(),
            NotReplayable::Refused => {
                ApiError::conflict("it failed verification, so it can't be replayed")
            }
        })?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    huxley_db::audit::record(
        &mut tx,
        &authed.user.ctx,
        huxley_db::audit::AuditRecord::new("integration_event.replayed")
            .org(view.org_id)
            .target("connection", id)
            .details(json!({ "event": event_id, "runs": runs })),
    )
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(ReplayResult { run_ids: runs }))
}

// ------------------------------------------------------------------ endpoint

/// A declared event type.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DeclaredEventType {
    pub name: String,
    pub description: Option<String>,
}

/// A vendor subscription Huxley keeps for the connection.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct EventSubscriptionView {
    pub id: Uuid,
    /// The event type, for integrations that subscribe per type.
    pub scope: String,
    pub event_types: Vec<String>,
    /// The vendor's id for it.
    pub vendor_id: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    /// `pending`, `active`, `error` or `removing`.
    pub status: String,
    pub last_error: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A connection's inbound event endpoint.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventEndpointView {
    /// Whether the integration declares events at all.
    pub declared: bool,
    /// Where vendors send callbacks: `/hooks/c/{id}/{token}`, below the
    /// public URL.
    pub path: Option<String>,
    /// The full URL, when `auth.public_url` is set.
    pub url: Option<String>,
    /// `hmac`, `header` or `client_state`.
    pub verification: Option<String>,
    /// Where the secret comes from: `generated` (shown to
    /// `connection:manage`), `field` (a connection secret) or `keyUrl`.
    pub secret: Option<String>,
    /// For `field`: the connection's secret field.
    pub secret_field: Option<String>,
    pub types: Vec<DeclaredEventType>,
    /// Huxley registers with the vendor itself; otherwise paste the URL
    /// (and secret) into the vendor's settings.
    pub managed: bool,
    /// One subscription per `connection` or per `type`.
    pub per: Option<String>,
    pub subscriptions: Vec<EventSubscriptionView>,
}

/// The connection's inbound URL for its integration's events, made the
/// first time it's asked for.
#[utoipa::path(get, path = "/api/v1/connections/{id}/event-endpoint", operation_id = "get_connection_event_endpoint", tag = "integrations",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = EventEndpointView),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn event_endpoint(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<EventEndpointView>> {
    let view = authorize(&state, &authed, permissions::CONNECTION_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let integration = huxley_integrations::store::get(&mut tx, view.integration_id)
        .await
        .map_err(db_err)?;
    let Some(events) = integration.definition.events else {
        tx.commit().await.map_err(db_err)?;
        return Ok(Json(EventEndpointView {
            declared: false,
            path: None,
            url: None,
            verification: None,
            secret: None,
            secret_field: None,
            types: Vec::new(),
            managed: false,
            per: None,
            subscriptions: Vec::new(),
        }));
    };
    let endpoint = huxley_integrations::connections::event_endpoint(&mut tx, &state.crypto, id)
        .await
        .map_err(crate::connection_routes::map_err)?;
    let subscriptions: Vec<EventSubscriptionView> = sqlx::query_as(
        "SELECT id, scope, event_types, vendor_id, expires_at, status, last_error, updated_at \
           FROM integration_subscriptions WHERE connection_id = $1 ORDER BY scope",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let path = hook_path(id, &endpoint.token);
    let url = state
        .auth
        .config()
        .public_url
        .as_deref()
        .map(|base| format!("{}{path}", base.trim_end_matches('/')));
    let (secret, secret_field) = match events.verify.secret() {
        Secret::Generated => ("generated", None),
        Secret::Field(name) => ("field", Some(name.clone())),
        Secret::KeyUrl(_) => ("keyUrl", None),
    };
    Ok(Json(EventEndpointView {
        declared: true,
        path: Some(path),
        url,
        verification: Some(events.verify.kind().to_owned()),
        secret: Some(secret.to_owned()),
        secret_field,
        types: events
            .types
            .iter()
            .map(|t| DeclaredEventType {
                name: t.name.clone(),
                description: t.description.clone(),
            })
            .collect(),
        managed: events.subscription.is_some(),
        per: events.subscription.as_ref().map(|s| {
            match s.per {
                SubscribePer::Connection => "connection",
                SubscribePer::Type => "type",
            }
            .to_owned()
        }),
        subscriptions,
    }))
}

/// The generated secret, for pasting into the vendor's settings.
#[derive(Debug, Serialize, ToSchema)]
pub struct EventSecret {
    pub secret: String,
}

/// Shows the connection's generated event secret. Needs
/// `connection:manage`; each view is audited.
#[utoipa::path(post, path = "/api/v1/connections/{id}/event-endpoint/secret", operation_id = "reveal_connection_event_secret", tag = "integrations",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = EventSecret),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn reveal_event_secret(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<EventSecret>> {
    let view = authorize(&state, &authed, permissions::CONNECTION_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let endpoint = huxley_integrations::connections::event_endpoint(&mut tx, &state.crypto, id)
        .await
        .map_err(crate::connection_routes::map_err)?;
    huxley_db::audit::record(
        &mut tx,
        &authed.user.ctx,
        huxley_db::audit::AuditRecord::new("connection.event_secret_viewed")
            .org(view.org_id)
            .target("connection", id),
    )
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(EventSecret {
        secret: endpoint.secret.to_string(),
    }))
}
