//! Sign-up forms (sc-330): public pages where people opt in to marketing
//! email, and the record of each sign-up.
//!
//! - `marketing:read` where a form is: see it and its sign-ups.
//! - `marketing:manage` there: create, change and delete forms.
//! - No sign-in, under `/hooks/marketing/forms` (rate limited per client
//!   address): the form (`GET`), signing up (`POST`), and the emailed
//!   confirmation link (`GET` shows a button and changes nothing, since
//!   mail scanners open links; `POST` confirms).

use std::fmt::Write as _;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use huxley_db::{OrgScope, begin_scoped};
use huxley_marketing::forms::{self, Form, FormInput, Signup, Submission, Submitted};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::context::ClientInfo;
use crate::marketing_email_routes::page;
use crate::marketing_routes::{manager_at, map, org_of, reader, require_provider, scoped};
use crate::{ApiError, ApiResult, AppState};

/// Under `/api/v1`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/marketing/forms", get(list_forms).post(create_form))
        .route(
            "/marketing/forms/{id}",
            get(get_form).put(update_form).delete(delete_form),
        )
        .route("/marketing/forms/{id}/signups", get(form_signups))
}

/// Outside `/api/v1`, no sign-in.
pub fn hook_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/hooks/marketing/forms/{slug}",
            get(public_form).post(public_submit),
        )
        .route(
            "/hooks/marketing/confirm/{token}",
            get(confirm_page).post(confirm),
        )
}

async fn form_reader(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<OrgScope> {
    let scope = reader(state, authed).await?;
    scoped(state, &scope, async |tx| forms::get(tx, id).await).await?;
    Ok(scope)
}

async fn form_manager(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<OrgScope> {
    form_reader(state, authed, id).await?;
    let org = org_of(state, async |tx| forms::org_of(tx, id).await).await?;
    manager_at(state, authed, org).await
}

#[utoipa::path(get, path = "/api/v1/marketing/forms", operation_id = "list_marketing_forms", tag = "marketing",
    responses((status = 200, body = Vec<Form>)))]
pub async fn list_forms(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Form>>> {
    let scope = reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| forms::list(tx).await).await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewMarketingForm {
    /// The provider organization it belongs to.
    pub org_id: Uuid,
    pub form: FormInput,
}

#[utoipa::path(post, path = "/api/v1/marketing/forms", operation_id = "create_marketing_form", tag = "marketing",
    request_body = NewMarketingForm,
    responses((status = 201, body = Form), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_form(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewMarketingForm>,
) -> ApiResult<(StatusCode, Json<Form>)> {
    let scope = manager_at(&state, &authed, body.org_id).await?;
    require_provider(&state, body.org_id).await?;
    let ctx = authed.user.ctx.clone();
    let f = scoped(&state, &scope, async |tx| {
        forms::create(tx, &ctx, body.org_id, &body.form).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(f)))
}

#[utoipa::path(get, path = "/api/v1/marketing/forms/{id}", operation_id = "get_marketing_form", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Form)))]
pub async fn get_form(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Form>> {
    let scope = reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| forms::get(tx, id).await).await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/marketing/forms/{id}", operation_id = "update_marketing_form", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = FormInput, responses((status = 200, body = Form)))]
pub async fn update_form(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<FormInput>,
) -> ApiResult<Json<Form>> {
    let scope = form_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            forms::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/marketing/forms/{id}", operation_id = "delete_marketing_form", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_form(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let scope = form_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| forms::delete(tx, &ctx, id).await).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The latest sign-ups (500), newest first: the record of consent.
#[utoipa::path(get, path = "/api/v1/marketing/forms/{id}/signups", operation_id = "list_marketing_form_signups", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Signup>)))]
pub async fn form_signups(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Signup>>> {
    let scope = form_reader(&state, &authed, id).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| forms::signups(tx, id).await).await?,
    ))
}

// ---------- the public side ----------

fn esc(s: &str) -> String {
    huxley_email::escape_html(s)
}

fn not_found() -> Response {
    page(
        StatusCode::NOT_FOUND,
        "Form Not Found",
        "<p>This sign-up form isn't available.</p>",
    )
}

/// Paragraphs from plain text.
fn paragraphs(text: &str) -> String {
    text.split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .fold(String::new(), |mut out, p| {
            let _ = write!(out, "<p>{}</p>", esc(p).replace('\n', "<br>"));
            out
        })
}

#[derive(Default)]
struct Filled {
    email: String,
    first_name: String,
    last_name: String,
    company: String,
}

fn form_html(form: &Form, filled: &Filled, error: Option<&str>) -> String {
    let field = |name: &str, label: &str, value: &str, kind: &str, required: bool| {
        format!(
            "<p><label for=\"{name}\">{label}</label><br>\
             <input id=\"{name}\" name=\"{name}\" type=\"{kind}\" value=\"{v}\" maxlength=\"200\"{r} \
             style=\"width:100%;font:inherit;padding:.4rem;border:1px solid #d0d7de;border-radius:.4rem\"></p>",
            v = esc(value),
            r = if required { " required" } else { "" },
        )
    };
    let mut out = paragraphs(&form.intro);
    if let Some(error) = error {
        let _ = write!(
            out,
            "<p role=\"alert\" style=\"color:#cf222e\">{}</p>",
            esc(error)
        );
    }
    out.push_str("<form method=\"post\">");
    out.push_str(&field("email", "Email", &filled.email, "email", true));
    out.push_str(&field(
        "first_name",
        "First Name",
        &filled.first_name,
        "text",
        false,
    ));
    out.push_str(&field(
        "last_name",
        "Last Name",
        &filled.last_name,
        "text",
        false,
    ));
    if form.ask_company {
        out.push_str(&field("company", "Company", &filled.company, "text", false));
    }
    // Left empty by people; bots fill it in.
    out.push_str(
        "<p style=\"position:absolute;left:-10000px\" aria-hidden=\"true\">\
         <label>Website <input name=\"website\" tabindex=\"-1\" autocomplete=\"off\"></label></p>",
    );
    let _ = write!(
        out,
        "<p><label><input type=\"checkbox\" name=\"consent\" value=\"yes\" required> {}</label></p>\
         <button type=\"submit\">Sign Up</button></form>",
        esc(&form.consent_text)
    );
    out
}

/// The client's address and browser, for the record of consent.
fn client(ctx: &huxley_core::RequestContext) -> (Option<String>, Option<String>) {
    (ctx.ip.map(|ip| ip.to_string()), ctx.user_agent.clone())
}

pub async fn public_form(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(slug): Path<String>,
) -> ApiResult<Response> {
    crate::public_form_routes::limited(&state, &ctx).await?;
    let form = scoped(&state, &OrgScope::System, async |tx| {
        forms::public(tx, &slug).await
    })
    .await?;
    let Some(form) = form else {
        return Ok(not_found());
    };
    if !marketing_on(&state, form.org_id).await? {
        return Ok(not_found());
    }
    Ok(page(
        StatusCode::OK,
        &form.title,
        &form_html(&form, &Filled::default(), None),
    ))
}

pub(crate) async fn marketing_on(state: &AppState, org: Uuid) -> ApiResult<bool> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    huxley_modules::is_active_at(&mut tx, huxley_marketing::MODULE, org)
        .await
        .map_err(|e| ApiError::internal(&e))
}

fn thanks(form: &Form) -> String {
    if form.thanks.trim().is_empty() {
        "<p>Thanks for signing up.</p>".into()
    } else {
        paragraphs(&form.thanks)
    }
}

pub async fn public_submit(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(slug): Path<String>,
    body: axum::body::Bytes,
) -> ApiResult<Response> {
    crate::public_form_routes::limited(&state, &ctx).await?;
    let form = scoped(&state, &OrgScope::System, async |tx| {
        forms::public(tx, &slug).await
    })
    .await?;
    let Some(form) = form else {
        return Ok(not_found());
    };
    if !marketing_on(&state, form.org_id).await? {
        return Ok(not_found());
    }
    let mut filled = Filled::default();
    let mut agreed = false;
    let mut bot = false;
    for (k, v) in url::form_urlencoded::parse(&body) {
        match &*k {
            "email" => filled.email = v.into_owned(),
            "first_name" => filled.first_name = v.into_owned(),
            "last_name" => filled.last_name = v.into_owned(),
            "company" => filled.company = v.into_owned(),
            "consent" => agreed = v == "yes",
            "website" => bot |= !v.trim().is_empty(),
            _ => {}
        }
    }
    if bot {
        // Looks like it worked; nothing is kept.
        return Ok(page(StatusCode::OK, &form.title, &thanks(&form)));
    }
    let (ip, user_agent) = client(&ctx);
    let submission = Submission {
        email: filled.email.clone(),
        first_name: filled.first_name.clone(),
        last_name: filled.last_name.clone(),
        company: filled.company.clone(),
        agreed,
        ip,
        user_agent,
    };
    if form.confirm && !can_confirm(&state) {
        return Ok(page(
            StatusCode::SERVICE_UNAVAILABLE,
            &form.title,
            "<p>Signing up isn't working right now. Try again later.</p>",
        ));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let out = match forms::submit(&mut tx, &form, &submission).await {
        Ok(out) => out,
        Err(huxley_marketing::MarketingError::Invalid(_, message)) => {
            return Ok(page(
                StatusCode::UNPROCESSABLE_ENTITY,
                &form.title,
                &form_html(&form, &filled, Some(&capitalize(&message))),
            ));
        }
        Err(e) => return Err(map(e)),
    };
    let sender = huxley_marketing::settings::get(&mut tx)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    match out {
        Submitted::Confirm { token, email } => {
            send_confirmation(&state, &form, &token, &email, &sender);
            Ok(page(
                StatusCode::OK,
                "Check Your Email",
                "<p>We sent you a link. Follow it to confirm you signed up.</p>",
            ))
        }
        Submitted::Waiting => Ok(page(
            StatusCode::OK,
            "Check Your Email",
            "<p>We already sent you a link. Follow it to confirm you signed up.</p>",
        )),
        Submitted::Done => Ok(page(StatusCode::OK, &form.title, &thanks(&form))),
    }
}

/// Emails the confirmation link of a sign-up (double opt-in), through the
/// marketing mailer and from the marketing sender.
pub(crate) fn send_confirmation(
    state: &AppState,
    form: &Form,
    token: &str,
    email: &str,
    settings: &huxley_marketing::settings::Settings,
) {
    let link = format!(
        "{}/hooks/marketing/confirm/{token}",
        state
            .auth
            .public_url()
            .unwrap_or_default()
            .trim_end_matches('/')
    );
    let mut message = huxley_email::action_email(
        email,
        &format!("Confirm: {}", form.title),
        "Hello,",
        &format!(
            "Someone (we hope you) signed this address up on \"{}\". Confirm to start getting our email. If it wasn't you, ignore this message.",
            form.title
        ),
        "Confirm",
        &link,
        "The link works for 7 days.",
    );
    message.sender = huxley_marketing::settings::sender(settings);
    state.auth.marketing_mailer().send_later(message);
}

/// Whether a sign-up form's sign-ups can be taken now: emailing the
/// confirmation link needs the mailer and the public URL.
pub(crate) fn can_confirm(state: &AppState) -> bool {
    state.auth.marketing_mailer().enabled() && state.auth.public_url().is_some()
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or_default(|f| f.to_uppercase().chain(c).collect::<String>() + ".")
}

fn expired() -> Response {
    page(
        StatusCode::NOT_FOUND,
        "Link Not Found",
        "<p>This link doesn't work any more. It may have been used already, or it's over 7 days old. Sign up again to get a new one.</p>",
    )
}

pub async fn confirm_page(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Response> {
    crate::public_form_routes::limited(&state, &ctx).await?;
    let found = scoped(&state, &OrgScope::System, async |tx| {
        forms::pending(tx, &token).await
    })
    .await?;
    let Some((form, _, who)) = found else {
        return Ok(expired());
    };
    Ok(page(
        StatusCode::OK,
        "Confirm Sign-Up",
        &format!(
            "<p>Confirm that {} signs up on \"{}\"?</p>\
             <form method=\"post\"><button type=\"submit\">Confirm</button></form>",
            esc(&who),
            esc(&form.title)
        ),
    ))
}

pub async fn confirm(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Response> {
    crate::public_form_routes::limited(&state, &ctx).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let Some((form, signup, _)) = forms::pending(&mut tx, &token).await.map_err(map)? else {
        return Ok(expired());
    };
    forms::confirm(&mut tx, &form, signup).await.map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(page(StatusCode::OK, &form.title, &thanks(&form)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_becomes_safe_paragraphs() {
        assert_eq!(
            paragraphs("a <b>\n\nc\nd"),
            "<p>a &lt;b&gt;</p><p>c<br>d</p>"
        );
        assert_eq!(capitalize("an email address"), "An email address.");
    }
}
