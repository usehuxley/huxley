//! Evidence requested from client contacts (ADR-100).
//!
//! Staff ask for evidence of a control in a program, optionally of one
//! contact and by a date (`evidence.requested`). A client approver or admin
//! answers in the portal with a file and/or a note (`evidence.submitted`).
//! It isn't evidence until staff accept it; otherwise it goes back to the
//! client with a note.

use bytes::Bytes;
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use huxley_storage::Storage;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::evidence::{self, Evidence, EvidenceKind, EvidenceSource};
use crate::programs::date;
use crate::{GrcError, GrcResult, required, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = EvidenceRequestStatus)]
pub enum Status {
    Open,
    Submitted,
    Accepted,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceRequest {
    pub id: Uuid,
    pub program_id: Uuid,
    pub program_name: String,
    pub control_id: Uuid,
    pub control_ref: String,
    pub control_name: String,
    pub title: String,
    pub instructions: Option<String>,
    pub contact_id: Option<Uuid>,
    pub contact_name: Option<String>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
    pub status: Status,
    pub requested_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub response: Option<String>,
    pub file_name: Option<String>,
    pub size_bytes: Option<i64>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    pub submitted_by_name: Option<String>,
    pub review_note: Option<String>,
    pub evidence_id: Option<Uuid>,
}

const SELECT: &str = "SELECT r.id, r.program_id, p.name AS program_name, r.control_id, c.ref AS control_ref, \
        c.name AS control_name, r.title, r.instructions, r.contact_id, \
        nullif(btrim(coalesce(ct.first_name, '') || ' ' || coalesce(ct.last_name, '')), '') AS contact_name, \
        r.due_on, r.status, u.display_name AS requested_by_name, r.created_at, r.response, r.file_name, r.size_bytes, \
        r.submitted_at, nullif(btrim(coalesce(sb.first_name, '') || ' ' || coalesce(sb.last_name, '')), '') AS submitted_by_name, \
        r.review_note, r.evidence_id \
     FROM grc_evidence_requests r JOIN grc_programs p ON p.id = r.program_id \
       JOIN grc_controls c ON c.id = r.control_id \
       LEFT JOIN crm_contacts ct ON ct.id = r.contact_id \
       LEFT JOIN crm_contacts sb ON sb.id = r.submitted_by_contact \
       LEFT JOIN users u ON u.id = r.requested_by";

/// A program's requests, open and submitted first.
pub async fn list(conn: &mut PgConnection, program: Uuid) -> GrcResult<Vec<EvidenceRequest>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE r.program_id = $1 \
         ORDER BY CASE r.status WHEN 'submitted' THEN 0 WHEN 'open' THEN 1 ELSE 2 END, r.created_at DESC LIMIT 500"
    )))
    .bind(program)
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> GrcResult<EvidenceRequest> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE r.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(GrcError::NotFound)
}

/// The program a request belongs to.
pub async fn program_of(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT program_id FROM grc_evidence_requests WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = EvidenceRequestInput)]
pub struct RequestInput {
    pub control_id: Uuid,
    pub title: String,
    #[serde(default)]
    pub instructions: Option<String>,
    /// A contact of the program's company (any approver or admin when
    /// left out).
    #[serde(default)]
    pub contact_id: Option<Uuid>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    program: Uuid,
    input: &RequestInput,
) -> GrcResult<EvidenceRequest> {
    let org = crate::programs::org_of(&mut *conn, program)
        .await?
        .ok_or(GrcError::NotFound)?;
    let title = required("title", &input.title, 300)?;
    let instructions = text("instructions", input.instructions.as_deref(), 4_000)?;
    let control_ok: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM grc_controls WHERE id = $1)")
            .bind(input.control_id)
            .fetch_one(&mut *conn)
            .await?;
    if !control_ok {
        return Err(GrcError::invalid("controlId", "no such control"));
    }
    if let Some(contact) = input.contact_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM crm_contacts WHERE id = $1 AND org_id = $2)",
        )
        .bind(contact)
        .bind(org)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(GrcError::invalid(
                "contactId",
                "a contact of this program's company",
            ));
        }
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_evidence_requests (id, program_id, org_id, control_id, title, instructions, contact_id, \
            due_on, requested_by) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(program)
    .bind(org)
    .bind(input.control_id)
    .bind(&title)
    .bind(&instructions)
    .bind(input.contact_id)
    .bind(input.due_on)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_evidence_request.created")
            .org(org)
            .target("grc_program", program)
            .details(json!({ "requestId": id, "controlId": input.control_id, "title": title })),
    )
    .await?;
    let (program_name, owner): (String, Option<Uuid>) =
        sqlx::query_as("SELECT name, owner_id FROM grc_programs WHERE id = $1")
            .bind(program)
            .fetch_one(&mut *conn)
            .await?;
    outbox::emit(
        &mut *conn,
        DomainEvent {
            event_type: "evidence.requested",
            org_id: Some(org),
            subject_type: "grc_program",
            subject_id: program,
            payload: json!({
                "programId": program, "programName": program_name, "ownerId": owner, "requestId": id,
                "controlId": input.control_id, "title": title, "instructions": instructions,
                "contactId": input.contact_id, "dueOn": input.due_on.map(|d| d.to_string()),
                "portalLink": "/compliance",
            }),
        },
    )
    .await?;
    get(conn, id).await
}

/// Who answers, from the portal.
#[derive(Debug, Clone, Copy)]
pub struct Responder {
    pub org_id: Uuid,
    pub contact_id: Uuid,
}

/// What a contact may answer: their company's open requests, addressed to
/// them or to nobody in particular.
pub async fn for_contact(
    conn: &mut PgConnection,
    who: Responder,
) -> GrcResult<Vec<EvidenceRequest>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE r.org_id = $1 AND r.status IN ('open', 'submitted') \
            AND (r.contact_id IS NULL OR r.contact_id = $2) AND p.status = 'active' \
         ORDER BY r.due_on NULLS LAST, r.created_at"
    )))
    .bind(who.org_id)
    .bind(who.contact_id)
    .fetch_all(conn)
    .await?)
}

/// What a contact sends.
#[derive(Debug)]
pub struct Answer<'a> {
    pub response: Option<&'a str>,
    pub file: Option<(&'a str, &'a str, Bytes)>,
}

/// A request as answering locks it: org, status, contact, file key, program.
type Locked = (Uuid, Status, Option<Uuid>, Option<String>, Uuid);

/// Answers an open request (or replaces an answer not yet reviewed).
pub async fn answer(
    conn: &mut PgConnection,
    storage: &Storage,
    ctx: &RequestContext,
    who: Responder,
    id: Uuid,
    answer: Answer<'_>,
) -> GrcResult<EvidenceRequest> {
    let row: Option<Locked> = sqlx::query_as(
        "SELECT org_id, status, contact_id, storage_key, program_id FROM grc_evidence_requests WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((org, status, contact, old_key, program)) = row else {
        return Err(GrcError::NotFound);
    };
    if org != who.org_id || contact.is_some_and(|c| c != who.contact_id) {
        return Err(GrcError::NotFound);
    }
    if !matches!(status, Status::Open | Status::Submitted) {
        return Err(GrcError::Conflict("this request is closed".into()));
    }
    let response = text("response", answer.response, 10_000)?;
    if response.is_none() && answer.file.is_none() {
        return Err(GrcError::invalid("file", "send a file, a note, or both"));
    }
    let mut stored = None;
    if let Some((name, kind, data)) = answer.file {
        let max = storage.max_upload_bytes();
        if data.len() as u64 > max {
            return Err(GrcError::TooLarge(max / (1024 * 1024)));
        }
        if data.is_empty() {
            return Err(GrcError::invalid("file", "the file is empty"));
        }
        let name = evidence::safe_name(name);
        let key = format!("grc/requests/{id}/{}", huxley_core::new_id());
        let size = i64::try_from(data.len()).unwrap_or(i64::MAX);
        storage.put(&key, data).await?;
        if storage.scans_uploads() {
            huxley_db::scans::queue(
                &mut *conn,
                huxley_db::scans::NewScan {
                    storage_key: &key,
                    org_id: org,
                    source: huxley_db::scans::Source::EvidenceRequest,
                    record_id: id,
                    filename: &name,
                    size_bytes: size,
                },
            )
            .await?;
        }
        stored = Some((key, name, kind.chars().take(100).collect::<String>(), size));
    }
    let (key, name, kind, size) = match &stored {
        Some((k, n, t, s)) => (
            Some(k.as_str()),
            Some(n.as_str()),
            Some(t.as_str()),
            Some(*s),
        ),
        None => (None, None, None, None),
    };
    sqlx::query(
        "UPDATE grc_evidence_requests SET status = 'submitted', response = $2, storage_key = $3, file_name = $4, \
            content_type = $5, size_bytes = $6, submitted_by_contact = $7, submitted_at = now(), review_note = NULL \
         WHERE id = $1",
    )
    .bind(id)
    .bind(&response)
    .bind(key)
    .bind(name)
    .bind(kind)
    .bind(size)
    .bind(who.contact_id)
    .execute(&mut *conn)
    .await?;
    if let Some(old) = old_key.filter(|o| Some(o.as_str()) != key) {
        let _ = storage.delete(&old).await;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_evidence_request.answered")
            .org(org)
            .target("grc_program", program)
            .details(json!({ "requestId": id, "contactId": who.contact_id, "file": name })),
    )
    .await?;
    submitted(&mut *conn, org, program, id, who.contact_id).await?;
    get(conn, id).await
}

/// Announces an answer (`evidence.submitted`), with the program's name and
/// owner to tell.
async fn submitted(
    conn: &mut PgConnection,
    org: Uuid,
    program: Uuid,
    id: Uuid,
    contact: Uuid,
) -> GrcResult<()> {
    let (program_name, owner, title): (String, Option<Uuid>, String) = sqlx::query_as(
        "SELECT p.name, p.owner_id, r.title FROM grc_evidence_requests r \
           JOIN grc_programs p ON p.id = r.program_id WHERE r.id = $1",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    outbox::emit(
        &mut *conn,
        DomainEvent {
            event_type: "evidence.submitted",
            org_id: Some(org),
            subject_type: "grc_program",
            subject_id: program,
            payload: json!({
                "programId": program, "programName": program_name, "ownerId": owner, "requestId": id,
                "title": title, "contactId": contact,
                "link": format!("/compliance/programs/{program}?tab=requests"),
            }),
        },
    )
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = EvidenceRequestDecision)]
pub enum Decision {
    /// Keep it as the control's evidence.
    Accept,
    /// Send it back to the client with a note.
    Return,
    /// Withdraw the request.
    Cancel,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = EvidenceRequestDecisionInput)]
pub struct DecisionInput {
    pub decision: Decision,
    #[serde(default)]
    pub note: Option<String>,
    /// For accepted evidence: valid until.
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub valid_until: Option<Date>,
}

/// Accepts, returns or cancels a request.
#[allow(clippy::too_many_lines)] // three decisions, each checked, then recorded
pub async fn decide(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &DecisionInput,
) -> GrcResult<EvidenceRequest> {
    let r = get(&mut *conn, id).await?;
    let note = text("note", input.note.as_deref(), 2_000)?;
    let stored: (Uuid, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT org_id, storage_key, content_type FROM grc_evidence_requests WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    let (org, key, content_type) = stored;
    let mut evidence_id = None;
    match input.decision {
        Decision::Accept => {
            if r.status != Status::Submitted {
                return Err(GrcError::Conflict("there's no answer to accept yet".into()));
            }
            let e: Evidence = match &key {
                Some(key) => {
                    evidence::adopt_file(
                        &mut *conn,
                        ctx,
                        evidence::Adopted {
                            program: r.program_id,
                            control: r.control_id,
                            title: &r.title,
                            body: r.response.as_deref(),
                            storage_key: key,
                            file_name: r.file_name.as_deref().unwrap_or("evidence"),
                            content_type: content_type
                                .as_deref()
                                .unwrap_or("application/octet-stream"),
                            size_bytes: r.size_bytes.unwrap_or(0),
                            valid_until: input.valid_until,
                        },
                    )
                    .await?
                }
                None => {
                    evidence::add(
                        &mut *conn,
                        ctx,
                        r.program_id,
                        r.control_id,
                        EvidenceSource::Portal,
                        &evidence::EvidenceInput {
                            kind: EvidenceKind::Note,
                            title: r.title.clone(),
                            body: r.response.clone(),
                            url: None,
                            valid_until: input.valid_until,
                            supersedes: None,
                        },
                    )
                    .await?
                }
            };
            evidence_id = Some(e.id);
        }
        Decision::Return => {
            if r.status != Status::Submitted {
                return Err(GrcError::Conflict("there's no answer to send back".into()));
            }
            if note.is_none() {
                return Err(GrcError::invalid("note", "say what's needed instead"));
            }
        }
        Decision::Cancel => {
            if !matches!(r.status, Status::Open | Status::Submitted) {
                return Err(GrcError::Conflict("this request is already closed".into()));
            }
        }
    }
    let status = match input.decision {
        Decision::Accept => "accepted",
        Decision::Return => "open",
        Decision::Cancel => "cancelled",
    };
    sqlx::query(
        "UPDATE grc_evidence_requests SET status = $2, review_note = $3, evidence_id = coalesce($4, evidence_id), \
            decided_by = $5, decided_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(status)
    .bind(&note)
    .bind(evidence_id)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_evidence_request.decided")
            .org(org)
            .target("grc_program", r.program_id)
            .details(
                json!({ "requestId": id, "decision": input.decision, "evidenceId": evidence_id }),
            ),
    )
    .await?;
    if input.decision == Decision::Return {
        outbox::emit(
            &mut *conn,
            DomainEvent {
                event_type: "evidence.requested",
                org_id: Some(org),
                subject_type: "grc_program",
                subject_id: r.program_id,
                payload: json!({
                    "programId": r.program_id, "programName": r.program_name, "requestId": id,
                    "controlId": r.control_id, "title": r.title, "instructions": r.instructions,
                    "contactId": r.contact_id, "dueOn": r.due_on.map(|d| d.to_string()),
                    "returned": true, "note": note, "portalLink": "/compliance",
                }),
            },
        )
        .await?;
    }
    get(conn, id).await
}

/// A request's file, for staff to look at before accepting it.
pub async fn file(
    conn: &mut PgConnection,
    storage: &Storage,
    id: Uuid,
) -> GrcResult<(String, Bytes)> {
    let row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT storage_key, file_name FROM grc_evidence_requests WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (Some(key), name) = row.ok_or(GrcError::NotFound)? else {
        return Err(GrcError::NotFound);
    };
    let scan = huxley_db::scans::status(&mut *conn, &key).await?;
    if !scan.servable(storage.holds_unscanned()) {
        return Err(GrcError::Withheld(scan));
    }
    Ok((
        name.unwrap_or_else(|| "evidence".into()),
        storage.get(&key).await?,
    ))
}

/// Removes a request's file the malware scan quarantined (and the evidence
/// made from it, which becomes a note saying so).
pub async fn drop_file(
    conn: &mut PgConnection,
    storage: &Storage,
    ctx: &RequestContext,
    id: Uuid,
) -> GrcResult<()> {
    let key: Option<Option<String>> = sqlx::query_scalar(
        "UPDATE grc_evidence_requests SET storage_key = NULL, file_name = NULL, \
            status = CASE WHEN status = 'submitted' THEN 'open' ELSE status END, \
            review_note = CASE WHEN status = 'submitted' THEN 'The file was removed: the malware scan quarantined it.' \
              ELSE review_note END \
         WHERE id = $1 RETURNING (SELECT storage_key FROM grc_evidence_requests WHERE id = $1)",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let key = key.ok_or(GrcError::NotFound)?;
    if let Some(key) = key {
        let adopted: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM grc_evidence WHERE storage_key = $1 AND kind = 'file'",
        )
        .bind(&key)
        .fetch_all(&mut *conn)
        .await?;
        for e in adopted {
            evidence::drop_file(&mut *conn, storage, ctx, e).await?;
        }
        let _ = storage.delete(&key).await;
    }
    Ok(())
}
