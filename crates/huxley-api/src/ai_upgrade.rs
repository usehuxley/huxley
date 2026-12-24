//! Converting ADR-031 AI providers into AI provider integrations (ADR-140),
//! once, on startup: each `ai_providers` row becomes an integration (reused
//! when the same one is at or above), a connection holding its key (shared
//! below, as the provider served everything below), its budget, Settings →
//! AI's choice for its use, and for chat the `ai_model` variable. The row
//! is deleted in the same transaction, so a conversion happens once.

use huxley_ai::settings::{self, Provision};
use huxley_ai::{ProviderKind, Use};
use huxley_core::{RequestContext, Via};
use huxley_crypto::{Binding, Crypto};
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

/// An `ai_providers` row.
#[derive(sqlx::FromRow)]
struct Legacy {
    id: Uuid,
    org_id: Uuid,
    kind: ProviderKind,
    model: String,
    base_url: Option<String>,
    deployment: Option<String>,
    key_sealed: Vec<u8>,
    monthly_token_budget: Option<i64>,
    purpose: Use,
}

/// Converts every row left; returns how many were converted. A row that
/// fails is logged and left for the next start.
pub async fn convert(db: &PgPool, crypto: &Crypto) -> usize {
    let rows: Vec<Legacy> = match async {
        let mut tx = begin_scoped(db, &OrgScope::System)
            .await
            .map_err(|e| e.to_string())?;
        let rows = sqlx::query_as(
            "SELECT p.id, p.org_id, p.kind, p.model, p.base_url, p.deployment, p.key_sealed, \
                    p.monthly_token_budget, p.purpose \
               FROM ai_providers p JOIN organizations o ON o.id = p.org_id \
              ORDER BY nlevel(o.path), p.purpose",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())?;
        Ok::<_, String>(rows)
    }
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(error = %e, "couldn't read the AI providers to convert");
            return 0;
        }
    };
    let mut done = 0;
    for row in rows {
        match convert_one(db, crypto, &row).await {
            Ok(()) => done += 1,
            Err(e) => {
                tracing::warn!(error = %e, provider = %row.id, org = %row.org_id,
                    "couldn't convert an AI provider to an integration");
            }
        }
    }
    if done > 0 {
        tracing::info!(
            count = done,
            "converted AI providers to AI provider integrations (ADR-140)"
        );
    }
    done
}

async fn convert_one(db: &PgPool, crypto: &Crypto, row: &Legacy) -> Result<(), String> {
    let key = crypto
        .decrypt(
            Binding {
                purpose: huxley_ai::store::LEGACY_KEY_PURPOSE,
                record: row.id,
            },
            &row.key_sealed,
        )
        .await
        .map_err(|e| e.to_string())?;
    let key = String::from_utf8_lossy(&key).into_owned();
    // Azure routes by deployment: the deployment's name is the model now.
    let model = row
        .deployment
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .unwrap_or(&row.model);
    let ctx = RequestContext::system(Via::System);
    let fail = |e: &dyn std::fmt::Display| e.to_string();
    let mut tx = begin_scoped(db, &OrgScope::System)
        .await
        .map_err(|e| fail(&e))?;
    let made = settings::provision(
        &mut tx,
        crypto,
        &ctx,
        row.org_id,
        &Provision {
            provider: row.kind,
            key: row.kind.key(),
            url: row.base_url.as_deref(),
            api_key: Some(&key),
            model: Some(model),
            monthly_token_budget: row.monthly_token_budget,
            uses: &[row.purpose],
        },
    )
    .await
    .map_err(|e| fail(&e))?;
    sqlx::query(
        "UPDATE ai_calls SET integration_id = $2, connection_id = $3, provider_id = NULL \
          WHERE provider_id = $1",
    )
    .bind(row.id)
    .bind(made.integration_id)
    .bind(made.connection_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| fail(&e))?;
    sqlx::query("DELETE FROM ai_providers WHERE id = $1")
        .bind(row.id)
        .execute(&mut *tx)
        .await
        .map_err(|e| fail(&e))?;
    audit::record(
        &mut tx,
        &ctx,
        AuditRecord::new("ai.provider_converted")
            .org(row.org_id)
            .target("connection", made.connection_id)
            .details(json!({
                "use": row.purpose,
                "integration": made.integration,
                "connection": made.connection,
                "model": model,
            })),
    )
    .await
    .map_err(|e| fail(&e))?;
    tx.commit().await.map_err(|e| fail(&e))?;
    Ok(())
}
