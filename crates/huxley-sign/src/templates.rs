//! Templates (ADR-136): a document with roles ("Client", "Account
//! Manager") and fields per role. Using one makes a draft with the roles
//! filled by real people.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use sqlx::types::Json as SqlJson;
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::envelopes::{
    self, Document, Envelope, FieldInput, FieldKind, NewEnvelope, RecipientInput, Role, Source,
};
use crate::pdf::PageSize;
use crate::{SignError, SignResult, invalid};

/// A file name safe to show and to send as a download name.
pub fn file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let clean: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | '<' | '>' | ':' | '|' | '?' | '*'))
        .take(200)
        .collect();
    let clean = clean.trim().to_owned();
    if clean.is_empty() {
        "document.pdf".into()
    } else if clean.to_lowercase().ends_with(".pdf") {
        clean
    } else {
        format!("{clean}.pdf")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
#[schema(as = SignTemplateRole)]
pub struct TemplateRole {
    /// Short and stable, e.g. `client`.
    pub key: String,
    pub name: String,
    #[serde(default = "one")]
    pub step: i32,
    /// Gets a copy instead of signing.
    #[serde(default)]
    pub cc: bool,
}

fn one() -> i32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
#[schema(as = SignTemplateField)]
pub struct TemplateField {
    pub role: String,
    pub kind: FieldKind,
    pub page: i32,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default = "yes")]
    pub required: bool,
    #[serde(default)]
    pub label: String,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = SignTemplate)]
pub struct Template {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub name: String,
    pub description: String,
    pub document_name: String,
    #[serde(skip)]
    pub document_key: String,
    pub document_sha256: String,
    #[schema(value_type = Vec<PageSize>)]
    pub pages: SqlJson<Vec<PageSize>>,
    #[schema(value_type = Vec<TemplateRole>)]
    pub roles: SqlJson<Vec<TemplateRole>>,
    #[schema(value_type = Vec<TemplateField>)]
    pub fields: SqlJson<Vec<TemplateField>>,
    pub title: String,
    pub message: String,
    pub require_code: bool,
    pub reminder_days: Option<i32>,
    pub expiry_days: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

const SELECT: &str = "SELECT t.id, t.org_id, o.name AS org_name, t.name, t.description, t.document_name, \
    t.document_key, t.document_sha256, t.pages, t.roles, t.fields, t.title, t.message, t.require_code, \
    t.reminder_days, t.expiry_days, t.created_at, t.updated_at \
    FROM sign_templates t JOIN organizations o ON o.id = t.org_id";

/// Templates in scope.
///
/// # Errors
/// Database errors.
pub async fn list(conn: &mut PgConnection) -> SignResult<Vec<Template>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY lower(t.name), t.id"
    )))
    .fetch_all(conn)
    .await?)
}

/// A template.
///
/// # Errors
/// `NotFound`, or database errors.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> SignResult<Template> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE t.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(SignError::NotFound)
}

fn name(n: &str) -> SignResult<String> {
    let n = n.trim();
    if n.is_empty() || n.chars().count() > 200 {
        return Err(invalid("name", "give it a name of up to 200 characters"));
    }
    Ok(n.to_owned())
}

/// Creates a template from an uploaded document (no roles yet).
///
/// # Errors
/// Invalid input or database errors.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    template_name: &str,
    document: &Document,
) -> SignResult<Template> {
    let n = name(template_name)?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO sign_templates (id, org_id, name, document_name, document_key, document_sha256, pages, \
         roles, title, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
    )
    .bind(id)
    .bind(org_id)
    .bind(&n)
    .bind(file_name(&document.name))
    .bind(&document.key)
    .bind(&document.sha256)
    .bind(SqlJson(&document.pages))
    .bind(SqlJson(vec![TemplateRole {
        key: "signer".into(),
        name: "Signer".into(),
        step: 1,
        cc: false,
    }]))
    .bind(&n)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sign_template.created")
            .org(org_id)
            .target("sign_template", id)
            .details(json!({"name": n})),
    )
    .await?;
    get(conn, id).await
}

/// A template's editable parts.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SignTemplateInput)]
pub struct TemplateInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub roles: Vec<TemplateRole>,
    pub fields: Vec<TemplateField>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub require_code: bool,
    pub reminder_days: Option<i32>,
    pub expiry_days: Option<i32>,
}

/// Saves a template's roles, fields and defaults.
///
/// # Errors
/// Invalid input or database errors.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: TemplateInput,
) -> SignResult<Template> {
    let t = get(conn, id).await?;
    let n = name(&input.name)?;
    if input.description.chars().count() > 2000
        || input.message.chars().count() > 4000
        || input.title.chars().count() > 200
    {
        return Err(invalid("description", "too long"));
    }
    if input.roles.is_empty() || input.roles.len() > 20 {
        return Err(invalid("roles", "give 1 to 20 roles"));
    }
    let mut keys = std::collections::HashSet::new();
    for r in &input.roles {
        let ok_key = !r.key.is_empty()
            && r.key.len() <= 40
            && r.key
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        if !ok_key || !keys.insert(r.key.clone()) {
            return Err(invalid(
                "roles",
                "each role needs its own key (lowercase letters, digits, - and _)",
            ));
        }
        if r.name.trim().is_empty() || r.name.chars().count() > 100 || !(1..=20).contains(&r.step) {
            return Err(invalid(
                "roles",
                "each role needs a name and a step from 1 to 20",
            ));
        }
    }
    if input.fields.len() > 500 {
        return Err(invalid("fields", "at most 500 fields"));
    }
    for f in &input.fields {
        let role = input.roles.iter().find(|r| r.key == f.role);
        if role.is_none_or(|r| r.cc) {
            return Err(invalid("fields", "each field belongs to a signing role"));
        }
        envelopes::check_field(
            f.kind,
            f.page,
            f.x,
            f.y,
            f.width,
            f.height,
            &f.label,
            t.pages.0.len(),
        )?;
    }
    if input.reminder_days.is_some_and(|d| !(1..=30).contains(&d))
        || input.expiry_days.is_some_and(|d| !(1..=365).contains(&d))
    {
        return Err(invalid(
            "reminderDays",
            "remind every 1 to 30 days; expire after 1 to 365",
        ));
    }
    sqlx::query(
        "UPDATE sign_templates SET name = $2, description = $3, roles = $4, fields = $5, title = $6, message = $7, \
         require_code = $8, reminder_days = $9, expiry_days = $10, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&n)
    .bind(input.description.trim())
    .bind(SqlJson(&input.roles))
    .bind(SqlJson(&input.fields))
    .bind(input.title.trim())
    .bind(input.message.trim())
    .bind(input.require_code)
    .bind(input.reminder_days)
    .bind(input.expiry_days)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sign_template.updated")
            .org(t.org_id)
            .target("sign_template", id)
            .details(json!({"name": n})),
    )
    .await?;
    get(conn, id).await
}

/// Deletes a template. Returns its document's key when nothing else uses
/// it.
///
/// # Errors
/// Database errors.
pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> SignResult<Option<String>> {
    let t = get(conn, id).await?;
    sqlx::query("DELETE FROM sign_templates WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sign_template.deleted")
            .org(t.org_id)
            .target("sign_template", id)
            .details(json!({"name": t.name})),
    )
    .await?;
    let used: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sign_envelopes WHERE document_key = $1) \
         OR EXISTS (SELECT 1 FROM sign_templates WHERE document_key = $1)",
    )
    .bind(&t.document_key)
    .fetch_one(&mut *conn)
    .await?;
    Ok((!used).then_some(t.document_key))
}

/// Who takes a role.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SignRoleFill)]
pub struct RoleFill {
    pub role: String,
    pub user_id: Option<Uuid>,
    pub contact_id: Option<Uuid>,
    pub name: Option<String>,
    pub email: Option<String>,
}

/// Using a template.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = UseSignTemplate)]
pub struct UseTemplate {
    /// The organization the envelope is for.
    pub org_id: Uuid,
    pub title: Option<String>,
    pub message: Option<String>,
    pub roles: Vec<RoleFill>,
}

/// Makes a draft from a template, with each role filled.
///
/// # Errors
/// A role isn't filled, invalid input, or database errors.
pub async fn use_template(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: UseTemplate,
) -> SignResult<Envelope> {
    let t = get(conn, id).await?;
    let env = envelopes::create(
        conn,
        ctx,
        NewEnvelope {
            org_id: input.org_id,
            title: input
                .title
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    if t.title.is_empty() {
                        t.name.clone()
                    } else {
                        t.title.clone()
                    }
                }),
            message: input.message.unwrap_or_else(|| t.message.clone()),
            source: Source::Template,
            source_id: Some(t.id),
            source_revision: None,
            source_data: json!({}),
            template_id: Some(t.id),
            document: Document {
                name: t.document_name.clone(),
                key: t.document_key.clone(),
                sha256: t.document_sha256.clone(),
                pages: t.pages.0.clone(),
                signed: false,
            },
            require_code: Some(t.require_code),
            reminder_days: t.reminder_days,
            expires_at: t
                .expiry_days
                .map(|d| OffsetDateTime::now_utc() + Duration::days(i64::from(d))),
        },
    )
    .await?;
    let mut recipients = Vec::new();
    for role in &t.roles.0 {
        let fill = input
            .roles
            .iter()
            .find(|f| f.role == role.key)
            .ok_or_else(|| invalid("roles", format!("say who is {}", role.name)))?;
        recipients.push(RecipientInput {
            id: None,
            role: if role.cc { Role::Cc } else { Role::Signer },
            step: role.step,
            user_id: fill.user_id,
            contact_id: fill.contact_id,
            name: fill.name.clone(),
            email: fill.email.clone(),
            template_role: Some(role.key.clone()),
        });
    }
    let env = envelopes::set_recipients(conn, env.id, &recipients).await?;
    let fields: Vec<FieldInput> = t
        .fields
        .0
        .iter()
        .filter_map(|f| {
            let r = env
                .recipients
                .iter()
                .find(|r| r.template_role.as_deref() == Some(f.role.as_str()))?;
            Some(FieldInput {
                recipient_id: r.id,
                kind: f.kind,
                page: f.page,
                x: f.x,
                y: f.y,
                width: f.width,
                height: f.height,
                required: f.required,
                label: f.label.clone(),
            })
        })
        .collect();
    envelopes::set_fields(conn, env.id, &fields).await
}

/// Saves an envelope's document, recipients (as roles) and fields as a
/// template.
///
/// # Errors
/// Database errors.
pub async fn from_envelope(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    envelope: Uuid,
    template_name: &str,
) -> SignResult<Template> {
    let env = envelopes::get(conn, envelope).await?;
    let t = create(
        conn,
        ctx,
        env.org_id,
        template_name,
        &Document {
            name: env.document_name.clone(),
            key: env.document_key.clone().ok_or(SignError::NotFound)?,
            sha256: env.document_sha256.clone().unwrap_or_default(),
            pages: env.pages.clone(),
            signed: false,
        },
    )
    .await?;
    let roles: Vec<TemplateRole> = env
        .recipients
        .iter()
        .enumerate()
        .map(|(i, r)| TemplateRole {
            key: format!("role-{}", i + 1),
            name: format!(
                "{} {}",
                if r.role == Role::Cc { "Copy" } else { "Signer" },
                i + 1
            ),
            step: r.step,
            cc: r.role == Role::Cc,
        })
        .collect();
    let fields = env
        .fields
        .iter()
        .filter_map(|f| {
            let i = env.recipients.iter().position(|r| r.id == f.recipient_id)?;
            Some(TemplateField {
                role: roles[i].key.clone(),
                kind: f.kind,
                page: f.page,
                x: f.x,
                y: f.y,
                width: f.width,
                height: f.height,
                required: f.required,
                label: f.label.clone(),
            })
        })
        .collect();
    let roles = if roles.is_empty() {
        t.roles.0.clone()
    } else {
        roles
    };
    update(
        conn,
        ctx,
        t.id,
        TemplateInput {
            name: t.name.clone(),
            description: String::new(),
            roles,
            fields,
            title: env.title.clone(),
            message: env.message.clone(),
            require_code: env.require_code,
            reminder_days: env.reminder_days,
            expiry_days: None,
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::file_name;

    #[test]
    fn file_names_are_cleaned() {
        assert_eq!(file_name("../../etc/passwd"), "passwd.pdf");
        assert_eq!(file_name("C:\\x\\Contract \"v2\".PDF"), "Contract v2.PDF");
        assert_eq!(file_name(""), "document.pdf");
    }
}
