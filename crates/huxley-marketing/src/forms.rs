//! Sign-up forms (sc-330): public pages where people opt in to marketing
//! email.
//!
//! Each sign-up is kept as the record of consent: the address, the text
//! they agreed to as it was shown, when, and from where (IP address and
//! browser). With `confirm` on (the default) the person is emailed a link
//! first and consent is recorded only once they follow it (double opt-in);
//! a sign-up not confirmed in 7 days expires.
//!
//! On a recorded sign-up, every contact with the address in the form's
//! organization or below is opted in (source `form`, which also lifts
//! their own earlier unsubscribe), or a contact is made at the form's
//! organization when there's none; then they're put on the form's list
//! and in its campaign (as `registered`).

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_core::{RequestContext, Via};
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::consent::{self, ConsentInput, ConsentSource, ConsentStatus};
use crate::members::{self, AddMembers, MemberStatus};
use crate::{MarketingError, MarketingResult, invalid, lists, normalize_email, required, text};

/// A sign-up form.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = MarketingSignupForm)]
pub struct Form {
    pub id: Uuid,
    /// The provider organization running it; new contacts are made here.
    pub org_id: Uuid,
    pub org_name: String,
    /// Staff's name for it.
    pub name: String,
    /// In its public address, `/hooks/marketing/forms/<slug>`.
    pub slug: String,
    /// The page's heading.
    pub title: String,
    /// Shown above the fields (Markdown-free plain text).
    pub intro: String,
    /// What people agree to, by the box they tick.
    pub consent_text: String,
    /// Asks for a company name.
    pub ask_company: bool,
    /// Emails a confirmation link first (double opt-in).
    pub confirm: bool,
    /// A static list new sign-ups go on.
    pub list_id: Option<Uuid>,
    pub list_name: Option<String>,
    /// A campaign new sign-ups join, as registered.
    pub campaign_id: Option<Uuid>,
    pub campaign_name: Option<String>,
    /// Shown once they've signed up.
    pub thanks: String,
    pub active: bool,
    /// Sign-ups recorded (confirmed).
    pub signups: i64,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = MarketingSignupFormInput)]
pub struct FormInput {
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub intro: String,
    pub consent_text: String,
    #[serde(default = "yes")]
    pub ask_company: bool,
    #[serde(default = "yes")]
    pub confirm: bool,
    #[serde(default)]
    pub list_id: Option<Uuid>,
    #[serde(default)]
    pub campaign_id: Option<Uuid>,
    #[serde(default)]
    pub thanks: String,
    #[serde(default = "yes")]
    pub active: bool,
    /// The version you read (updates only).
    #[serde(default)]
    pub version: Option<i32>,
}

fn yes() -> bool {
    true
}

/// One sign-up: the record of consent.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = MarketingSignup)]
pub struct Signup {
    pub id: Uuid,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub company: String,
    /// The consent text as it was shown.
    pub consent_text: String,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    /// `pending` (waiting for the emailed confirmation), `confirmed` or
    /// `expired`.
    pub status: String,
    /// The contacts it opted in.
    pub contact_ids: Vec<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub confirmed_at: Option<OffsetDateTime>,
}

const SELECT: &str = "SELECT f.id, f.org_id, o.name AS org_name, f.name, f.slug, f.title, f.intro, \
        f.consent_text, f.ask_company, f.confirm, f.list_id, l.name AS list_name, f.campaign_id, \
        c.name AS campaign_name, f.thanks, f.active, \
        (SELECT count(*) FROM marketing_signups s WHERE s.form_id = f.id AND s.status = 'confirmed') AS signups, \
        f.version, f.created_at, f.updated_at \
   FROM marketing_signup_forms f JOIN organizations o ON o.id = f.org_id \
   LEFT JOIN marketing_lists l ON l.id = f.list_id \
   LEFT JOIN marketing_campaigns c ON c.id = f.campaign_id";

pub async fn get(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Form> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE f.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(MarketingError::NotFound)
}

/// The organization a form belongs to (run in system scope).
pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Uuid> {
    sqlx::query_scalar("SELECT org_id FROM marketing_signup_forms WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(MarketingError::NotFound)
}

/// Forms you can see, by name.
pub async fn list(conn: &mut PgConnection) -> MarketingResult<Vec<Form>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY lower(f.name) LIMIT 1000"
    )))
    .fetch_all(conn)
    .await?)
}

/// An active form by its public slug (run in system scope).
pub async fn public(conn: &mut PgConnection, slug: &str) -> MarketingResult<Option<Form>> {
    if !valid_slug(slug) {
        return Ok(None);
    }
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE f.slug = $1 AND f.active"
    )))
    .bind(slug)
    .fetch_optional(conn)
    .await?)
}

fn valid_slug(slug: &str) -> bool {
    (16..=64).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn random(n: usize) -> String {
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).expect("the operating system RNG is available");
    URL_SAFE_NO_PAD.encode(bytes)
}

struct Checked {
    name: String,
    title: String,
    intro: String,
    consent_text: String,
    thanks: String,
}

/// Checks the input, and that the list and campaign are the form's
/// organization's (or above, so they reach its contacts) and the list is
/// static.
async fn check(
    conn: &mut PgConnection,
    org_id: Uuid,
    input: &FormInput,
) -> MarketingResult<Checked> {
    let long = |field: &'static str, v: &str, max: usize| -> MarketingResult<String> {
        Ok(text(field, Some(v), max)?.unwrap_or_default())
    };
    let checked = Checked {
        name: required("name", &input.name, 200)?,
        title: required("title", &input.title, 200)?,
        intro: long("intro", &input.intro, 4000)?,
        consent_text: required("consentText", &input.consent_text, 2000)?,
        thanks: long("thanks", &input.thanks, 2000)?,
    };
    let inside = async |conn: &mut PgConnection, other: Uuid| -> MarketingResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT (SELECT path FROM organizations WHERE id = $1) \
                 <@ (SELECT path FROM organizations WHERE id = $2)",
        )
        .bind(org_id)
        .bind(other)
        .fetch_one(conn)
        .await?)
    };
    if let Some(list_id) = input.list_id {
        let list = lists::get(&mut *conn, list_id)
            .await
            .map_err(|_| MarketingError::Invalid("listId", "not a list here".into()))?;
        if list.kind != lists::Kind::Static {
            return invalid(
                "listId",
                "a static list: a dynamic list's contacts come from its filter",
            );
        }
        if !inside(&mut *conn, list.org_id).await? {
            return invalid("listId", "the list doesn't reach this form's organization");
        }
    }
    if let Some(campaign_id) = input.campaign_id {
        let campaign = crate::campaigns::get(&mut *conn, campaign_id)
            .await
            .map_err(|_| MarketingError::Invalid("campaignId", "not a campaign here".into()))?;
        if !inside(&mut *conn, campaign.org_id).await? {
            return invalid(
                "campaignId",
                "the campaign doesn't reach this form's organization",
            );
        }
    }
    Ok(checked)
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &FormInput,
) -> MarketingResult<Form> {
    let c = check(&mut *conn, org_id, input).await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO marketing_signup_forms (id, org_id, name, slug, title, intro, consent_text, \
            ask_company, confirm, list_id, campaign_id, thanks, active, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
    )
    .bind(id)
    .bind(org_id)
    .bind(&c.name)
    .bind(random(16))
    .bind(&c.title)
    .bind(&c.intro)
    .bind(&c.consent_text)
    .bind(input.ask_company)
    .bind(input.confirm)
    .bind(input.list_id)
    .bind(input.campaign_id)
    .bind(&c.thanks)
    .bind(input.active)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.form_created")
            .org(org_id)
            .target("marketing_form", id)
            .details(json!({ "name": c.name })),
    )
    .await?;
    get(conn, id).await
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &FormInput,
) -> MarketingResult<Form> {
    let before = get(&mut *conn, id).await?;
    let c = check(&mut *conn, before.org_id, input).await?;
    let done = sqlx::query(
        "UPDATE marketing_signup_forms SET name = $3, title = $4, intro = $5, consent_text = $6, \
            ask_company = $7, confirm = $8, list_id = $9, campaign_id = $10, thanks = $11, \
            active = $12, version = version + 1, updated_at = now() \
          WHERE id = $1 AND version = $2",
    )
    .bind(id)
    .bind(input.version.unwrap_or(-1))
    .bind(&c.name)
    .bind(&c.title)
    .bind(&c.intro)
    .bind(&c.consent_text)
    .bind(input.ask_company)
    .bind(input.confirm)
    .bind(input.list_id)
    .bind(input.campaign_id)
    .bind(&c.thanks)
    .bind(input.active)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(MarketingError::VersionConflict);
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.form_changed")
            .org(before.org_id)
            .target("marketing_form", id)
            .details(json!({ "name": c.name, "active": input.active })),
    )
    .await?;
    get(conn, id).await
}

/// Deletes a form and its sign-up records. Consent already recorded on
/// contacts stays (with its history).
pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> MarketingResult<()> {
    let before = get(&mut *conn, id).await?;
    sqlx::query("DELETE FROM marketing_signup_forms WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.form_deleted")
            .org(before.org_id)
            .target("marketing_form", id)
            .details(json!({ "name": before.name })),
    )
    .await?;
    Ok(())
}

/// A form's latest sign-ups, newest first.
pub async fn signups(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Vec<Signup>> {
    get(&mut *conn, id).await?;
    Ok(sqlx::query_as(
        "SELECT id, email, first_name, last_name, company, consent_text, ip, user_agent, \
                CASE WHEN status = 'pending' AND created_at < now() - interval '7 days' \
                     THEN 'expired' ELSE status END AS status, \
                contact_ids, created_at, confirmed_at \
           FROM marketing_signups WHERE form_id = $1 ORDER BY created_at DESC LIMIT 500",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

// ---------- the public side ----------

/// What someone filled in.
#[derive(Debug, Clone, Default)]
pub struct Submission {
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub company: String,
    /// They ticked the consent box.
    pub agreed: bool,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

/// What happened to a sign-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Submitted {
    /// Email this confirmation token to the address.
    Confirm { token: String, email: String },
    /// Already waiting for confirmation (sent in the last hour): nothing
    /// sent again.
    Waiting,
    /// Recorded.
    Done,
}

const CONFIRM_PREFIX: &str = "hxs_";

fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

/// Records a sign-up on a form (run in system scope). Field errors are
/// `Invalid`.
pub async fn submit(
    conn: &mut PgConnection,
    form: &Form,
    s: &Submission,
) -> MarketingResult<Submitted> {
    let email = normalize_email(&s.email)
        .ok_or_else(|| MarketingError::Invalid("email", "an email address".into()))?;
    let first_name = text("firstName", Some(&s.first_name), 100)?.unwrap_or_default();
    let last_name = text("lastName", Some(&s.last_name), 100)?.unwrap_or_default();
    let company = if form.ask_company {
        text("company", Some(&s.company), 200)?.unwrap_or_default()
    } else {
        String::new()
    };
    if !s.agreed {
        return invalid("consent", "tick the box to agree");
    }
    if form.confirm {
        let waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM marketing_signups WHERE form_id = $1 AND email = $2 \
               AND status = 'pending' AND created_at > now() - interval '1 hour')",
        )
        .bind(form.id)
        .bind(&email)
        .fetch_one(&mut *conn)
        .await?;
        if waiting {
            return Ok(Submitted::Waiting);
        }
    }
    let token = form
        .confirm
        .then(|| format!("{CONFIRM_PREFIX}{}", random(32)));
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO marketing_signups (id, form_id, org_id, email, first_name, last_name, company, \
            consent_text, ip, user_agent, status, token_hash) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id)
    .bind(form.id)
    .bind(form.org_id)
    .bind(&email)
    .bind(&first_name)
    .bind(&last_name)
    .bind(&company)
    .bind(&form.consent_text)
    .bind(s.ip.as_deref())
    .bind(s.user_agent.as_deref().map(|u| u.chars().take(500).collect::<String>()))
    .bind(if token.is_some() { "pending" } else { "confirmed" })
    .bind(token.as_deref().map(hash))
    .execute(&mut *conn)
    .await?;
    if let Some(token) = token {
        return Ok(Submitted::Confirm { token, email });
    }
    record(conn, form, id).await?;
    Ok(Submitted::Done)
}

/// A pending sign-up by its confirmation token (system scope): its form,
/// and the address, masked.
pub async fn pending(
    conn: &mut PgConnection,
    token: &str,
) -> MarketingResult<Option<(Form, Uuid, String)>> {
    if !token.starts_with(CONFIRM_PREFIX) || token.len() > 100 {
        return Ok(None);
    }
    let row: Option<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT id, form_id, email FROM marketing_signups \
          WHERE token_hash = $1 AND status = 'pending' AND created_at > now() - interval '7 days'",
    )
    .bind(hash(token))
    .fetch_optional(&mut *conn)
    .await?;
    let Some((id, form_id, email)) = row else {
        return Ok(None);
    };
    let form = get(&mut *conn, form_id).await?;
    Ok(Some((form, id, mask(&email))))
}

/// Confirms a pending sign-up (system scope): records the consent.
pub async fn confirm(conn: &mut PgConnection, form: &Form, signup: Uuid) -> MarketingResult<()> {
    let done = sqlx::query(
        "UPDATE marketing_signups SET status = 'confirmed', confirmed_at = now(), token_hash = NULL \
          WHERE id = $1 AND status = 'pending'",
    )
    .bind(signup)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() > 0 {
        record(conn, form, signup).await?;
    }
    Ok(())
}

/// `a•••@example.com`.
pub fn mask(email: &str) -> String {
    match email.split_once('@') {
        Some((local, domain)) => {
            let first: String = local.chars().take(1).collect();
            format!("{first}•••@{domain}")
        }
        None => "•••".into(),
    }
}

/// The contacts a sign-up is for: those with the address in the form's
/// organization or below, or a new one there.
async fn contacts_for(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    form: &Form,
    email: &str,
    first_name: &str,
    last_name: &str,
) -> MarketingResult<Vec<Uuid>> {
    let mut contacts: Vec<Uuid> = sqlx::query_scalar(
        "SELECT c.id FROM crm_contacts c JOIN organizations g ON g.id = c.org_id \
          WHERE lower(c.email) = $1 AND c.archived_at IS NULL \
            AND g.path <@ (SELECT t.path FROM organizations t WHERE t.id = $2) \
          ORDER BY c.created_at LIMIT 50",
    )
    .bind(email)
    .bind(form.org_id)
    .fetch_all(&mut *conn)
    .await?;
    if contacts.is_empty() {
        let input = huxley_crm::contacts::ContactInput {
            first_name: first_name.to_owned(),
            last_name: if last_name.is_empty() && first_name.is_empty() {
                email.split('@').next().unwrap_or_default().to_owned()
            } else {
                last_name.to_owned()
            },
            email: Some(email.to_owned()),
            phone: None,
            mobile: None,
            job_title: None,
            external_ids: None,
            site_id: None,
            version: None,
        };
        let contact = huxley_crm::contacts::create(&mut *conn, ctx, form.org_id, &input)
            .await
            .map_err(|e| match e {
                huxley_crm::CrmError::Sqlx(e) => MarketingError::Sqlx(e),
                huxley_crm::CrmError::Db(e) => MarketingError::Db(e),
                other => MarketingError::Invalid("email", other.to_string()),
            })?;
        contacts.push(contact.id);
    }
    Ok(contacts)
}

/// Records a confirmed sign-up's consent on contacts, and the list and
/// campaign.
async fn record(conn: &mut PgConnection, form: &Form, signup: Uuid) -> MarketingResult<()> {
    let (email, first_name, last_name, company, confirmed_at): (
        String,
        String,
        String,
        String,
        Option<OffsetDateTime>,
    ) = sqlx::query_as(
        "SELECT email, first_name, last_name, company, coalesce(confirmed_at, created_at) \
           FROM marketing_signups WHERE id = $1",
    )
    .bind(signup)
    .fetch_one(&mut *conn)
    .await?;
    let ctx = RequestContext::system(Via::System);
    let contacts = contacts_for(&mut *conn, &ctx, form, &email, &first_name, &last_name).await?;
    let when = confirmed_at.map_or_else(String::new, |t| {
        t.format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default()
    });
    let mut note = format!("Sign-up form \"{}\", {when}", form.name);
    if !company.is_empty() {
        let _ = write!(note, " ({company})");
    }
    let note: String = note.chars().take(500).collect();
    for contact in &contacts {
        consent::set(
            &mut *conn,
            &ctx,
            *contact,
            &ConsentInput {
                status: Some(ConsentStatus::OptedIn),
                source: Some(ConsentSource::Form),
                note: Some(note.clone()),
            },
        )
        .await?;
    }
    if let Some(list_id) = form.list_id
        && lists::get(&mut *conn, list_id).await.is_ok()
    {
        lists::add(&mut *conn, &ctx, list_id, &contacts).await?;
    }
    if let Some(campaign_id) = form.campaign_id
        && crate::campaigns::get(&mut *conn, campaign_id).await.is_ok()
    {
        members::add(
            &mut *conn,
            &ctx,
            campaign_id,
            &AddMembers {
                contact_ids: contacts.clone(),
                list_id: None,
            },
        )
        .await?;
        members::apply_status(
            &mut *conn,
            campaign_id,
            &contacts,
            MemberStatus::Registered,
            None,
        )
        .await?;
    }
    sqlx::query("UPDATE marketing_signups SET contact_ids = $2 WHERE id = $1")
        .bind(signup)
        .bind(&contacts)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        &ctx,
        AuditRecord::new("marketing.signup_recorded")
            .org(form.org_id)
            .target("marketing_form", form.id)
            .details(json!({ "signup": signup, "contacts": contacts.len() })),
    )
    .await?;
    // For workflows (sc-333): the form's own list, campaign and consent
    // are recorded above; anything more (a lead, a welcome email) is a
    // workflow's.
    huxley_db::outbox::emit(
        &mut *conn,
        huxley_db::outbox::DomainEvent {
            event_type: "marketing.signup.confirmed",
            org_id: Some(form.org_id),
            subject_type: "marketing_signup",
            subject_id: signup,
            payload: json!({
                "signupId": signup, "formId": form.id, "formName": form.name,
                "listId": form.list_id, "campaignId": form.campaign_id,
                "contactIds": contacts, "email": email, "firstName": first_name,
                "lastName": last_name, "company": company,
            }),
        },
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_masks() {
        assert!(valid_slug(&random(16)));
        assert!(!valid_slug("short"));
        assert!(!valid_slug("has spaces in it, quite a few"));
        assert_eq!(mask("ada@example.com"), "a•••@example.com");
    }
}
