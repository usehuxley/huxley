//! Auditor access (ADR-104): a time-limited, read-only link to one
//! program. Whoever holds the link sees the program's frameworks and
//! posture, its Statement of Applicability, the controls matrix, and the
//! current evidence (with files to download). The token is shown once and
//! kept only as a hash; every view and download is audited.

use bytes::Bytes;
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_storage::Storage;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::evidence::{self, EvidenceKind};
use crate::programs::{
    self, ImplStatus, ProgramFramework, ProgramRequirementFilter, RequirementStatus, Responsibility,
};
use crate::{GrcError, GrcResult, required};

const TOKEN_PREFIX: &str = "hxau_";

fn hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn new_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the OS random source works");
    format!(
        "{TOKEN_PREFIX}{}",
        base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, bytes)
    )
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AuditLink {
    pub id: Uuid,
    pub program_id: Uuid,
    pub label: String,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub revoked_at: Option<OffsetDateTime>,
    pub views: i32,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Neither revoked nor expired.
    pub active: bool,
}

/// A new link, with its token (shown only now).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NewAuditLink {
    #[serde(flatten)]
    pub link: AuditLink,
    pub token: String,
}

const SELECT: &str = "SELECT l.id, l.program_id, l.label, l.expires_at, l.revoked_at, l.views, l.last_used_at, \
        u.display_name AS created_by_name, l.created_at, (l.revoked_at IS NULL AND l.expires_at > now()) AS active \
     FROM grc_audit_links l LEFT JOIN users u ON u.id = l.created_by";

pub async fn list(conn: &mut PgConnection, program: Uuid) -> GrcResult<Vec<AuditLink>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE l.program_id = $1 ORDER BY l.created_at DESC"
    )))
    .bind(program)
    .fetch_all(conn)
    .await?)
}

async fn get(conn: &mut PgConnection, id: Uuid) -> GrcResult<AuditLink> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE l.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(GrcError::NotFound)
}

pub async fn program_of(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT program_id FROM grc_audit_links WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuditLinkInput {
    /// Who it's for, e.g. the audit firm.
    pub label: String,
    /// How long it works: 1 to 90 days.
    pub days: i64,
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    program: Uuid,
    input: &AuditLinkInput,
) -> GrcResult<NewAuditLink> {
    let org = programs::org_of(&mut *conn, program)
        .await?
        .ok_or(GrcError::NotFound)?;
    let label = required("label", &input.label, 200)?;
    if !(1..=90).contains(&input.days) {
        return Err(GrcError::invalid("days", "1 to 90 days"));
    }
    let token = new_token();
    let id = huxley_core::new_id();
    let expires = OffsetDateTime::now_utc() + Duration::days(input.days);
    sqlx::query(
        "INSERT INTO grc_audit_links (id, program_id, org_id, label, token_hash, expires_at, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(program)
    .bind(org)
    .bind(&label)
    .bind(hash(&token))
    .bind(expires)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_audit_link.created")
            .org(org)
            .target("grc_program", program)
            .details(json!({ "linkId": id, "label": label, "expiresAt": expires.to_string() })),
    )
    .await?;
    Ok(NewAuditLink {
        link: get(conn, id).await?,
        token,
    })
}

pub async fn revoke(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> GrcResult<AuditLink> {
    let row: Option<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE grc_audit_links SET revoked_at = coalesce(revoked_at, now()) WHERE id = $1 RETURNING org_id, program_id",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (org, program) = row.ok_or(GrcError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_audit_link.revoked")
            .org(org)
            .target("grc_program", program)
            .details(json!({ "linkId": id })),
    )
    .await?;
    get(conn, id).await
}

/// A valid link's id, program and organization; unknown, revoked and
/// expired links all look the same.
async fn valid(conn: &mut PgConnection, token: &str) -> GrcResult<(Uuid, Uuid, Uuid, String)> {
    if !token.starts_with(TOKEN_PREFIX) || token.len() > 100 {
        return Err(GrcError::NotFound);
    }
    sqlx::query_as(
        "SELECT id, program_id, org_id, label FROM grc_audit_links \
         WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > now()",
    )
    .bind(hash(token))
    .fetch_optional(conn)
    .await?
    .ok_or(GrcError::NotFound)
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuditRequirement {
    #[serde(rename = "ref")]
    pub reference: String,
    pub title: Option<String>,
    pub statement: Option<String>,
    pub applicable: bool,
    pub justification: Option<String>,
    pub status: Option<RequirementStatus>,
    pub controls: Vec<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuditFramework {
    #[serde(flatten)]
    pub framework: ProgramFramework,
    pub requirements: Vec<AuditRequirement>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvidence {
    pub id: Uuid,
    pub kind: EvidenceKind,
    pub title: String,
    pub body: Option<String>,
    pub url: Option<String>,
    pub file_name: Option<String>,
    pub passed: Option<bool>,
    #[serde(with = "time::serde::rfc3339")]
    pub collected_at: OffsetDateTime,
    #[serde(with = "crate::programs::date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub valid_until: Option<time::Date>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuditControl {
    pub id: Uuid,
    #[serde(rename = "ref")]
    pub reference: String,
    pub name: String,
    pub description: Option<String>,
    pub status: ImplStatus,
    pub responsibility: Responsibility,
    pub third_party: Option<String>,
    pub notes: Option<String>,
    pub evidence: Vec<AuditEvidence>,
}

/// What an auditor's link shows.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuditView {
    pub program_name: String,
    pub org_name: String,
    pub scope: Option<String>,
    pub label: String,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    pub frameworks: Vec<AuditFramework>,
    pub controls: Vec<AuditControl>,
}

/// Opens a link: the program as an auditor sees it. The view is counted
/// and audited.
pub async fn open(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    token: &str,
) -> GrcResult<AuditView> {
    let (link, program, org, label) = valid(&mut *conn, token).await?;
    let expires_at: OffsetDateTime = sqlx::query_scalar(
        "UPDATE grc_audit_links SET views = views + 1, last_used_at = now() WHERE id = $1 RETURNING expires_at",
    )
    .bind(link)
    .fetch_one(&mut *conn)
    .await?;
    let p = programs::get(&mut *conn, program).await?;
    let mut frameworks = Vec::with_capacity(p.frameworks.len());
    for f in p.frameworks {
        let rows = programs::requirements(
            &mut *conn,
            program,
            &ProgramRequirementFilter {
                version_id: f.version_id,
                status: None,
                q: None,
            },
        )
        .await?;
        frameworks.push(AuditFramework {
            requirements: rows
                .into_iter()
                .filter(|r| r.assessable)
                .map(|r| AuditRequirement {
                    reference: r.reference,
                    title: r.title,
                    statement: r.statement,
                    applicable: r.applicable,
                    justification: r.justification,
                    status: r.status,
                    controls: r.controls.into_iter().map(|c| c.reference).collect(),
                })
                .collect(),
            framework: f,
        });
    }
    let mut controls = Vec::new();
    for c in programs::controls(&mut *conn, program).await? {
        let evidence = evidence::list(&mut *conn, program, c.control_id)
            .await?
            .into_iter()
            .filter(|e| e.current)
            .map(|e| AuditEvidence {
                id: e.id,
                kind: e.kind,
                title: e.title,
                body: e.body,
                url: e.url,
                file_name: e.file_name,
                passed: e.passed,
                collected_at: e.collected_at,
                valid_until: e.valid_until,
            })
            .collect();
        controls.push(AuditControl {
            id: c.control_id,
            reference: c.reference,
            name: c.name,
            description: c.description,
            status: c.status,
            responsibility: c.responsibility,
            third_party: c.third_party,
            notes: c.notes,
            evidence,
        });
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_audit_link.viewed")
            .org(org)
            .target("grc_program", program)
            .details(json!({ "linkId": link, "label": label })),
    )
    .await?;
    Ok(AuditView {
        program_name: p.name,
        org_name: p.org_name,
        scope: p.scope,
        label,
        expires_at,
        frameworks,
        controls,
    })
}

/// A current evidence file of the link's program; the download is audited.
pub async fn file(
    conn: &mut PgConnection,
    storage: &Storage,
    ctx: &RequestContext,
    token: &str,
    evidence_id: Uuid,
) -> GrcResult<(String, Bytes)> {
    let (link, program, org, label) = valid(&mut *conn, token).await?;
    let e = evidence::get(&mut *conn, evidence_id).await?;
    if e.program_id != program || !e.current || e.kind != EvidenceKind::File {
        return Err(GrcError::NotFound);
    }
    let (name, _, data) = evidence::file(&mut *conn, storage, evidence_id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_audit_link.file_downloaded")
            .org(org)
            .target("grc_program", program)
            .details(
                json!({ "linkId": link, "label": label, "evidenceId": evidence_id, "file": name }),
            ),
    )
    .await?;
    Ok((name, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_prefixed_unguessable_and_hashed() {
        let a = new_token();
        let b = new_token();
        assert!(a.starts_with(TOKEN_PREFIX));
        assert_ne!(a, b);
        assert_eq!(a.len(), TOKEN_PREFIX.len() + 43);
        assert_eq!(hash(&a).len(), 32);
        assert_ne!(hash(&a), hash(&b));
    }
}
