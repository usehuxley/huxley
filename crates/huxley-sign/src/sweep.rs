//! The signing sweeper (ADR-136), every minute on a worker: expires
//! envelopes past their date, sends due reminders, and retries sealing
//! that failed.

use std::time::Duration as StdDuration;

use huxley_crypto::Crypto;
use huxley_db::{OrgScope, begin_scoped};
use huxley_email::{Email, Mailer};
use huxley_storage::Storage;
use serde_json::json;
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::SignResult;
use crate::envelopes;
use crate::trail::{self, Origin};

const EVERY: StdDuration = StdDuration::from_secs(60);

impl std::fmt::Debug for Sweeper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sweeper").finish_non_exhaustive()
    }
}

/// What the sweeper needs.
#[derive(Clone)]
pub struct Sweeper {
    pub db: PgPool,
    pub storage: Storage,
    pub crypto: Crypto,
    pub mailer: Mailer,
    pub portal_url: Option<String>,
}

/// Runs until `shutdown`.
pub async fn run(s: Sweeper, shutdown: CancellationToken) {
    loop {
        if let Err(e) = once(&s).await {
            tracing::warn!(error = %e, "the signing sweep failed");
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(EVERY) => {}
        }
    }
}

fn send(mailer: &Mailer, mail: Vec<Email>) {
    if mailer.enabled() {
        for m in mail {
            mailer.send_later(m);
        }
    }
}

/// One sweep.
///
/// # Errors
/// Database errors.
pub async fn once(s: &Sweeper) -> SignResult<()> {
    {
        let mut tx = begin_scoped(&s.db, &OrgScope::System).await?;
        let on = huxley_modules::is_active(&mut tx, crate::MODULE)
            .await
            .unwrap_or(false);
        tx.commit().await?;
        if !on {
            return Ok(());
        }
    }
    expire(s).await?;
    expiring(s).await?;
    remind(s).await?;
    let due: Vec<Uuid> = {
        let mut tx = begin_scoped(&s.db, &OrgScope::System).await?;
        let ids = sqlx::query_scalar(
            "SELECT id FROM sign_envelopes WHERE status = 'completed' AND sealed_at IS NULL \
             AND (seal_retry_at IS NULL OR seal_retry_at <= now()) ORDER BY completed_at LIMIT 20",
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        ids
    };
    for id in due {
        match crate::finalize::run(&s.db, &s.storage, &s.crypto, s.portal_url.as_deref(), id).await
        {
            Ok(mail) => send(&s.mailer, mail),
            Err(e) => tracing::warn!(envelope = %id, error = %e, "sealing retry failed"),
        }
    }
    Ok(())
}

async fn expire(s: &Sweeper) -> SignResult<()> {
    let mut tx = begin_scoped(&s.db, &OrgScope::System).await?;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM sign_envelopes WHERE status = 'sent' AND expires_at <= now() \
         ORDER BY expires_at LIMIT 50 FOR UPDATE SKIP LOCKED",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut mail = Vec::new();
    for id in ids {
        let env = envelopes::get(&mut tx, id).await?;
        sqlx::query(
            "UPDATE sign_envelopes SET status = 'expired', expired_at = now(), next_reminder_at = NULL, \
             updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        trail::append(&mut tx, id, "expired", &Origin::system(), json!({})).await?;
        mail.extend(envelopes::stopped_mail(
            &env,
            &format!("“{}” expired before everyone signed it.", env.title),
            None,
        ));
        let env = envelopes::get(&mut tx, id).await?;
        crate::signer::emit_finished(&mut tx, &env, "envelope.expired", None, None).await?;
    }
    tx.commit().await?;
    send(&s.mailer, mail);
    Ok(())
}

/// How long before a sent envelope expires `envelope.expiring` is raised.
const EXPIRING_WITHIN: &str = "3 days";

/// Raises `envelope.expiring` once for sent envelopes that expire within
/// [`EXPIRING_WITHIN`], for workflows (sc-333): e.g. remind the signers
/// or tell the sender.
async fn expiring(s: &Sweeper) -> SignResult<()> {
    let mut tx = begin_scoped(&s.db, &OrgScope::System).await?;
    let ids: Vec<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "UPDATE sign_envelopes SET expiring_notified_at = now() \
          WHERE id IN (SELECT id FROM sign_envelopes WHERE status = 'sent' \
                         AND expiring_notified_at IS NULL AND expires_at > now() \
                         AND expires_at <= now() + interval '{EXPIRING_WITHIN}' \
                       ORDER BY expires_at LIMIT 50 FOR UPDATE SKIP LOCKED) \
          RETURNING id"
    )))
    .fetch_all(&mut *tx)
    .await?;
    for id in ids {
        let env = envelopes::get(&mut tx, id).await?;
        let waiting = env
            .recipients
            .iter()
            .filter(|r| {
                r.role == envelopes::Role::Signer
                    && !matches!(r.status, envelopes::RecipientStatus::Signed)
            })
            .count();
        envelopes::emit(
            &mut tx,
            &env,
            "envelope.expiring",
            None,
            Some(json!({
                "expiresAt": env.expires_at.map(time::OffsetDateTime::unix_timestamp),
                "waitingFor": waiting,
            })),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn remind(s: &Sweeper) -> SignResult<()> {
    let mut tx = begin_scoped(&s.db, &OrgScope::System).await?;
    let due: Vec<(Uuid, Uuid, i32)> = sqlx::query_as(
        "SELECT id, org_id, reminder_days FROM sign_envelopes WHERE status = 'sent' AND next_reminder_at <= now() \
         AND reminder_days IS NOT NULL ORDER BY next_reminder_at LIMIT 50 FOR UPDATE SKIP LOCKED",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut mail = Vec::new();
    for (id, org, days) in due {
        sqlx::query(
            "UPDATE sign_envelopes SET next_reminder_at = now() + make_interval(days => $2) WHERE id = $1",
        )
        .bind(id)
        .bind(days)
        .execute(&mut *tx)
        .await?;
        let Ok(links) = envelopes::links_for(&mut tx, org, s.portal_url.as_deref()).await else {
            continue;
        };
        // The hour's grace doesn't apply to scheduled reminders' own pace;
        // a reminder by hand within the hour holds this one back.
        if let Ok(m) = envelopes::remind(&mut tx, &Origin::system(), id, &links, None).await {
            mail.extend(m);
        }
    }
    tx.commit().await?;
    send(&s.mailer, mail);
    Ok(())
}
