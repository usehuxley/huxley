//! Forms (design doc §6.8): a JSON Schema of answers, with UI hints, that
//! people fill in. Submitting one starts the published workflows in the
//! form's organization that have a `form` trigger for it; the answers are
//! their inputs, and the runs happen in the organization the form was
//! submitted for.
//!
//! Supported fields (the renderer's subset): strings (with `enum` for a
//! choice, `format: date | date-time | time | email | uri`, `maxLength`,
//! `pattern`), integers and numbers, booleans, and arrays of `enum`
//! strings (several choices). UI hints per field: `widget` (`textarea`,
//! `phone`, `switch`, or `slider` with `step`), `help`, `placeholder`,
//! `show_if` (shown only for certain answers) and `options_from` (choices
//! looked up through a read-only integration action); `order`, the
//! fields' order; and under other names, headers, dividers and callouts
//! (`display`, with `title`, `text`, `tone` and `show_if`), which ask
//! nothing.

mod hints;
mod links;
pub mod portal;

pub use hints::{
    Choice, LookupContext, LookupUser, MAX_CACHE_SECONDS, OptionCache, OptionsFrom, ShowIf,
    cache_seconds, choices_of, options, resolve_inputs, shown,
};
pub use links::{LinkView, SignupFields, TOKEN_PREFIX, create_link, links, open, revoke_link};

/// Who submitted answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submitter {
    /// A signed-in person: runs act as them.
    User(Uuid),
    /// Someone with a public link: runs act as each workflow's run-as
    /// service account (or no one), never as a person.
    Link(Uuid),
    /// A client contact in the portal (their portal account): runs act as
    /// each workflow's run-as account, as for a link.
    Portal(Uuid),
}

impl Submitter {
    /// The submission's `submitted_by`, `link_id` and `portal_account_id`.
    fn columns(self) -> (Option<Uuid>, Option<Uuid>, Option<Uuid>) {
        match self {
            Self::User(user) => (Some(user), None, None),
            Self::Link(link) => (None, Some(link), None),
            Self::Portal(account) => (None, None, Some(account)),
        }
    }
}

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_engine::{Engine, StartRun};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

/// Most fields one form may have.
pub const MAX_FIELDS: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum FormError {
    #[error("form not found")]
    NotFound,
    #[error("another form in this organization already has the key {0:?}")]
    KeyTaken(String),
    /// The definition is wrong: `(where, what)`.
    #[error("{1}")]
    InvalidDefinition(String, String),
    /// The answers don't fit: one problem per field, as `(pointer, message)`.
    #[error("the answers don't fit the form")]
    InvalidAnswers(Vec<(String, String)>),
    #[error("the form is archived")]
    Archived,
    /// Nothing is published yet, so it can't be filled in.
    #[error("the form isn't published yet")]
    NotPublished,
    /// The draft changed since it was loaded: the revision it's at now.
    #[error("the draft changed meanwhile (it's at revision {0}): reload it and try again")]
    RevisionConflict(i32),
    /// The draft is the published version: there's nothing to publish.
    #[error("nothing to publish: the draft is version {0}")]
    Unchanged(i32),
    /// Looking up a field's choices failed.
    #[error("couldn't look up the choices: {0}")]
    Lookup(String),
    #[error(transparent)]
    Engine(#[from] huxley_engine::EngineError),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub type FormResult<T> = Result<T, FormError>;

fn db(e: huxley_db::DbError) -> FormError {
    match e {
        huxley_db::DbError::Sqlx(e) => FormError::Db(e),
        other => FormError::Db(sqlx::Error::Protocol(other.to_string())),
    }
}

// Flags the API shows as they are (portal, archived, system, draft_changed).
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Form {
    pub id: Uuid,
    pub org_id: Uuid,
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    /// The published version's JSON Schema of the answers: what's filled
    /// in (null: never published).
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub schema: Json,
    /// The published version's UI hints: `order`, and per field `widget`,
    /// `help`, `placeholder`.
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub ui: Json,
    /// The published version (none: never published).
    pub current_version: Option<i32>,
    /// The draft's revision, for saving it (it changes with each save).
    pub revision: i32,
    /// The draft differs from the published version (or nothing is).
    pub draft_changed: bool,
    /// The draft's schema and UI hints (ADR-122).
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub draft_schema: Json,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub draft_ui: Json,
    /// Offered as an Action on a `client`, `contact` or `ticket`: run from
    /// that record, its workflows get it as `trigger.context`.
    pub action_for: Option<String>,
    /// Offered to client contacts in the portal, for the form's
    /// organization and those below it.
    pub portal: bool,
    /// Its group in the portal, e.g. "Accounts".
    pub portal_category: Option<String>,
    pub archived: bool,
    /// Its folder (none: unfiled).
    pub folder_id: Option<Uuid>,
    /// Its engine project (none: in no project).
    pub project_id: Option<Uuid>,
    /// Installed from a built-in pack: it stays in its System folder.
    pub system: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

const COLUMNS: &str = "f.id, f.org_id, f.key, f.name, f.description, \
     COALESCE(v.schema, 'null'::jsonb) AS schema, COALESCE(v.ui, '{}'::jsonb) AS ui, \
     f.current_version, f.revision, \
     (v.form_id IS NULL OR v.schema IS DISTINCT FROM f.draft_schema \
       OR v.ui IS DISTINCT FROM f.draft_ui) AS draft_changed, \
     f.draft_schema, f.draft_ui, f.action_for, f.portal, f.portal_category, f.archived, \
     f.folder_id, f.project_id, f.system, f.created_at, f.updated_at";
/// Forms with their published version.
const FROM: &str =
    "forms f LEFT JOIN form_versions v ON v.form_id = f.id AND v.version = f.current_version";

/// A published version.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct FormVersion {
    pub version: i32,
    pub notes: Option<String>,
    pub created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// The pack this version came from, if it did.
    #[sqlx(json(nullable))]
    pub pack: Option<huxley_db::origin::PackOrigin>,
}

/// A form's name, description and where it's offered: these change at
/// once, not with the next version.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FormDetails {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub action_for: Option<String>,
    #[serde(default)]
    pub portal: bool,
    #[serde(default)]
    pub portal_category: Option<String>,
}

/// A form's draft: its fields.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FormDraft {
    /// The revision the edit started from: if the draft has been saved
    /// since, nothing is saved (409).
    pub revision: i32,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub schema: Json,
    #[serde(default)]
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub ui: Json,
}

/// A new form: its details and its first draft.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FormInput {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub schema: Json,
    #[serde(default)]
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub ui: Json,
    /// Offer it as an Action on a `client`, `contact` or `ticket`.
    #[serde(default)]
    pub action_for: Option<String>,
    /// Offer it to client contacts in the portal. It can't look choices up
    /// through an integration.
    #[serde(default)]
    pub portal: bool,
    /// Its group in the portal, e.g. "Accounts".
    #[serde(default)]
    pub portal_category: Option<String>,
}

/// The portal category, trimmed (empty is none), and the portal rules.
fn portal_of(input: &FormInput) -> FormResult<Option<String>> {
    let category = input
        .portal_category
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_owned);
    if category.as_ref().is_some_and(|c| c.chars().count() > 60) {
        return Err(invalid("portalCategory", "at most 60 characters"));
    }
    if input.portal {
        let looks_up = input.schema["properties"].as_object().is_some_and(|p| {
            p.keys()
                .any(|name| hints::options_from(&input.ui, name).is_some())
        });
        if looks_up {
            return Err(invalid(
                "portal",
                "forms that look choices up through an integration can't be offered in the portal",
            ));
        }
    }
    Ok(category)
}

/// Where a form can be offered as an Action.
pub const ACTION_TARGETS: &[&str] = &["client", "contact", "ticket"];

fn action_for(input: &FormInput) -> FormResult<Option<&str>> {
    match input
        .action_for
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
    {
        None => Ok(None),
        Some(a) if ACTION_TARGETS.contains(&a) => Ok(Some(a)),
        Some(_) => Err(invalid("actionFor", "client, contact or ticket")),
    }
}

fn invalid(at: impl Into<String>, message: impl Into<String>) -> FormError {
    FormError::InvalidDefinition(at.into(), message.into())
}

fn valid_key(key: &str) -> bool {
    key.len() <= 64
        && key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Checks a definition: an object schema of supported fields that compiles.
pub fn check(input: &FormInput) -> FormResult<()> {
    if !valid_key(&input.key) {
        return Err(invalid(
            "key",
            "lowercase letters, digits and hyphens, starting with a letter",
        ));
    }
    if input.name.trim().is_empty() || input.name.chars().count() > 200 {
        return Err(invalid("name", "1 to 200 characters"));
    }
    let schema = &input.schema;
    if schema["type"] != "object" {
        return Err(invalid(
            "schema.type",
            "a form's schema is an object (type: object)",
        ));
    }
    let Some(properties) = schema["properties"].as_object() else {
        return Err(invalid(
            "schema.properties",
            "list the form's fields under properties",
        ));
    };
    if properties.len() > MAX_FIELDS {
        return Err(invalid(
            "schema.properties",
            format!("at most {MAX_FIELDS} fields"),
        ));
    }
    for (name, field) in properties {
        let at = format!("schema.properties.{name}");
        let supported = match field["type"].as_str() {
            Some("string" | "integer" | "number" | "boolean") => true,
            Some("array") => {
                field["items"]["type"] == "string"
                    && (field["items"]["enum"].is_array()
                        || hints::options_from(&input.ui, name).is_some())
            }
            _ => false,
        };
        if !supported {
            return Err(invalid(
                at,
                "fields are strings, numbers, integers, booleans, or arrays of choices",
            ));
        }
    }
    if let Err(e) = jsonschema::validator_for(schema) {
        return Err(invalid("schema", format!("not a valid JSON Schema: {e}")));
    }
    if !input.ui.is_null() && !input.ui.is_object() {
        return Err(invalid("ui", "an object of hints"));
    }
    hints::check(schema, &input.ui)
}

fn ui(input: &FormInput) -> Json {
    if input.ui.is_null() {
        json!({})
    } else {
        input.ui.clone()
    }
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &FormInput,
) -> FormResult<Form> {
    check(input)?;
    let action = action_for(input)?;
    let category = portal_of(input)?;
    let id = huxley_core::new_id();
    let inserted = sqlx::query(
        "INSERT INTO forms (id, org_id, key, name, description, draft_schema, draft_ui, created_by, \
            action_for, portal, portal_category) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) ON CONFLICT (org_id, key) DO NOTHING",
    )
    .bind(id)
    .bind(org_id)
    .bind(&input.key)
    .bind(input.name.trim())
    .bind(&input.description)
    .bind(&input.schema)
    .bind(ui(input))
    .bind(ctx.actor.id())
    .bind(action)
    .bind(input.portal)
    .bind(&category)
    .execute(&mut *conn)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(FormError::KeyTaken(input.key.clone()));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("form.created")
            .org(org_id)
            .target("form", id)
            .details(json!({ "key": input.key })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

/// A form's details with a schema and UI hints, to check them together.
fn combined(form: &Form, details: Option<&FormDetails>, schema: &Json, ui: &Json) -> FormInput {
    FormInput {
        key: form.key.clone(),
        name: details.map_or_else(|| form.name.clone(), |d| d.name.clone()),
        description: details.map_or_else(|| form.description.clone(), |d| d.description.clone()),
        schema: schema.clone(),
        ui: ui.clone(),
        action_for: details.map_or_else(|| form.action_for.clone(), |d| d.action_for.clone()),
        portal: details.map_or(form.portal, |d| d.portal),
        portal_category: details.map_or_else(
            || form.portal_category.clone(),
            |d| d.portal_category.clone(),
        ),
    }
}

/// Changes a form's name, description and where it's offered, at once.
/// Offering it in the portal must suit its draft and its published fields.
pub async fn update_details(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    details: &FormDetails,
) -> FormResult<Form> {
    let current = get(&mut *conn, id).await?;
    let draft = combined(
        &current,
        Some(details),
        &current.draft_schema,
        &current.draft_ui,
    );
    if draft.name.trim().is_empty() || draft.name.chars().count() > 200 {
        return Err(invalid("name", "1 to 200 characters"));
    }
    let action = action_for(&draft)?.map(str::to_owned);
    let category = portal_of(&draft)?;
    if current.current_version.is_some() {
        portal_of(&combined(
            &current,
            Some(details),
            &current.schema,
            &current.ui,
        ))?;
    }
    sqlx::query(
        "UPDATE forms SET name = $2, description = $3, action_for = $4, portal = $5, \
                portal_category = $6, updated_at = now() \
          WHERE id = $1",
    )
    .bind(id)
    .bind(details.name.trim())
    .bind(&details.description)
    .bind(action)
    .bind(details.portal)
    .bind(&category)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("form.updated")
            .org(current.org_id)
            .target("form", id),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

/// Saves the draft fields, if the draft is still at `revision`. Nothing is
/// published; what's filled in stays the published version.
pub async fn save_draft(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    draft: &FormDraft,
) -> FormResult<Form> {
    let current = get(&mut *conn, id).await?;
    if current.archived {
        return Err(FormError::Archived);
    }
    let ui = if draft.ui.is_null() {
        json!({})
    } else {
        draft.ui.clone()
    };
    let input = combined(&current, None, &draft.schema, &ui);
    check(&input)?;
    portal_of(&input)?;
    let saved = sqlx::query(
        "UPDATE forms SET draft_schema = $3, draft_ui = $4, revision = revision + 1, \
                updated_at = now() \
          WHERE id = $1 AND revision = $2",
    )
    .bind(id)
    .bind(draft.revision)
    .bind(&draft.schema)
    .bind(&ui)
    .execute(&mut *conn)
    .await?;
    if saved.rows_affected() == 0 {
        return Err(FormError::RevisionConflict(current.revision));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("form.draft_saved")
            .org(current.org_id)
            .target("form", id)
            .details(json!({ "revision": draft.revision + 1 })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

/// Publishes the draft fields as the next version: what's filled in (in
/// the app, the portal and through public links) from then on.
pub async fn publish(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    notes: Option<&str>,
) -> FormResult<Form> {
    sqlx::query("SELECT 1 FROM forms WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(FormError::NotFound)?;
    let current = get(&mut *conn, id).await?;
    if current.archived {
        return Err(FormError::Archived);
    }
    if let Some(version) = current.current_version
        && !current.draft_changed
    {
        return Err(FormError::Unchanged(version));
    }
    let input = combined(&current, None, &current.draft_schema, &current.draft_ui);
    check(&input)?;
    portal_of(&input)?;
    let public: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM form_links WHERE form_id = $1 AND revoked_at IS NULL \
                          AND (expires_at IS NULL OR expires_at > now()))",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    if public {
        let proposed = Form {
            schema: current.draft_schema.clone(),
            ui: current.draft_ui.clone(),
            ..current.clone()
        };
        links::refuse_lookups(&proposed).map_err(|_| {
            invalid(
                "ui",
                "this form has public links, so it can't look choices up through an integration (revoke them first)",
            )
        })?;
    }
    let version = current.current_version.unwrap_or(0) + 1;
    sqlx::query(
        "INSERT INTO form_versions (form_id, version, org_id, schema, ui, notes, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(version)
    .bind(current.org_id)
    .bind(&current.draft_schema)
    .bind(&current.draft_ui)
    .bind(notes.map(str::trim).filter(|n| !n.is_empty()))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE forms SET current_version = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(version)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("form.published")
            .org(current.org_id)
            .target("form", id)
            .details(json!({ "version": version })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

/// Makes `schema` and `ui` the draft and publishes them, unless they're the
/// published version already (packs, templates and file sync, which carry
/// finished forms).
pub async fn publish_content(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    schema: &Json,
    ui: &Json,
    notes: Option<&str>,
) -> FormResult<Form> {
    let current = get(&mut *conn, id).await?;
    let ui = if ui.is_null() { json!({}) } else { ui.clone() };
    if current.current_version.is_some() && &current.schema == schema && current.ui == ui {
        return Ok(current);
    }
    let draft = FormDraft {
        revision: current.revision,
        schema: schema.clone(),
        ui,
    };
    save_draft(&mut *conn, ctx, id, &draft).await?;
    publish(conn, ctx, id, notes).await
}

/// Every published version, newest first.
pub async fn versions(conn: &mut PgConnection, id: Uuid) -> FormResult<Vec<FormVersion>> {
    get(&mut *conn, id).await?;
    Ok(sqlx::query_as(
        "SELECT version, notes, created_by, created_at, pack FROM form_versions \
          WHERE form_id = $1 ORDER BY version DESC",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// One version's schema and UI hints.
pub async fn version_fields(
    conn: &mut PgConnection,
    id: Uuid,
    version: i32,
) -> FormResult<(Json, Json)> {
    sqlx::query_as("SELECT schema, ui FROM form_versions WHERE form_id = $1 AND version = $2")
        .bind(id)
        .bind(version)
        .fetch_optional(conn)
        .await?
        .ok_or(FormError::NotFound)
}

pub async fn set_archived(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    archived: bool,
) -> FormResult<Form> {
    let form = get(&mut *conn, id).await?;
    sqlx::query("UPDATE forms SET archived = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(archived)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(if archived {
            "form.archived"
        } else {
            "form.restored"
        })
        .org(form.org_id)
        .target("form", id),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

/// Deletes a form with its versions, links and submissions. The caller
/// checks first that no workflow starts from it.
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> FormResult<()> {
    let form = get(&mut *conn, id).await?;
    sqlx::query("DELETE FROM forms WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("form.deleted")
            .org(form.org_id)
            .target("form", id)
            .details(json!({ "key": form.key, "name": form.name })),
    )
    .await
    .map_err(db)?;
    Ok(())
}

/// A form with its published version and its draft.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> FormResult<Form> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM {FROM} WHERE f.id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(FormError::NotFound)
}

/// Forms in the caller's scope, by name.
pub async fn list(conn: &mut PgConnection) -> FormResult<Vec<Form>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM {FROM} ORDER BY f.archived, lower(f.name), f.id"
    )))
    .fetch_all(conn)
    .await?)
}

/// Checks answers against a form: one problem per field, with a pointer.
/// Fields that aren't shown (`show_if`) aren't required, and their answers
/// are dropped: returns the answers that count.
pub fn check_answers(form: &Form, answers: &Json) -> FormResult<Json> {
    let (kept, hidden) = hints::shown(form, answers);
    let schema = hints::schema_for(form, &hidden);
    let Ok(validator) = jsonschema::validator_for(&schema) else {
        return Err(invalid("schema", "the form's schema doesn't compile"));
    };
    let problems: Vec<(String, String)> = validator
        .iter_errors(&kept)
        .map(|e| (e.instance_path().to_string(), e.to_string()))
        .collect();
    if problems.is_empty() {
        Ok(kept)
    } else {
        Err(FormError::InvalidAnswers(problems))
    }
}

/// Checks that answers to fields with looked-up choices are among them
/// (looking them up again for `cx`, whose answers are replaced by these;
/// cached choices count). Call before [`submit`], outside a transaction.
pub async fn check_choices(
    engine: &Engine,
    cache: OptionCache<'_>,
    form: &Form,
    answers: &Json,
    cx: &LookupContext,
) -> FormResult<()> {
    let (kept, _) = hints::shown(form, answers);
    let cx = LookupContext {
        answers: kept.clone(),
        ..cx.clone()
    };
    let mut problems = Vec::new();
    for (name, answer) in kept.as_object().into_iter().flatten() {
        if hints::options_from(&form.ui, name).is_none() {
            continue;
        }
        let choices = hints::options(engine, cache, form, name, &cx).await?;
        let given: Vec<&Json> = match answer {
            Json::Array(items) => items.iter().collect(),
            one => vec![one],
        };
        let all_known = given.iter().all(|g| {
            g.as_str()
                .is_some_and(|g| choices.iter().any(|c| c.value == g))
        });
        if !all_known {
            problems.push((format!("/{name}"), "not one of the choices".to_owned()));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(FormError::InvalidAnswers(problems))
    }
}

/// The form's secret (`writeOnly`) fields: password-style answers, kept
/// out of submissions and encrypted in runs.
pub fn secret_fields(form: &Form) -> std::collections::BTreeSet<String> {
    huxley_engine::secret_input_names(&json!({ "spec": { "inputs": form.schema } }))
}

/// Answers with the secret ones replaced by a marker.
fn redacted(answers: &Json, secret: &std::collections::BTreeSet<String>) -> Json {
    let mut out = answers.clone();
    if let Some(object) = out.as_object_mut() {
        for name in secret {
            if let Some(value) = object.get_mut(name) {
                *value = json!(huxley_expr::REDACTED);
            }
        }
    }
    out
}

/// Who a submission's run acts as: the person, or (public links) the
/// workflow's run-as account; `Err` if that account can't be used.
async fn actor_for(
    conn: &mut PgConnection,
    by: Submitter,
    workflow_id: Uuid,
) -> FormResult<Result<Option<Uuid>, String>> {
    match by {
        Submitter::User(user) => Ok(Ok(Some(user))),
        Submitter::Link(_) | Submitter::Portal(_) => {
            huxley_workflows::trigger_actor(conn, workflow_id)
                .await
                .map_err(|e| FormError::Db(sqlx::Error::Protocol(e.to_string())))
        }
    }
}

/// What a submission started.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Submitted {
    pub submission_id: Uuid,
    /// The runs it started, one per workflow with a trigger for the form.
    pub runs: Vec<Uuid>,
    /// Workflows that didn't start because the answers don't fit their
    /// inputs (a mismatch between the form and the workflow).
    pub skipped: Vec<String>,
}

/// Submits answers to a form for `org_id` (the form's organization or one
/// below it): starts the runs of the published workflows in the form's
/// organization that have a `form` trigger for it, acting as `user_id`.
/// The caller checks the submitter may submit there; this runs as the
/// system, since the workflows usually live above the submitter's scope.
/// What's submitted: the answers, and (for an Action) the record it was run
/// on, as the workflows' `trigger.context`.
#[derive(Debug, Clone, Default)]
pub struct Submission {
    pub answers: Json,
    pub context: Option<Json>,
}

pub async fn submit(
    conn: &mut PgConnection,
    engine: &Engine,
    ctx: &RequestContext,
    form_id: Uuid,
    org_id: Uuid,
    by: Submitter,
    submission: Submission,
) -> FormResult<Submitted> {
    let Submission { answers, context } = submission;
    let context = context.as_ref();
    let form = get(&mut *conn, form_id).await?;
    if form.archived {
        return Err(FormError::Archived);
    }
    if form.current_version.is_none() {
        return Err(FormError::NotPublished);
    }
    let answers = check_answers(&form, &answers)?;
    let secret_fields = secret_fields(&form);
    if let Submitter::Link(_) | Submitter::Portal(_) = by {
        links::refuse_lookups(&form)?;
    }
    let workflows: Vec<(Uuid, String, i32, Json)> = sqlx::query_as(
        "SELECT w.id, w.name, w.current_version, v.document FROM workflow_triggers t \
           JOIN workflows w ON w.id = t.workflow_id \
           JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version \
          WHERE t.type = 'form' AND t.enabled AND t.config->>'form' = $1 AND w.org_id = $2 \
            AND w.status = 'active' ORDER BY w.name",
    )
    .bind(&form.key)
    .bind(form.org_id)
    .fetch_all(&mut *conn)
    .await?;
    let submission_id = huxley_core::new_id();
    let submitter = by.columns();
    let mut runs = Vec::new();
    let mut skipped = Vec::new();
    for (workflow_id, name, version, document) in workflows {
        if let Err(e) = huxley_workflows::check_inputs(&document, &answers) {
            tracing::warn!(%workflow_id, error = %e, "form submission doesn't fit the workflow's inputs");
            skipped.push(name);
            continue;
        }
        let actor = match actor_for(&mut *conn, by, workflow_id).await? {
            Ok(actor) => actor,
            Err(reason) => {
                tracing::warn!(%workflow_id, %reason, "public form submission not started");
                skipped.push(name);
                continue;
            }
        };
        let run = engine
            .start_run_with_secrets(
                &mut *conn,
                StartRun {
                    org_id,
                    workflow_id: Some(workflow_id),
                    version: Some(version),
                    document: None,
                    trigger_type: "form".into(),
                    trigger: json!({ "form": form.key, "submission": submission_id, "context": context }),
                    inputs: answers.clone(),
                    // As whoever filled the form in, or (public links)
                    // the workflow's run-as account.
                    actor_id: actor,
                },
                &secret_fields,
            )
            .await?;
        runs.push(run);
    }
    sqlx::query(
        "INSERT INTO form_submissions (id, form_id, org_id, submitted_by, link_id, data, run_ids, context, \
            portal_account_id, form_version) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(submission_id)
    .bind(form_id)
    .bind(org_id)
    .bind(submitter.0)
    .bind(submitter.1)
    .bind(redacted(&answers, &secret_fields))
    .bind(&runs)
    .bind(context)
    .bind(submitter.2)
    .bind(form.current_version)
    .execute(&mut *conn)
    .await?;
    if let Submitter::Link(link) = by {
        sqlx::query("UPDATE form_links SET last_used_at = now() WHERE id = $1")
            .bind(link)
            .execute(&mut *conn)
            .await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("form.submitted")
            .org(org_id)
            .target("form", form_id)
            .details(json!({ "submission": submission_id, "runs": runs })),
    )
    .await
    .map_err(db)?;
    Ok(Submitted {
        submission_id,
        runs,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(schema: Json) -> FormInput {
        FormInput {
            key: "new-user".into(),
            name: "New user".into(),
            description: None,
            schema,
            ui: json!({}),
            action_for: None,
            portal: false,
            portal_category: None,
        }
    }

    #[test]
    fn a_form_with_nothing_required_takes_answers() {
        // A schema with no `required` list: submitting once failed with
        // "doesn't compile".
        let form = Form {
            id: Uuid::nil(),
            org_id: Uuid::nil(),
            key: "f".into(),
            name: "F".into(),
            description: None,
            schema: json!({ "type": "object", "properties": { "reason": { "type": "string" } } }),
            ui: json!({}),
            current_version: Some(1),
            revision: 1,
            draft_changed: false,
            draft_schema: json!({}),
            draft_ui: json!({}),
            action_for: None,
            portal: false,
            portal_category: None,
            archived: false,
            folder_id: None,
            project_id: None,
            system: false,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        };
        assert_eq!(
            check_answers(&form, &json!({ "reason": "x" })).unwrap(),
            json!({ "reason": "x" })
        );
        assert_eq!(check_answers(&form, &json!({})).unwrap(), json!({}));
    }

    #[test]
    fn definitions_are_checked() {
        let good = json!({
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": { "type": "string", "maxLength": 100 },
                "start": { "type": "string", "format": "date" },
                "seats": { "type": "integer", "minimum": 1 },
                "licenses": { "type": "array", "items": { "type": "string", "enum": ["E3", "E5"] } },
                "manager": { "type": "boolean" }
            }
        });
        assert!(check(&input(good)).is_ok());
        let field = |e: FormError| match e {
            FormError::InvalidDefinition(at, _) => at,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            field(check(&input(json!({ "type": "string" }))).unwrap_err()),
            "schema.type"
        );
        assert_eq!(
            field(
                check(&input(
                    json!({ "type": "object", "properties": { "x": { "type": "object" } } })
                ))
                .unwrap_err()
            ),
            "schema.properties.x"
        );
        let mut bad_key = input(json!({ "type": "object", "properties": {} }));
        bad_key.key = "Bad".into();
        assert_eq!(field(check(&bad_key).unwrap_err()), "key");
    }
}
