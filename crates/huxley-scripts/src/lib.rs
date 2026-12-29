//! The script library (design doc §6.9): PowerShell, Python and JavaScript scripts,
//! each with a JSON Schema of its parameters. Like a workflow, a script has
//! a draft; publishing makes it the next immutable version, which is what
//! script steps run (ADR-122). Runners
//! execute them in sandboxes; nothing here runs code. A library at an
//! organization is shared with the organizations below it (`find`).

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

/// Longest source accepted, in bytes.
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    #[error("script not found")]
    NotFound,
    #[error("version not found")]
    VersionNotFound,
    #[error("another script in this organization already has the key {0:?}")]
    KeyTaken(String),
    /// What's wrong, and where: `(field, message)`.
    #[error("{1}")]
    Invalid(String, String),
    #[error("the script is archived")]
    Archived,
    /// The draft changed since it was loaded: the revision it's at now.
    #[error("the draft changed meanwhile (it's at revision {0}): reload it and try again")]
    RevisionConflict(i32),
    /// The draft is the published version: there's nothing to publish.
    #[error("nothing to publish: the draft is version {0}")]
    Unchanged(i32),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub type ScriptResult<T> = Result<T, ScriptError>;

fn invalid(field: &str, message: impl Into<String>) -> ScriptError {
    ScriptError::Invalid(field.to_owned(), message.into())
}

fn db(e: huxley_db::DbError) -> ScriptError {
    match e {
        huxley_db::DbError::Sqlx(e) => ScriptError::Db(e),
        other => ScriptError::Db(sqlx::Error::Protocol(other.to_string())),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "script_language", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// PowerShell 7.
    Pwsh,
    /// Python 3.
    Python,
    /// JavaScript, run with Node.js.
    Javascript,
}

impl Language {
    /// The file extension of its source.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Pwsh => "ps1",
            Self::Python => "py",
            Self::Javascript => "js",
        }
    }
}

/// A secret a script asks for by name: a Huxley Agent run fills
/// it from a vault item, sealed to each device. Approving a version
/// approves its slots' names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ScriptSecretSlot)]
pub struct SecretSlot {
    /// A lowercase letter, then lowercase letters, digits or underscores:
    /// the key in the run's `HUXLEY_SECRETS` file.
    pub name: String,
    /// What to fill it with, for the person running it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The only vault items a run may fill it from (empty: any item the
    /// run's other checks allow). Part of what approving a version
    /// approves. Item IDs belong to one installation, so packs and Git
    /// sync leave them out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_items: Vec<Uuid>,
    /// Filled per client from a signed binding (`{script, slot, client,
    /// item}`), which the provider's approvers or the client's own make
    /// apart from versions. Part of what approving a version approves.
    /// With allowed items too, a client without a binding takes one of
    /// those.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bound: bool,
}

/// The most secret slots a script declares.
pub const MAX_SECRET_SLOTS: usize = 8;
/// The most vault items one slot may be limited to.
pub const MAX_ALLOWED_ITEMS: usize = 20;

/// Slots without their allowed items, for packs and Git sync (vault item
/// IDs mean nothing in another installation).
pub fn portable_slots(slots: &[SecretSlot]) -> Vec<SecretSlot> {
    slots
        .iter()
        .map(|s| SecretSlot {
            allowed_items: Vec::new(),
            ..s.clone()
        })
        .collect()
}

/// `incoming` slots with the allowed items `local` has for a slot of the
/// same name: what installing or syncing a script keeps of the local
/// restrictions.
pub fn keep_allowed_items(incoming: &[SecretSlot], local: &[SecretSlot]) -> Vec<SecretSlot> {
    incoming
        .iter()
        .map(|s| SecretSlot {
            allowed_items: local
                .iter()
                .find(|l| l.name == s.name)
                .map_or_default(|l| l.allowed_items.clone()),
            ..s.clone()
        })
        .collect()
}

/// The slots to store: valid, distinct names; descriptions trimmed.
pub fn secret_slots(given: &[SecretSlot]) -> ScriptResult<Vec<SecretSlot>> {
    if given.len() > MAX_SECRET_SLOTS {
        return Err(invalid(
            "secrets",
            format!("at most {MAX_SECRET_SLOTS} secret slots"),
        ));
    }
    let mut out: Vec<SecretSlot> = Vec::with_capacity(given.len());
    for slot in given {
        let name = slot.name.trim();
        let valid = name.len() <= 64
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !valid {
            return Err(invalid(
                "secrets",
                format!(
                    "{name:?}: a slot's name is a lowercase letter, then lowercase letters, digits or underscores"
                ),
            ));
        }
        if out.iter().any(|s| s.name == name) {
            return Err(invalid("secrets", format!("{name:?} is there twice")));
        }
        let description = slot
            .description
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty());
        if description.is_some_and(|d| d.chars().count() > 500) {
            return Err(invalid(
                "secrets",
                "a slot's description is at most 500 characters",
            ));
        }
        let mut allowed_items = slot.allowed_items.clone();
        allowed_items.sort_unstable();
        allowed_items.dedup();
        if allowed_items.len() > MAX_ALLOWED_ITEMS {
            return Err(invalid(
                "secrets",
                format!("{name:?}: at most {MAX_ALLOWED_ITEMS} allowed vault items"),
            ));
        }
        out.push(SecretSlot {
            name: name.to_owned(),
            description: description.map(str::to_owned),
            allowed_items,
            bound: slot.bound,
        });
    }
    Ok(out)
}

fn slots_json(slots: &[SecretSlot]) -> Json {
    serde_json::to_value(slots).unwrap_or_else(|_| json!([]))
}

/// Slots as stored (a JSON list).
pub fn slots_of(value: &Json) -> Vec<SecretSlot> {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ScriptSummary {
    pub id: Uuid,
    pub org_id: Uuid,
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    pub language: Language,
    /// The published version, which runs (none: never published).
    pub current_version: Option<i32>,
    /// The names of the published version's secret slots.
    pub secret_slots: Vec<String>,
    /// The vault items the published version limits slots to, by slot
    /// name (slots left out take any item).
    #[sqlx(json)]
    #[schema(value_type = std::collections::HashMap<String, Vec<Uuid>>)]
    pub secret_items: std::collections::BTreeMap<String, Vec<Uuid>>,
    /// The published version's slots filled per client from signed
    /// bindings.
    pub bound_secrets: Vec<String>,
    /// The draft's revision, for saving it (it changes with each save).
    pub revision: i32,
    /// The draft differs from the published version (or nothing is).
    pub draft_changed: bool,
    pub archived: bool,
    /// Its folder (none: unfiled).
    pub folder_id: Option<Uuid>,
    /// Its engine project (none: in no project).
    pub project_id: Option<Uuid>,
    /// Installed from a built-in pack: it stays in its System folder.
    pub system: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A script with its published version and its draft.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Script {
    #[serde(flatten)]
    pub summary: ScriptSummary,
    /// The published version's source (none: never published).
    pub source: Option<String>,
    /// The published version's parameters.
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    pub parameters: Option<Json>,
    /// The published version's secret slots.
    pub secrets: Vec<SecretSlot>,
    pub draft: ScriptDraftContent,
}

/// What a script's draft holds.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ScriptDraftContent {
    pub source: String,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub parameters: Json,
    /// The secret slots it declares (Huxley Agent runs fill them from the
    /// vault).
    #[sqlx(json)]
    pub secrets: Vec<SecretSlot>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ScriptVersion {
    pub version: i32,
    pub notes: Option<String>,
    pub created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// The pack this version came from, if it did.
    #[sqlx(json(nullable))]
    pub pack: Option<huxley_db::origin::PackOrigin>,
}

/// A new script.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewScript {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub language: Language,
    pub source: String,
    /// JSON Schema (an object) of its parameters; default: none.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    pub parameters: Option<Json>,
    /// Secret slots a Huxley Agent run fills from the vault; default: none.
    #[serde(default)]
    pub secrets: Vec<SecretSlot>,
}

/// A script's name and description, which change at once (not with the
/// next version).
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptDetails {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// A script's draft.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptDraft {
    /// The revision the edit started from: if the draft has been saved
    /// since, nothing is saved (409).
    pub revision: i32,
    pub source: String,
    /// JSON Schema (an object) of its parameters; default: none.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    pub parameters: Option<Json>,
    /// Secret slots a Huxley Agent run fills from the vault (left out: the
    /// draft's stay as they are).
    #[serde(default)]
    pub secrets: Option<Vec<SecretSlot>>,
}

fn valid_key(key: &str) -> bool {
    key.len() <= 64
        && key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The parameters schema to store: an object schema that compiles.
fn parameters(given: Option<&Json>) -> ScriptResult<Json> {
    let schema = given
        .cloned()
        .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
    if schema["type"] != "object" || !schema["properties"].is_object() {
        return Err(invalid(
            "parameters",
            "an object schema: { type: object, properties: { … } }",
        ));
    }
    if let Err(e) = jsonschema::validator_for(&schema) {
        return Err(invalid(
            "parameters",
            format!("not a valid JSON Schema: {e}"),
        ));
    }
    Ok(schema)
}

fn source(text: &str) -> ScriptResult<()> {
    if text.trim().is_empty() {
        return Err(invalid("source", "is empty"));
    }
    if text.len() > MAX_SOURCE_BYTES {
        return Err(invalid("source", "at most 256 KB"));
    }
    Ok(())
}

const SUMMARY: &str = "id, org_id, key, name, description, language, current_version, \
     ARRAY(SELECT e->>'name' FROM script_versions sv, jsonb_array_elements(sv.secrets) e \
            WHERE sv.script_id = scripts.id AND sv.version = scripts.current_version) AS secret_slots, \
     (SELECT coalesce(jsonb_object_agg(e->>'name', e->'allowedItems'), '{}'::jsonb) \
        FROM script_versions sv, jsonb_array_elements(sv.secrets) e \
       WHERE sv.script_id = scripts.id AND sv.version = scripts.current_version \
         AND jsonb_array_length(coalesce(e->'allowedItems', '[]'::jsonb)) > 0) AS secret_items, \
     ARRAY(SELECT e->>'name' FROM script_versions sv, jsonb_array_elements(sv.secrets) e \
            WHERE sv.script_id = scripts.id AND sv.version = scripts.current_version \
              AND (e->>'bound')::boolean IS TRUE ORDER BY 1) AS bound_secrets, \
     revision, \
     (current_version IS NULL OR NOT EXISTS (SELECT 1 FROM script_versions v \
       WHERE v.script_id = scripts.id AND v.version = scripts.current_version \
         AND v.source = scripts.draft_source AND v.parameters = scripts.draft_parameters \
         AND v.secrets = scripts.draft_secrets)) \
       AS draft_changed, \
     archived, folder_id, project_id, system, updated_at";

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &NewScript,
) -> ScriptResult<Script> {
    if !valid_key(&input.key) {
        return Err(invalid(
            "key",
            "lowercase letters, digits and hyphens, starting with a letter",
        ));
    }
    if input.name.trim().is_empty() || input.name.chars().count() > 200 {
        return Err(invalid("name", "1 to 200 characters"));
    }
    source(&input.source)?;
    let params = parameters(input.parameters.as_ref())?;
    let slots = secret_slots(&input.secrets)?;
    let id = huxley_core::new_id();
    let inserted = sqlx::query(
        "INSERT INTO scripts (id, org_id, key, name, description, language, draft_source, \
                draft_parameters, created_by, draft_secrets) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) ON CONFLICT (org_id, key) DO NOTHING",
    )
    .bind(id)
    .bind(org_id)
    .bind(&input.key)
    .bind(input.name.trim())
    .bind(&input.description)
    .bind(input.language)
    .bind(&input.source)
    .bind(&params)
    .bind(ctx.actor.id())
    .bind(slots_json(&slots))
    .execute(&mut *conn)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(ScriptError::KeyTaken(input.key.clone()));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("script.created")
            .org(org_id)
            .target("script", id)
            .details(json!({ "key": input.key, "language": input.language })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

/// Saves the draft, if it's still at `revision`. Nothing is published.
pub async fn save_draft(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ScriptDraft,
) -> ScriptResult<Script> {
    source(&input.source)?;
    let params = parameters(input.parameters.as_ref())?;
    let slots = input.secrets.as_deref().map(secret_slots).transpose()?;
    let script = summary(&mut *conn, id).await?;
    if script.archived {
        return Err(ScriptError::Archived);
    }
    let saved = sqlx::query(
        "UPDATE scripts SET draft_source = $3, draft_parameters = $4, \
                draft_secrets = coalesce($5, draft_secrets), revision = revision + 1, \
                updated_at = now() \
          WHERE id = $1 AND revision = $2",
    )
    .bind(id)
    .bind(input.revision)
    .bind(&input.source)
    .bind(&params)
    .bind(slots.as_deref().map(slots_json))
    .execute(&mut *conn)
    .await?;
    if saved.rows_affected() == 0 {
        return Err(ScriptError::RevisionConflict(script.revision));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("script.draft_saved")
            .org(script.org_id)
            .target("script", id)
            .details(json!({ "revision": input.revision + 1 })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

/// Publishes the draft as the next version, which script steps run from
/// then on. A draft that is the published version is refused.
pub async fn publish(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    notes: Option<&str>,
) -> ScriptResult<Script> {
    let row: Option<(Uuid, Option<i32>, bool, String, Json, Json)> = sqlx::query_as(
        "SELECT org_id, current_version, archived, draft_source, draft_parameters, draft_secrets \
           FROM scripts WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (org_id, current, archived, draft_source, draft_parameters, draft_secrets) =
        row.ok_or(ScriptError::NotFound)?;
    if archived {
        return Err(ScriptError::Archived);
    }
    source(&draft_source)?;
    if let Some(current) = current
        && version_source(&mut *conn, id, current).await?
            == (draft_source.clone(), draft_parameters.clone())
        && version_secrets(&mut *conn, id, current).await? == slots_of(&draft_secrets)
    {
        return Err(ScriptError::Unchanged(current));
    }
    let version = current.unwrap_or(0) + 1;
    sqlx::query(
        "INSERT INTO script_versions (script_id, version, org_id, source, parameters, notes, \
                created_by, secrets) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(version)
    .bind(org_id)
    .bind(&draft_source)
    .bind(&draft_parameters)
    .bind(notes.map(str::trim).filter(|n| !n.is_empty()))
    .bind(ctx.actor.id())
    .bind(&draft_secrets)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE scripts SET current_version = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(version)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("script.published")
            .org(org_id)
            .target("script", id)
            .details(json!({ "version": version })),
    )
    .await
    .map_err(db)?;
    let script = get(&mut *conn, id).await?;
    // Where the Huxley Agent is set up (a provider above has its root),
    // devices run a version only once approvers sign it: say one waits,
    // for workflows to tell them (sc-333).
    let agents: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM agent_roots r JOIN organizations a ON a.id = r.org_id \
                          JOIN organizations o ON a.path @> o.path WHERE o.id = $1)",
    )
    .bind(org_id)
    .fetch_one(&mut *conn)
    .await?;
    if !agents {
        return Ok(script);
    }
    huxley_db::outbox::emit(
        &mut *conn,
        huxley_db::outbox::DomainEvent {
            event_type: "agent.script_approval_needed",
            org_id: Some(org_id),
            subject_type: "script",
            subject_id: id,
            payload: json!({
                "scriptId": id, "key": script.summary.key, "name": script.summary.name,
                "language": script.summary.language, "version": version,
                "publishedById": ctx.actor.id(), "link": format!("/scripts/{id}"),
            }),
        },
    )
    .await
    .map_err(db)?;
    Ok(script)
}

/// Makes `source` and `parameters` the draft and publishes them, unless
/// they're the published version already (packs and file sync, which carry
/// published scripts).
pub async fn publish_content(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    source: &str,
    params: Option<&Json>,
    secrets: &[SecretSlot],
    notes: Option<&str>,
) -> ScriptResult<Script> {
    let script = get(&mut *conn, id).await?;
    let wanted = parameters(params)?;
    // Allowed vault items are this installation's own: the incoming slots
    // keep the published version's, by slot name.
    let slots = secret_slots(&keep_allowed_items(
        &portable_slots(secrets),
        &script.secrets,
    ))?;
    if script.source.as_deref() == Some(source)
        && script.parameters.as_ref() == Some(&wanted)
        && script.secrets == slots
    {
        return Ok(script);
    }
    let draft = ScriptDraft {
        revision: script.summary.revision,
        source: source.to_owned(),
        parameters: Some(wanted),
        secrets: Some(slots),
    };
    save_draft(&mut *conn, ctx, id, &draft).await?;
    publish(conn, ctx, id, notes).await
}

/// Renames a script, or changes its description (at once: the source and
/// parameters stay as they are).
pub async fn update_details(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ScriptDetails,
) -> ScriptResult<Script> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(invalid("name", "1 to 200 characters"));
    }
    let description = input
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty());
    if description.is_some_and(|d| d.chars().count() > 2000) {
        return Err(invalid("description", "at most 2000 characters"));
    }
    let script = summary(&mut *conn, id).await?;
    sqlx::query("UPDATE scripts SET name = $2, description = $3, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(name)
        .bind(description)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("script.updated")
            .org(script.org_id)
            .target("script", id)
            .details(json!({ "name": name })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

pub async fn set_archived(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    archived: bool,
) -> ScriptResult<Script> {
    let script = get(&mut *conn, id).await?;
    sqlx::query("UPDATE scripts SET archived = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(archived)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(if archived {
            "script.archived"
        } else {
            "script.restored"
        })
        .org(script.summary.org_id)
        .target("script", id),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

/// Deletes a script with its versions. The caller checks first that no
/// workflow runs it.
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> ScriptResult<()> {
    let script = summary(&mut *conn, id).await?;
    sqlx::query("DELETE FROM scripts WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("script.deleted")
            .org(script.org_id)
            .target("script", id)
            .details(json!({ "key": script.key, "name": script.name })),
    )
    .await
    .map_err(db)?;
    Ok(())
}

pub async fn summary(conn: &mut PgConnection, id: Uuid) -> ScriptResult<ScriptSummary> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SUMMARY} FROM scripts WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(ScriptError::NotFound)
}

/// A script with its published version's source and parameters, and its
/// draft.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> ScriptResult<Script> {
    let summary = summary(&mut *conn, id).await?;
    let draft: ScriptDraftContent = sqlx::query_as(
        "SELECT draft_source AS source, draft_parameters AS parameters, draft_secrets AS secrets \
           FROM scripts WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    let (source, parameters, secrets) = match summary.current_version {
        Some(version) => {
            let (source, parameters) = version_source(&mut *conn, id, version).await?;
            let secrets = version_secrets(conn, id, version).await?;
            (Some(source), Some(parameters), secrets)
        }
        None => (None, None, Vec::new()),
    };
    Ok(Script {
        summary,
        source,
        parameters,
        secrets,
        draft,
    })
}

/// One version's secret slots.
pub async fn version_secrets(
    conn: &mut PgConnection,
    id: Uuid,
    version: i32,
) -> ScriptResult<Vec<SecretSlot>> {
    let value: Json = sqlx::query_scalar(
        "SELECT secrets FROM script_versions WHERE script_id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .fetch_optional(conn)
    .await?
    .ok_or(ScriptError::VersionNotFound)?;
    Ok(slots_of(&value))
}

/// One version's source and parameters.
pub async fn version_source(
    conn: &mut PgConnection,
    id: Uuid,
    version: i32,
) -> ScriptResult<(String, Json)> {
    sqlx::query_as(
        "SELECT source, parameters FROM script_versions WHERE script_id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .fetch_optional(conn)
    .await?
    .ok_or(ScriptError::VersionNotFound)
}

pub async fn versions(conn: &mut PgConnection, id: Uuid) -> ScriptResult<Vec<ScriptVersion>> {
    summary(&mut *conn, id).await?;
    Ok(sqlx::query_as(
        "SELECT version, notes, created_by, created_at, pack FROM script_versions \
          WHERE script_id = $1 ORDER BY version DESC",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// Scripts in the caller's scope, by name.
pub async fn list(conn: &mut PgConnection) -> ScriptResult<Vec<ScriptSummary>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SUMMARY} FROM scripts ORDER BY archived, lower(name), id"
    )))
    .fetch_all(conn)
    .await?)
}

/// The script `key` refers to from `org_id`: its own or the nearest
/// organization above it that has one (published, not archived).
pub async fn find(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
) -> ScriptResult<Option<ScriptSummary>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SUMMARY} FROM scripts WHERE id = ( \
           SELECT s.id FROM scripts s JOIN organizations o ON o.id = s.org_id \
            WHERE s.key = $1 AND NOT s.archived AND s.current_version IS NOT NULL \
              AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
            ORDER BY nlevel(o.path) DESC LIMIT 1)"
    )))
    .bind(key)
    .bind(org_id)
    .fetch_optional(conn)
    .await?)
}

/// Checks a script step's inputs against the script's parameter schema.
pub fn check_inputs(parameters: &Json, inputs: &Json) -> Result<(), String> {
    if parameters.as_object().is_none_or(serde_json::Map::is_empty) {
        return Ok(());
    }
    let validator = jsonschema::validator_for(parameters)
        .map_err(|e| format!("the script's parameters aren't a valid schema: {e}"))?;
    let problems: Vec<String> = validator
        .iter_errors(inputs)
        .map(|e| {
            let at = e.instance_path().to_string();
            if at.is_empty() {
                e.to_string()
            } else {
                format!("{at}: {e}")
            }
        })
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_must_be_an_object_schema() {
        assert!(parameters(None).is_ok());
        assert!(
            parameters(Some(
                &json!({ "type": "object", "properties": { "upn": { "type": "string" } } })
            ))
            .is_ok()
        );
        assert!(parameters(Some(&json!({ "type": "string" }))).is_err());
        assert!(source("   ").is_err());
        let schema = json!({ "type": "object", "required": ["upn"],
                             "properties": { "upn": { "type": "string" } } });
        assert!(check_inputs(&schema, &json!({ "upn": "a@b" })).is_ok());
        assert!(check_inputs(&schema, &json!({})).is_err());
        assert!(check_inputs(&json!({}), &json!({ "any": 1 })).is_ok());
        assert!(source(&"x".repeat(MAX_SOURCE_BYTES + 1)).is_err());
    }

    fn slot(name: &str, items: &[Uuid]) -> SecretSlot {
        SecretSlot {
            name: name.into(),
            description: None,
            allowed_items: items.to_vec(),
            bound: false,
        }
    }

    #[test]
    fn allowed_items_are_sorted_distinct_and_capped() {
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        let stored = secret_slots(&[slot("api_key", &[b, a, b])]).unwrap();
        assert_eq!(stored[0].allowed_items, vec![a, b]);
        let many: Vec<Uuid> = (0..=MAX_ALLOWED_ITEMS).map(|_| Uuid::now_v7()).collect();
        assert!(secret_slots(&[slot("api_key", &many)]).is_err());
        // None: left out of the stored JSON, as before restrictions.
        assert_eq!(
            slots_json(&secret_slots(&[slot("api_key", &[])]).unwrap()),
            json!([{ "name": "api_key" }])
        );
    }

    #[test]
    fn packs_carry_no_allowed_items_and_installs_keep_the_local_ones() {
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        let local = [slot("api_key", &[a]), slot("gone", &[b])];
        let exported = portable_slots(&local);
        assert!(exported.iter().all(|s| s.allowed_items.is_empty()));
        // Incoming items are someone else's IDs: dropped; the local
        // restriction stays for a slot of the same name.
        let incoming = portable_slots(&[slot("api_key", &[b]), slot("new", &[a])]);
        let kept = keep_allowed_items(&incoming, &local);
        assert_eq!(kept, vec![slot("api_key", &[a]), slot("new", &[])]);
    }
}
