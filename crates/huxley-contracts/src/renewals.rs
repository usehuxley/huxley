//! Agreement renewals (design doc §8.7). Once per term, `renewal_notice_days`
//! before an active agreement ends, `contract.renewal_due` is announced, so
//! workflows can remind account managers or open a renewal opportunity.
//! Agreements that renew automatically roll on to a term of the same length
//! once they end, announcing `contract.renewed`.

use huxley_core::{RequestContext, Via};
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde_json::json;
use sqlx::PgConnection;
use time::Date;
use uuid::Uuid;

use crate::agreements::{self, Agreement, AgreementStatus};
use crate::{ContractsError, ContractsResult};

#[derive(sqlx::FromRow)]
struct Due {
    id: Uuid,
    org_id: Uuid,
    name: String,
    kind: String,
    ends_on: Date,
    auto_renew: bool,
    days_left: i32,
}

#[derive(sqlx::FromRow)]
struct Renewed {
    id: Uuid,
    org_id: Uuid,
    name: String,
    starts_on: Date,
    ends_on: Date,
}

/// Audits a renewal and announces it (`contract.renewed`).
async fn announce_renewed(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    r: &Renewed,
    automatic: bool,
) -> ContractsResult<()> {
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agreement.renewed")
            .org(r.org_id)
            .target("agreement", r.id)
            .details(json!({
                "startsOn": r.starts_on.to_string(), "endsOn": r.ends_on.to_string(), "automatic": automatic,
            })),
    )
    .await?;
    outbox::emit(
        &mut *conn,
        DomainEvent {
            event_type: "contract.renewed",
            org_id: Some(r.org_id),
            subject_type: "agreement",
            subject_id: r.id,
            payload: json!({
                "agreement_id": r.id,
                "name": r.name,
                "starts_on": r.starts_on.to_string(),
                "ends_on": r.ends_on.to_string(),
                "automatic": automatic,
            }),
        },
    )
    .await?;
    Ok(())
}

/// Renews an active agreement whose term has ended (`core.contract.renew`):
/// like an automatic renewal, it rolls on to a term starting the day after
/// the last one ended, of the same length or ending on `ends_on`. A term
/// still running can't be rolled early (its coverage would stop); change
/// its end date instead. Runs in the caller's scope.
pub async fn renew(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    today: Date,
    ends_on: Option<Date>,
) -> ContractsResult<Agreement> {
    let current = agreements::get(&mut *conn, id).await?;
    if current.status != AgreementStatus::Active {
        return Err(ContractsError::Conflict(
            "only an active agreement can be renewed".into(),
        ));
    }
    let Some(end) = current.ends_on else {
        return Err(ContractsError::Conflict(
            "it has no end date, so it doesn't need renewing".into(),
        ));
    };
    if end >= today {
        return Err(ContractsError::Conflict(format!(
            "its term runs to {end}: renew it from {} on, or change its end date",
            end.next_day().unwrap_or(end)
        )));
    }
    let starts_on = end.next_day().unwrap_or(end);
    let ends_on = ends_on.unwrap_or(end + (end - current.starts_on) + time::Duration::days(1));
    if ends_on < starts_on {
        return Err(ContractsError::invalid(
            "endsOn",
            format!("on or after the new term's start, {starts_on}"),
        ));
    }
    let renewed: Option<Renewed> = sqlx::query_as(
        "UPDATE contract_agreements SET starts_on = $2, ends_on = $3, renewal_announced_for = NULL, \
                version = version + 1, updated_at = now() \
          WHERE id = $1 AND version = $4 \
          RETURNING id, org_id, name, starts_on, ends_on",
    )
    .bind(id)
    .bind(starts_on)
    .bind(ends_on)
    .bind(current.version)
    .fetch_optional(&mut *conn)
    .await?;
    let renewed = renewed.ok_or(ContractsError::VersionConflict)?;
    announce_renewed(&mut *conn, ctx, &renewed, false).await?;
    agreements::get(conn, id).await
}

/// What `core.contract.update` changes on an agreement; what's left out
/// stays as it is.
#[derive(Debug, Clone, Default)]
pub struct TermsChange {
    pub status: Option<AgreementStatus>,
    pub ends_on: Option<Date>,
    pub auto_renew: Option<bool>,
    pub renewal_notice_days: Option<i32>,
    pub notes: Option<String>,
}

/// Changes an agreement's status and terms (`core.contract.update`), such
/// as marking it active once it's signed. A new end date re-arms the
/// renewal notice. Runs in the caller's scope.
pub async fn update_terms(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    change: &TermsChange,
) -> ContractsResult<Agreement> {
    let current = agreements::get(&mut *conn, id).await?;
    let status = change.status.unwrap_or(current.status);
    let ends_on = change.ends_on.or(current.ends_on);
    if ends_on.is_some_and(|end| end < current.starts_on) {
        return Err(ContractsError::invalid(
            "endsOn",
            format!("on or after the start, {}", current.starts_on),
        ));
    }
    let notice = change
        .renewal_notice_days
        .unwrap_or(current.renewal_notice_days);
    if !(0..=365).contains(&notice) {
        return Err(ContractsError::invalid("renewalNoticeDays", "0 to 365"));
    }
    let notes = change.notes.clone().unwrap_or(current.notes.clone());
    if notes.chars().count() > 4000 {
        return Err(ContractsError::invalid("notes", "at most 4000 characters"));
    }
    let changed = sqlx::query(
        "UPDATE contract_agreements SET status = $2, ends_on = $3, auto_renew = $4, renewal_notice_days = $5, \
                notes = $6, version = version + 1, updated_at = now() \
          WHERE id = $1 AND version = $7",
    )
    .bind(id)
    .bind(status)
    .bind(ends_on)
    .bind(change.auto_renew.unwrap_or(current.auto_renew))
    .bind(notice)
    .bind(&notes)
    .bind(current.version)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if changed == 0 {
        return Err(ContractsError::VersionConflict);
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agreement.updated")
            .org(current.org_id)
            .target("agreement", id)
            .details(json!({
                "name": current.name, "kind": current.kind, "status": status,
                "previousStatus": current.status,
                "endsOn": ends_on.map(|d| d.to_string()),
            })),
    )
    .await?;
    agreements::get(conn, id).await
}

/// What a sweep did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub announced: usize,
    pub renewed: usize,
}

/// Announces renewals coming up and renews agreements that renew
/// automatically and have ended (system scope). Each is claimed once, so
/// several processes can sweep.
pub async fn sweep(conn: &mut PgConnection, today: Date) -> ContractsResult<Swept> {
    let mut swept = Swept::default();
    // Automatic renewals first: a term that rolled on isn't "due".
    let renewed: Vec<Renewed> = sqlx::query_as(
        "UPDATE contract_agreements \
            SET starts_on = ends_on + 1, \
                ends_on = ends_on + (ends_on - starts_on + 1), \
                renewal_announced_for = NULL, version = version + 1, updated_at = now() \
          WHERE status = 'active' AND auto_renew AND ends_on IS NOT NULL AND ends_on < $1 \
          RETURNING id, org_id, name, starts_on, ends_on",
    )
    .bind(today)
    .fetch_all(&mut *conn)
    .await?;
    let ctx = RequestContext::system(Via::System);
    for r in renewed {
        announce_renewed(&mut *conn, &ctx, &r, true).await?;
        swept.renewed += 1;
    }
    let due: Vec<Due> = sqlx::query_as(
        "UPDATE contract_agreements SET renewal_announced_for = ends_on \
          WHERE status = 'active' AND ends_on IS NOT NULL AND ends_on >= $1 \
            AND ends_on - renewal_notice_days <= $1 \
            AND renewal_announced_for IS DISTINCT FROM ends_on \
          RETURNING id, org_id, name, kind, ends_on, auto_renew, (ends_on - $1)::int AS days_left",
    )
    .bind(today)
    .fetch_all(&mut *conn)
    .await?;
    for d in due {
        outbox::emit(
            &mut *conn,
            DomainEvent {
                event_type: "contract.renewal_due",
                org_id: Some(d.org_id),
                subject_type: "agreement",
                subject_id: d.id,
                payload: json!({
                    "agreement_id": d.id,
                    "name": d.name,
                    "kind": d.kind,
                    "ends_on": d.ends_on.to_string(),
                    "days_left": d.days_left,
                    "auto_renew": d.auto_renew,
                }),
            },
        )
        .await?;
        swept.announced += 1;
    }
    Ok(swept)
}

/// How often agreements are looked at.
const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(3600);

/// Sweeps renewals until shutdown, while the module is on.
pub async fn run_sweeper(db: sqlx::PgPool, shutdown: tokio_util::sync::CancellationToken) {
    loop {
        if let Err(e) = sweep_once(&db).await {
            tracing::error!(error = %e, "agreement renewal sweep failed");
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(SWEEP_EVERY) => {}
        }
    }
}

async fn sweep_once(db: &sqlx::PgPool) -> ContractsResult<()> {
    let mut tx = huxley_db::begin_scoped(db, &huxley_db::OrgScope::System).await?;
    if huxley_modules::is_active(&mut tx, crate::MODULE)
        .await
        .map_err(|e| ContractsError::Sqlx(sqlx::Error::Protocol(e.to_string())))?
    {
        let today = time::OffsetDateTime::now_utc().date();
        let swept = sweep(&mut tx, today).await?;
        if swept != Swept::default() {
            tracing::info!(
                announced = swept.announced,
                renewed = swept.renewed,
                "agreement renewals"
            );
        }
    }
    tx.commit().await?;
    Ok(())
}
