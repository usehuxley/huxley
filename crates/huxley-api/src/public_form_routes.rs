//! `/public/forms/{token}`: forms filled in through a public link, without
//! signing in (design doc §6.8). Outside `/api/v1`: no session or CSRF;
//! the token is the credential, and requests are rate limited per client
//! address. Answers start runs that act as each workflow's run-as account.
//!
//! A link that's also a marketing sign-up (sc-337) shows the sign-up
//! form's consent text by a box to tick. Ticked, the answers its fields
//! name become a sign-up on that form, as on its own page: a confirmation
//! link is emailed first when the form asks for one (double opt-in), and
//! the sign-up keeps the consent text, the time, the address and the
//! browser as the record of consent.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use huxley_db::{OrgScope, begin_scoped};
use huxley_forms::{FormError, LinkView, SignupFields, Submitter};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use utoipa::ToSchema;

use crate::context::ClientInfo;
use crate::{ApiError, ApiResult, AppState};

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// What someone with the link sees.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PublicForm {
    pub name: String,
    pub description: Option<String>,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub schema: JsonValue,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub ui: JsonValue,
    /// The marketing sign-up people may also make, when the link has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signup: Option<PublicSignup>,
}

/// A sign-up offered with the form.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PublicSignup {
    /// What people agree to, by the box they tick.
    pub consent_text: String,
    /// The field the email address comes from.
    pub email_field: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PublicSubmission {
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub answers: JsonValue,
    /// They ticked the sign-up's consent box (links with a sign-up).
    #[serde(default)]
    pub consent: bool,
}

/// Only that it was received: nothing about the runs.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Received {
    pub received: bool,
    /// A sign-up was made and waits for the emailed confirmation link.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub confirm_email: bool,
}

/// The sign-up form a link offers, if it's active and Marketing is on.
async fn signup_of(
    state: &AppState,
    link: &LinkView,
) -> ApiResult<Option<(huxley_marketing::forms::Form, SignupFields)>> {
    let Some((form_id, fields)) = SignupFields::of(link) else {
        return Ok(None);
    };
    let form = crate::marketing_routes::scoped(state, &OrgScope::System, async |tx| {
        huxley_marketing::forms::get(tx, form_id).await
    })
    .await;
    let form = match form {
        Ok(f) if f.active => f,
        Ok(_) => return Ok(None),
        Err(e) if e.status == StatusCode::NOT_FOUND => return Ok(None),
        Err(e) => return Err(e),
    };
    if !crate::marketing_form_routes::marketing_on(state, form.org_id).await? {
        return Ok(None);
    }
    Ok(Some((form, fields)))
}

pub(crate) async fn limited(state: &AppState, ctx: &huxley_core::RequestContext) -> ApiResult<()> {
    if let Some(ip) = ctx.ip
        && !state.public_limiter.check(ip).await
    {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate-limited",
            "Too many requests",
        )
        .with_detail("Wait a minute and try again."));
    }
    Ok(())
}

fn map_err(e: FormError) -> ApiError {
    match e {
        // Unknown, revoked and expired links look the same.
        FormError::NotFound | FormError::Archived => ApiError::not_found(),
        FormError::InvalidAnswers(problems) => problems.into_iter().fold(
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "answers-invalid",
                "Some answers don't fit the form",
            ),
            |error, (at, message)| error.with_field_error(format!("answers{at}"), message),
        ),
        other => ApiError::internal(&other),
    }
}

/// The form a public link opens.
#[utoipa::path(get, path = "/public/forms/{token}", operation_id = "get_public_form", tag = "forms",
    params(("token" = String, Path)),
    responses((status = 200, body = PublicForm), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn form(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Json<PublicForm>> {
    limited(&state, &ctx).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let (form, link) = huxley_forms::open(&mut tx, &token).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    let signup = signup_of(&state, &link)
        .await?
        .map(|(signup, fields)| PublicSignup {
            consent_text: signup.consent_text,
            email_field: fields.email,
        });
    Ok(Json(PublicForm {
        name: form.name,
        description: form.description,
        schema: form.schema,
        ui: form.ui,
        signup,
    }))
}

/// Submits answers through a public link.
#[utoipa::path(post, path = "/public/forms/{token}", operation_id = "submit_public_form", tag = "forms",
    params(("token" = String, Path)), request_body = PublicSubmission,
    responses((status = 201, body = Received),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 429, body = ApiError, content_type = "application/problem+json")))]
pub async fn submit(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
    Json(body): Json<PublicSubmission>,
) -> ApiResult<(StatusCode, Json<Received>)> {
    limited(&state, &ctx).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let (form, link) = huxley_forms::open(&mut tx, &token).await.map_err(map_err)?;
    let signup = if body.consent {
        signup_of(&state, &link).await?
    } else {
        None
    };
    if signup.as_ref().is_some_and(|(f, _)| f.confirm)
        && !crate::marketing_form_routes::can_confirm(&state)
    {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "signup-unavailable",
            "Signing up isn't working right now",
        )
        .with_detail(
            "Untick the box to send your answers without signing up, or try again later.",
        ));
    }
    let answers = body.answers.clone();
    huxley_forms::submit(
        &mut tx,
        &state.engine,
        &ctx,
        form.id,
        link.org_id,
        Submitter::Link(link.id),
        huxley_forms::Submission {
            answers: body.answers,
            context: None,
        },
    )
    .await
    .map_err(map_err)?;
    // The sign-up, in the same transaction: both or neither.
    let mut confirm = None;
    if let Some((signup, fields)) = &signup {
        let submission = huxley_marketing::forms::Submission {
            email: SignupFields::answer(&answers, Some(&fields.email)),
            first_name: SignupFields::answer(&answers, fields.first_name.as_deref()),
            last_name: SignupFields::answer(&answers, fields.last_name.as_deref()),
            company: SignupFields::answer(&answers, fields.company.as_deref()),
            agreed: true,
            ip: ctx.ip.map(|ip| ip.to_string()),
            user_agent: ctx.user_agent.clone(),
        };
        let out = huxley_marketing::forms::submit(&mut tx, signup, &submission)
            .await
            .map_err(|e| match e {
                huxley_marketing::MarketingError::Invalid(field, message) => {
                    let at = match field {
                        "email" => Some(fields.email.as_str()),
                        "firstName" => fields.first_name.as_deref(),
                        "lastName" => fields.last_name.as_deref(),
                        "company" => fields.company.as_deref(),
                        _ => None,
                    };
                    ApiError::new(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "answers-invalid",
                        "Some answers don't fit the form",
                    )
                    .with_field_error(
                        at.map_or_else(|| "consent".to_owned(), |f| format!("answers/{f}")),
                        message,
                    )
                }
                other => crate::marketing_routes::map(other),
            })?;
        if let huxley_marketing::forms::Submitted::Confirm { token, email } = out {
            let settings = crate::marketing_routes::scoped(&state, &OrgScope::System, async |tx| {
                huxley_marketing::settings::get(tx).await
            })
            .await?;
            confirm = Some((token, email, settings));
        }
    }
    tx.commit().await.map_err(db_err)?;
    let confirm_email = confirm.is_some();
    if let (Some((signup, _)), Some((token, email, settings))) = (&signup, confirm) {
        crate::marketing_form_routes::send_confirmation(&state, signup, &token, &email, &settings);
    }
    Ok((
        StatusCode::CREATED,
        Json(Received {
            received: true,
            confirm_email,
        }),
    ))
}
