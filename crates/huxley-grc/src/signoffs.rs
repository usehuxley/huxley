//! The client's sign-off of a program's shared responsibility matrix
//! (ADR-098), and what client contacts see of their programs in the
//! portal.
//!
//! A sign-off keeps the matrix as signed and its digest. The digest
//! covers each control's ref, name and responsibility, not its status: a
//! control being finished doesn't need signing again, a responsibility
//! moving to the client does.

use std::fmt::Write as _;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::programs::{self, ImplStatus, Responsibility};
use crate::{GrcError, GrcResult, required};

/// One row of the matrix, as a client signs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MatrixRow {
    pub control_id: Uuid,
    #[serde(rename = "ref")]
    pub reference: String,
    pub name: String,
    pub description: Option<String>,
    pub responsibility: Responsibility,
    pub third_party: Option<String>,
    pub status: ImplStatus,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Signoff {
    pub id: Uuid,
    pub signer_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub signed_at: OffsetDateTime,
    /// Whether the matrix is still as signed.
    pub current: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SignoffStatus {
    /// When the client was last asked to sign, if they haven't since.
    #[serde(with = "time::serde::rfc3339::option")]
    pub requested_at: Option<OffsetDateTime>,
    pub last: Option<Signoff>,
    /// The digest of the matrix as it is now: send it back when signing.
    pub digest: String,
}

/// The matrix: controls in scope, except those not applicable.
pub async fn matrix(conn: &mut PgConnection, program: Uuid) -> GrcResult<Vec<MatrixRow>> {
    Ok(programs::controls(conn, program)
        .await?
        .into_iter()
        .filter(|c| c.status != ImplStatus::NotApplicable)
        .map(|c| MatrixRow {
            control_id: c.control_id,
            reference: c.reference,
            name: c.name,
            description: c.description,
            responsibility: c.responsibility,
            third_party: c.third_party,
            status: c.status,
        })
        .collect())
}

/// What the client signs: each control's ref, name and responsibility.
pub fn digest(rows: &[MatrixRow]) -> String {
    let mut signed: Vec<_> = rows
        .iter()
        .map(|r| {
            json!([
                r.reference,
                r.name,
                r.responsibility.as_str(),
                r.third_party
            ])
        })
        .collect();
    signed.sort_by_key(ToString::to_string);
    let hash = Sha256::digest(serde_json::Value::Array(signed).to_string().as_bytes());
    let mut out = String::with_capacity(64);
    for b in hash {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub async fn status(conn: &mut PgConnection, program: Uuid) -> GrcResult<SignoffStatus> {
    let requested_at: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT signoff_requested_at FROM grc_programs WHERE id = $1")
            .bind(program)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or(GrcError::NotFound)?;
    let rows = matrix(&mut *conn, program).await?;
    let now = digest(&rows);
    let last: Option<(Uuid, String, OffsetDateTime, String)> = sqlx::query_as(
        "SELECT id, signer_name, signed_at, digest FROM grc_matrix_signoffs WHERE program_id = $1 \
         ORDER BY signed_at DESC LIMIT 1",
    )
    .bind(program)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(SignoffStatus {
        requested_at,
        last: last.map(|(id, signer_name, signed_at, d)| Signoff {
            id,
            signer_name,
            signed_at,
            current: d == now,
        }),
        digest: now,
    })
}

/// Asks the client to sign off the matrix: shown in their portal, and
/// `grc.signoff_requested` lets a workflow email them.
pub async fn request(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    program: Uuid,
) -> GrcResult<()> {
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "UPDATE grc_programs SET signoff_requested_at = now() WHERE id = $1 RETURNING org_id, name",
    )
    .bind(program)
    .fetch_optional(&mut *conn)
    .await?;
    let (org, name) = row.ok_or(GrcError::NotFound)?;
    if matrix(&mut *conn, program).await?.is_empty() {
        return Err(GrcError::Conflict(
            "there are no controls in this program's matrix to sign off".into(),
        ));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_program.signoff_requested")
            .org(org)
            .target("grc_program", program),
    )
    .await?;
    outbox::emit(
        conn,
        DomainEvent {
            event_type: "grc.signoff_requested",
            org_id: Some(org),
            subject_type: "grc_program",
            subject_id: program,
            payload: json!({ "programId": program, "name": name, "portalLink": format!("/compliance/{program}") }),
        },
    )
    .await?;
    Ok(())
}

/// Who signs, from the portal.
#[derive(Debug, Clone, Copy)]
pub struct Signer {
    pub org_id: Uuid,
    pub contact_id: Uuid,
    pub account_id: Uuid,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignInput {
    /// Their full name, as their signature.
    pub name: String,
    /// The digest of the matrix they read (from the program).
    pub digest: String,
    /// They agree the matrix is how responsibility is shared.
    pub agree: bool,
}

pub async fn sign(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    who: Signer,
    program: Uuid,
    input: &SignInput,
) -> GrcResult<Signoff> {
    let org = programs::org_of(&mut *conn, program)
        .await?
        .filter(|o| *o == who.org_id)
        .ok_or(GrcError::NotFound)?;
    if !input.agree {
        return Err(GrcError::invalid("agree", "agree to sign off"));
    }
    let name = required("name", &input.name, 200)?;
    let rows = matrix(&mut *conn, program).await?;
    if rows.is_empty() {
        return Err(GrcError::Conflict("there's nothing to sign off yet".into()));
    }
    let now = digest(&rows);
    if now != input.digest {
        return Err(GrcError::Conflict(
            "the matrix changed while you were reading it; read it again before signing".into(),
        ));
    }
    let id = huxley_core::new_id();
    let signed_at: OffsetDateTime = sqlx::query_scalar(
        "INSERT INTO grc_matrix_signoffs (id, program_id, org_id, contact_id, account_id, signer_name, digest, matrix, ip) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING signed_at",
    )
    .bind(id)
    .bind(program)
    .bind(org)
    .bind(who.contact_id)
    .bind(who.account_id)
    .bind(&name)
    .bind(&now)
    .bind(serde_json::to_value(&rows).unwrap_or_default())
    .bind(ctx.ip.map(|ip| ip.to_string()))
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query("UPDATE grc_programs SET signoff_requested_at = NULL WHERE id = $1")
        .bind(program)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_program.matrix_signed")
            .org(org)
            .target("grc_program", program)
            .details(json!({ "signoffId": id, "signer": name, "contactId": who.contact_id, "digest": now })),
    )
    .await?;
    outbox::emit(
        conn,
        DomainEvent {
            event_type: "grc.matrix_signed",
            org_id: Some(org),
            subject_type: "grc_program",
            subject_id: program,
            payload: json!({
                "programId": program, "signer": name, "contactId": who.contact_id,
                "link": format!("/compliance/programs/{program}?tab=controls"),
            }),
        },
    )
    .await?;
    Ok(Signoff {
        id,
        signer_name: name,
        signed_at,
        current: true,
    })
}

/// A program as a client contact sees it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalProgram {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub frameworks: Vec<PortalFramework>,
    pub signoff: SignoffStatus,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalFramework {
    pub name: String,
    pub version: String,
    pub score: i64,
    pub met: i64,
    pub applicable: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalProgramDetail {
    #[serde(flatten)]
    pub program: PortalProgram,
    pub matrix: Vec<MatrixRow>,
}

async fn portal_program(conn: &mut PgConnection, p: programs::Program) -> GrcResult<PortalProgram> {
    let signoff = status(&mut *conn, p.id).await?;
    Ok(PortalProgram {
        id: p.id,
        name: p.name,
        description: p.description,
        frameworks: p
            .frameworks
            .into_iter()
            .map(|f| PortalFramework {
                name: f.framework_name,
                version: f.version,
                score: f.posture.score,
                met: f.posture.met,
                applicable: f.posture.applicable,
            })
            .collect(),
        signoff,
    })
}

/// The company's active programs.
pub async fn portal_list(conn: &mut PgConnection, org: Uuid) -> GrcResult<Vec<PortalProgram>> {
    let list = programs::list(
        &mut *conn,
        &programs::ProgramFilter {
            org_id: Some(org),
            archived: false,
            ..Default::default()
        },
    )
    .await?;
    let mut out = Vec::with_capacity(list.len());
    for p in list {
        out.push(portal_program(&mut *conn, p).await?);
    }
    Ok(out)
}

pub async fn portal_get(
    conn: &mut PgConnection,
    org: Uuid,
    id: Uuid,
) -> GrcResult<PortalProgramDetail> {
    let p = programs::get(&mut *conn, id).await?;
    if p.org_id != org || p.status != programs::ProgramStatus::Active {
        return Err(GrcError::NotFound);
    }
    let matrix = matrix(&mut *conn, id).await?;
    Ok(PortalProgramDetail {
        program: portal_program(conn, p).await?,
        matrix,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(r: &str, responsibility: Responsibility, status: ImplStatus) -> MatrixRow {
        MatrixRow {
            control_id: Uuid::nil(),
            reference: r.into(),
            name: "x".into(),
            description: None,
            responsibility,
            third_party: None,
            status,
        }
    }

    #[test]
    fn the_digest_ignores_order_and_status_but_not_responsibility() {
        let a = [
            row("A", Responsibility::Msp, ImplStatus::Planned),
            row("B", Responsibility::Client, ImplStatus::NotStarted),
        ];
        let b = [
            row("B", Responsibility::Client, ImplStatus::Implemented),
            row("A", Responsibility::Msp, ImplStatus::Implemented),
        ];
        assert_eq!(digest(&a), digest(&b));
        let c = [
            row("A", Responsibility::Shared, ImplStatus::Planned),
            row("B", Responsibility::Client, ImplStatus::NotStarted),
        ];
        assert_ne!(digest(&a), digest(&c));
    }
}
