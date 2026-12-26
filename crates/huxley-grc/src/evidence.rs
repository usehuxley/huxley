//! Evidence and control tests (ADR-099).
//!
//! - **Evidence** is kept against a control in a program: a file, a link,
//!   a note, or a test result. It's never edited; newer evidence
//!   supersedes older. It can be valid until a date, and
//!   `evidence.expiring` fires ahead of it.
//! - **Control tests** are workflows that check a control and record what
//!   they found with `core.grc.record_test`: the result becomes evidence,
//!   valid for the test's validity period when it passes, and a failure
//!   raises `control.failed`.

use bytes::Bytes;
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use huxley_storage::Storage;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::programs::date;
use crate::{GrcError, GrcResult, required, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum EvidenceKind {
    File,
    Link,
    Note,
    Test,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum EvidenceSource {
    Staff,
    Portal,
    Workflow,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    pub id: Uuid,
    pub program_id: Uuid,
    pub control_id: Uuid,
    pub kind: EvidenceKind,
    pub title: String,
    pub body: Option<String>,
    pub url: Option<String>,
    pub file_name: Option<String>,
    pub content_type: Option<String>,
    pub size_bytes: Option<i64>,
    pub test_id: Option<Uuid>,
    pub passed: Option<bool>,
    /// What a test found.
    #[schema(value_type = Option<Object>)]
    pub data: Option<Json>,
    pub source: EvidenceSource,
    pub collected_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub collected_at: OffsetDateTime,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub valid_until: Option<Date>,
    pub superseded_by: Option<Uuid>,
    /// Neither superseded nor past its date.
    pub current: bool,
}

const SELECT: &str = "SELECT e.id, e.program_id, e.control_id, e.kind, e.title, e.body, e.url, e.file_name, \
        e.content_type, e.size_bytes, e.test_id, e.passed, e.data, e.source, u.display_name AS collected_by_name, \
        e.collected_at, e.valid_until, e.superseded_by, \
        (e.superseded_by IS NULL AND (e.valid_until IS NULL OR e.valid_until >= current_date)) AS current \
     FROM grc_evidence e LEFT JOIN users u ON u.id = e.collected_by";

/// A control's evidence in a program, newest first.
pub async fn list(
    conn: &mut PgConnection,
    program: Uuid,
    control: Uuid,
) -> GrcResult<Vec<Evidence>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE e.program_id = $1 AND e.control_id = $2 ORDER BY e.collected_at DESC LIMIT 200"
    )))
    .bind(program)
    .bind(control)
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> GrcResult<Evidence> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE e.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(GrcError::NotFound)
}

/// The program an evidence item belongs to.
pub async fn program_of(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT program_id FROM grc_evidence WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EvidenceInput {
    /// `note` or `link` (files are uploaded).
    pub kind: EvidenceKind,
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub valid_until: Option<Date>,
    /// Evidence this replaces.
    #[serde(default)]
    pub supersedes: Option<Uuid>,
}

/// Where new evidence goes, checked.
struct Target {
    org: Uuid,
    program: Uuid,
    control: Uuid,
}

async fn target(conn: &mut PgConnection, program: Uuid, control: Uuid) -> GrcResult<Target> {
    let org = crate::programs::org_of(&mut *conn, program)
        .await?
        .ok_or(GrcError::NotFound)?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM grc_controls WHERE id = $1)")
            .bind(control)
            .fetch_one(conn)
            .await?;
    if !exists {
        return Err(GrcError::NotFound);
    }
    Ok(Target {
        org,
        program,
        control,
    })
}

async fn supersede(
    conn: &mut PgConnection,
    program: Uuid,
    control: Uuid,
    old: Option<Uuid>,
    new: Uuid,
) -> GrcResult<()> {
    if let Some(old) = old {
        let done = sqlx::query(
            "UPDATE grc_evidence SET superseded_by = $4 WHERE id = $1 AND program_id = $2 AND control_id = $3 \
               AND superseded_by IS NULL AND id <> $4",
        )
        .bind(old)
        .bind(program)
        .bind(control)
        .bind(new)
        .execute(conn)
        .await?;
        if done.rows_affected() == 0 {
            return Err(GrcError::invalid(
                "supersedes",
                "not this control's current evidence in this program",
            ));
        }
    }
    Ok(())
}

async fn recorded(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    t: &Target,
    id: Uuid,
    kind: EvidenceKind,
    title: &str,
) -> GrcResult<()> {
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_evidence.added")
            .org(t.org)
            .target("grc_program", t.program)
            .details(
                json!({ "evidenceId": id, "controlId": t.control, "kind": kind, "title": title }),
            ),
    )
    .await?;
    outbox::emit(
        conn,
        DomainEvent {
            event_type: "evidence.added",
            org_id: Some(t.org),
            subject_type: "grc_program",
            subject_id: t.program,
            payload: json!({ "programId": t.program, "controlId": t.control, "evidenceId": id, "kind": kind, "title": title }),
        },
    )
    .await?;
    Ok(())
}

/// Adds a note or a link.
pub async fn add(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    program: Uuid,
    control: Uuid,
    source: EvidenceSource,
    input: &EvidenceInput,
) -> GrcResult<Evidence> {
    let t = target(&mut *conn, program, control).await?;
    let title = required("title", &input.title, 300)?;
    let body = text("body", input.body.as_deref(), 20_000)?;
    let url = text("url", input.url.as_deref(), 2_000)?;
    match input.kind {
        EvidenceKind::Link => {
            let ok = url
                .as_deref()
                .is_some_and(|u| u.starts_with("https://") || u.starts_with("http://"));
            if !ok {
                return Err(GrcError::invalid("url", "an http(s) link"));
            }
        }
        EvidenceKind::Note => {
            if body.is_none() {
                return Err(GrcError::invalid("body", "write the note"));
            }
        }
        EvidenceKind::File | EvidenceKind::Test => {
            return Err(GrcError::invalid(
                "kind",
                "a note or a link here; upload files, and tests record their own",
            ));
        }
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_evidence (id, program_id, org_id, control_id, kind, title, body, url, source, collected_by, \
            valid_until) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(id)
    .bind(program)
    .bind(t.org)
    .bind(control)
    .bind(input.kind)
    .bind(&title)
    .bind(&body)
    .bind(&url)
    .bind(source)
    .bind(ctx.actor.id())
    .bind(input.valid_until)
    .execute(&mut *conn)
    .await?;
    supersede(&mut *conn, program, control, input.supersedes, id).await?;
    recorded(&mut *conn, ctx, &t, id, input.kind, &title).await?;
    get(conn, id).await
}

/// A file to keep as evidence.
#[derive(Debug)]
pub struct Upload<'a> {
    pub title: &'a str,
    pub valid_until: Option<Date>,
    pub supersedes: Option<Uuid>,
    pub file_name: &'a str,
    pub content_type: &'a str,
    pub data: Bytes,
}

/// What an uploaded file is called, made safe.
pub(crate) fn safe_name(name: &str) -> String {
    let name: String = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("evidence")
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    if name.trim().is_empty() {
        "evidence".to_owned()
    } else {
        name
    }
}

/// Keeps a file as evidence (scanned like other uploads).
pub async fn add_file(
    conn: &mut PgConnection,
    storage: &Storage,
    ctx: &RequestContext,
    program: Uuid,
    control: Uuid,
    source: EvidenceSource,
    upload: Upload<'_>,
) -> GrcResult<Evidence> {
    let t = target(&mut *conn, program, control).await?;
    let title = required("title", upload.title, 300)?;
    let max = storage.max_upload_bytes();
    if upload.data.len() as u64 > max {
        return Err(GrcError::TooLarge(max / (1024 * 1024)));
    }
    if upload.data.is_empty() {
        return Err(GrcError::invalid("file", "the file is empty"));
    }
    let name = safe_name(upload.file_name);
    // Never served inline, so any type can be kept.
    let content_type: String = upload.content_type.chars().take(100).collect();
    let id = huxley_core::new_id();
    let key = format!("grc/evidence/{program}/{id}");
    let size = i64::try_from(upload.data.len()).unwrap_or(i64::MAX);
    storage.put(&key, upload.data).await?;
    sqlx::query(
        "INSERT INTO grc_evidence (id, program_id, org_id, control_id, kind, title, storage_key, file_name, \
            content_type, size_bytes, source, collected_by, valid_until) \
         VALUES ($1, $2, $3, $4, 'file', $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id)
    .bind(program)
    .bind(t.org)
    .bind(control)
    .bind(&title)
    .bind(&key)
    .bind(&name)
    .bind(&content_type)
    .bind(size)
    .bind(source)
    .bind(ctx.actor.id())
    .bind(upload.valid_until)
    .execute(&mut *conn)
    .await?;
    if storage.scans_uploads() {
        huxley_db::scans::queue(
            &mut *conn,
            huxley_db::scans::NewScan {
                storage_key: &key,
                org_id: t.org,
                source: huxley_db::scans::Source::Evidence,
                record_id: id,
                filename: &name,
                size_bytes: size,
            },
        )
        .await?;
    }
    supersede(&mut *conn, program, control, upload.supersedes, id).await?;
    recorded(&mut *conn, ctx, &t, id, EvidenceKind::File, &title).await?;
    get(conn, id).await
}

/// A file already in storage (a client's answer to a request) to keep as
/// evidence.
#[derive(Debug)]
pub(crate) struct Adopted<'a> {
    pub program: Uuid,
    pub control: Uuid,
    pub title: &'a str,
    pub body: Option<&'a str>,
    pub storage_key: &'a str,
    pub file_name: &'a str,
    pub content_type: &'a str,
    pub size_bytes: i64,
    pub valid_until: Option<Date>,
}

/// Keeps a file already in storage as evidence from the portal.
pub(crate) async fn adopt_file(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    a: Adopted<'_>,
) -> GrcResult<Evidence> {
    let t = target(&mut *conn, a.program, a.control).await?;
    let title = required("title", a.title, 300)?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_evidence (id, program_id, org_id, control_id, kind, title, body, storage_key, file_name, \
            content_type, size_bytes, source, collected_by, valid_until) \
         VALUES ($1, $2, $3, $4, 'file', $5, $6, $7, $8, $9, $10, 'portal', $11, $12)",
    )
    .bind(id)
    .bind(a.program)
    .bind(t.org)
    .bind(a.control)
    .bind(&title)
    .bind(a.body)
    .bind(a.storage_key)
    .bind(a.file_name)
    .bind(a.content_type)
    .bind(a.size_bytes)
    .bind(ctx.actor.id())
    .bind(a.valid_until)
    .execute(&mut *conn)
    .await?;
    recorded(&mut *conn, ctx, &t, id, EvidenceKind::File, &title).await?;
    get(conn, id).await
}

/// An evidence file: name, type and bytes (not while the scan withholds it).
pub async fn file(
    conn: &mut PgConnection,
    storage: &Storage,
    id: Uuid,
) -> GrcResult<(String, String, Bytes)> {
    let row: Option<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT storage_key, file_name, content_type FROM grc_evidence WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (Some(key), name, kind) = row.ok_or(GrcError::NotFound)? else {
        return Err(GrcError::NotFound);
    };
    let scan = huxley_db::scans::status(&mut *conn, &key).await?;
    if !scan.servable(storage.holds_unscanned()) {
        return Err(GrcError::Withheld(scan));
    }
    let data = storage.get(&key).await?;
    Ok((
        name.unwrap_or_else(|| "evidence".into()),
        kind.unwrap_or_else(|| "application/octet-stream".into()),
        data,
    ))
}

/// Removes an evidence file the malware scan quarantined: the record stays,
/// as a note saying so.
pub async fn drop_file(
    conn: &mut PgConnection,
    storage: &Storage,
    ctx: &RequestContext,
    id: Uuid,
) -> GrcResult<()> {
    let row: Option<(Uuid, Option<String>, Option<String>)> = sqlx::query_as(
        "UPDATE grc_evidence SET kind = 'note', body = 'The file (' || coalesce(file_name, 'unnamed') || \
            ') was removed: the malware scan quarantined it.', storage_key = NULL \
         WHERE id = $1 AND kind = 'file' \
         RETURNING org_id, (SELECT storage_key FROM grc_evidence WHERE id = $1), file_name",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (org, key, name) = row.ok_or(GrcError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_evidence.file_removed")
            .org(org)
            .target("grc_evidence", id)
            .details(json!({ "name": name })),
    )
    .await?;
    if let Some(key) = key {
        let _ = storage.delete(&key).await;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ControlTest {
    pub id: Uuid,
    pub program_id: Uuid,
    pub control_id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub workflow_id: Option<Uuid>,
    pub workflow_name: Option<String>,
    pub validity_days: i32,
    pub active: bool,
    pub last_result: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_run_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlTestInput {
    pub control_id: Uuid,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub workflow_id: Option<Uuid>,
    #[serde(default = "thirty")]
    pub validity_days: i32,
    #[serde(default = "yes")]
    pub active: bool,
}

const fn thirty() -> i32 {
    30
}

const fn yes() -> bool {
    true
}

const TESTS: &str = "SELECT t.id, t.program_id, t.control_id, t.name, t.description, t.workflow_id, \
        w.name AS workflow_name, t.validity_days, t.active, t.last_result, t.last_run_at \
     FROM grc_control_tests t LEFT JOIN workflows w ON w.id = t.workflow_id";

pub async fn tests(conn: &mut PgConnection, program: Uuid) -> GrcResult<Vec<ControlTest>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{TESTS} WHERE t.program_id = $1 ORDER BY lower(t.name)"
    )))
    .bind(program)
    .fetch_all(conn)
    .await?)
}

pub async fn test(conn: &mut PgConnection, id: Uuid) -> GrcResult<ControlTest> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{TESTS} WHERE t.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(GrcError::NotFound)
}

async fn check_test(conn: &mut PgConnection, org: Uuid, input: &ControlTestInput) -> GrcResult<()> {
    if !(1..=730).contains(&input.validity_days) {
        return Err(GrcError::invalid("validityDays", "1 to 730 days"));
    }
    if let Some(w) = input.workflow_id {
        // The workflow must be at the program's organization or above it.
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM workflows w JOIN organizations wo ON wo.id = w.org_id \
               JOIN organizations po ON po.id = $2 WHERE w.id = $1 AND po.path <@ wo.path)",
        )
        .bind(w)
        .bind(org)
        .fetch_one(conn)
        .await?;
        if !ok {
            return Err(GrcError::invalid(
                "workflowId",
                "a workflow at this program's organization or above it",
            ));
        }
    }
    Ok(())
}

pub async fn create_test(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    program: Uuid,
    input: &ControlTestInput,
) -> GrcResult<ControlTest> {
    let t = target(&mut *conn, program, input.control_id).await?;
    let name = required("name", &input.name, 200)?;
    let description = text("description", input.description.as_deref(), 4_000)?;
    check_test(&mut *conn, t.org, input).await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_control_tests (id, program_id, org_id, control_id, name, description, workflow_id, \
            validity_days, active, created_by) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(program)
    .bind(t.org)
    .bind(input.control_id)
    .bind(&name)
    .bind(&description)
    .bind(input.workflow_id)
    .bind(input.validity_days)
    .bind(input.active)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_control_test.created")
            .org(t.org)
            .target("grc_control_test", id)
            .details(json!({ "programId": program, "controlId": input.control_id, "name": name })),
    )
    .await?;
    test(conn, id).await
}

pub async fn update_test(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ControlTestInput,
) -> GrcResult<ControlTest> {
    let current = test(&mut *conn, id).await?;
    if current.control_id != input.control_id {
        return Err(GrcError::invalid(
            "controlId",
            "a test stays with its control",
        ));
    }
    let t = target(&mut *conn, current.program_id, input.control_id).await?;
    let name = required("name", &input.name, 200)?;
    let description = text("description", input.description.as_deref(), 4_000)?;
    check_test(&mut *conn, t.org, input).await?;
    sqlx::query(
        "UPDATE grc_control_tests SET name = $2, description = $3, workflow_id = $4, validity_days = $5, active = $6 \
         WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(&description)
    .bind(input.workflow_id)
    .bind(input.validity_days)
    .bind(input.active)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_control_test.updated")
            .org(t.org)
            .target("grc_control_test", id)
            .details(json!({ "name": name, "active": input.active })),
    )
    .await?;
    test(conn, id).await
}

pub async fn delete_test(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> GrcResult<()> {
    let row: Option<(Uuid, String)> =
        sqlx::query_as("DELETE FROM grc_control_tests WHERE id = $1 RETURNING org_id, name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org, name) = row.ok_or(GrcError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_control_test.deleted")
            .org(org)
            .target("grc_control_test", id)
            .details(json!({ "name": name })),
    )
    .await?;
    Ok(())
}

/// What a test found, from its workflow.
#[derive(Debug, Clone)]
pub struct TestResult {
    pub passed: bool,
    pub summary: Option<String>,
    pub data: Option<Json>,
    pub run_id: Option<Uuid>,
}

/// Records a test's result as evidence (superseding its last result).
/// A pass is valid for the test's validity period; a failure raises
/// `control.failed`.
pub async fn record_test(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    result: &TestResult,
) -> GrcResult<Evidence> {
    let t = test(&mut *conn, id).await?;
    if !t.active {
        return Err(GrcError::Conflict(format!(
            "the test {:?} is paused",
            t.name
        )));
    }
    let org = crate::programs::org_of(&mut *conn, t.program_id)
        .await?
        .ok_or(GrcError::NotFound)?;
    let summary = text("summary", result.summary.as_deref(), 20_000)?;
    let data = result.data.clone().filter(|d| !d.is_null());
    if data
        .as_ref()
        .is_some_and(|d| d.to_string().len() > 256 * 1024)
    {
        return Err(GrcError::invalid("data", "at most 256 KB of data"));
    }
    let evidence_id = huxley_core::new_id();
    let title = format!(
        "{}: {}",
        t.name,
        if result.passed { "passed" } else { "failed" }
    );
    sqlx::query(
        "INSERT INTO grc_evidence (id, program_id, org_id, control_id, kind, title, body, test_id, passed, data, \
            source, collected_by, valid_until) \
         VALUES ($1, $2, $3, $4, 'test', $5, $6, $7, $8, $9, 'workflow', $10, \
            CASE WHEN $8 THEN current_date + $11 END)",
    )
    .bind(evidence_id)
    .bind(t.program_id)
    .bind(org)
    .bind(t.control_id)
    .bind(&title)
    .bind(&summary)
    .bind(id)
    .bind(result.passed)
    .bind(&data)
    .bind(ctx.actor.id())
    .bind(t.validity_days)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE grc_evidence SET superseded_by = $2 WHERE test_id = $1 AND id <> $2 AND superseded_by IS NULL",
    )
    .bind(id)
    .bind(evidence_id)
    .execute(&mut *conn)
    .await?;
    // The first workflow to record a result becomes the test's workflow.
    sqlx::query(
        "UPDATE grc_control_tests SET last_result = $2, last_run_at = now(), \
            workflow_id = coalesce(workflow_id, (SELECT r.workflow_id FROM runs r WHERE r.id = $3)) \
         WHERE id = $1",
    )
        .bind(id)
        .bind(if result.passed { "pass" } else { "fail" })
        .bind(result.run_id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_control_test.recorded")
            .org(org)
            .target("grc_control_test", id)
            .details(json!({ "passed": result.passed, "evidenceId": evidence_id, "runId": result.run_id })),
    )
    .await?;
    let link = format!("/compliance/programs/{}?tab=controls", t.program_id);
    if !result.passed {
        let (program_name, owner, control_ref): (String, Option<Uuid>, String) = sqlx::query_as(
            "SELECT p.name, p.owner_id, c.ref FROM grc_programs p JOIN grc_controls c ON c.id = $2 WHERE p.id = $1",
        )
        .bind(t.program_id)
        .bind(t.control_id)
        .fetch_one(&mut *conn)
        .await?;
        outbox::emit(
            &mut *conn,
            DomainEvent {
                event_type: "control.failed",
                org_id: Some(org),
                subject_type: "grc_program",
                subject_id: t.program_id,
                payload: json!({
                    "programId": t.program_id, "programName": program_name, "controlId": t.control_id,
                    "controlRef": control_ref, "ownerId": owner, "testId": id, "test": t.name,
                    "summary": summary, "evidenceId": evidence_id, "link": link,
                }),
            },
        )
        .await?;
    }
    get(conn, evidence_id).await
}

/// Evidence about to expire, with who to tell.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Expiring {
    #[serde(flatten)]
    pub evidence: Evidence,
    pub program_name: String,
    pub org_name: String,
    pub control_ref: String,
    /// The program's owner, as a notification recipient (`user:<id>`).
    pub recipient: Option<String>,
}

/// Current evidence expiring within `days`, not yet announced: each gets
/// `evidence.expiring` once. Returns what was announced.
pub async fn announce_expiring(conn: &mut PgConnection, days: i32) -> GrcResult<Vec<Expiring>> {
    let ids: Vec<(Uuid, Uuid, Uuid, Uuid, String)> = sqlx::query_as(
        "UPDATE grc_evidence SET expiry_notified_at = now() \
         WHERE superseded_by IS NULL AND expiry_notified_at IS NULL AND valid_until IS NOT NULL \
           AND valid_until <= current_date + $1 \
         RETURNING id, org_id, program_id, control_id, title",
    )
    .bind(days)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(ids.len());
    for (id, org, program, control, title) in ids {
        let e = get(&mut *conn, id).await?;
        let (program_name, org_name, owner, control_ref): (String, String, Option<Uuid>, String) =
            sqlx::query_as(
                "SELECT p.name, o.name, p.owner_id, c.ref FROM grc_programs p JOIN organizations o ON o.id = p.org_id \
                   JOIN grc_controls c ON c.id = $2 WHERE p.id = $1",
            )
            .bind(program)
            .bind(control)
            .fetch_one(&mut *conn)
            .await?;
        outbox::emit(
            &mut *conn,
            DomainEvent {
                event_type: "evidence.expiring",
                org_id: Some(org),
                subject_type: "grc_program",
                subject_id: program,
                payload: json!({
                    "programId": program, "controlId": control, "evidenceId": id, "title": title,
                    "validUntil": e.valid_until.map(|d| d.to_string()), "ownerId": owner,
                    "link": format!("/compliance/programs/{program}?tab=controls"),
                }),
            },
        )
        .await?;
        out.push(Expiring {
            evidence: e,
            program_name,
            org_name,
            control_ref,
            recipient: owner.map(|o| format!("user:{o}")),
        });
    }
    Ok(out)
}
