//! Required packs: the built-in packs a module relies on (sc-197, sc-333,
//! ADR-011). A module's automations (review routing, the notices it
//! sends) are system workflows in built-in packs, so people can see,
//! copy and change them; without its packs, a module would quietly stop
//! doing them. Huxley installs each one itself at the top organization,
//! with its triggers on, the first time its module is on: when the
//! module is turned on, and at startup for instances where it already was.
//! Each is installed this way once (`builtin_pack_auto_installs`): if
//! someone removes it later, it stays removed, and the module's pages say
//! it isn't set up, with an Install button for people who may install packs.
//!
//! When a newer Huxley brings a newer version of one, it's upgraded on its
//! own, as long as nothing the pack installed was changed here
//! ([`upgrade_in`]). If something was (a workflow edited, a trigger
//! switched off, a workflow archived…), it isn't: Settings → Packs shows
//! the update as available, to review with its diff, like any pack.

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_packs::{Pack, Trust};
use serde::Serialize;
use serde_json::{Value as Json, json};
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::packs::{InstallChoices, InstallError};

/// Each built-in pack a module relies on: (module, pack key), installed
/// in this order.
pub const PACKS: &[(&str, &str)] = &[
    ("billing", "huxley/invoice-review"),
    ("expenses", "huxley/expense-approval"),
    ("expenses", "huxley/receipt-reading"),
    ("sales", "huxley/quote-review"),
    ("sales", "huxley/sales-notifications"),
    ("storefront", "huxley/storefront"),
    ("servicedesk", "huxley/servicedesk-escalations"),
    ("secret_links", "huxley/secret-links"),
    ("signing", "huxley/signing"),
    // Default reactions to events the modules' docs promise (sc-333).
    ("workforce", "huxley/certification-reminders"),
    ("contracts", "huxley/contract-renewals"),
    ("cmdb", "huxley/asset-warranties"),
    ("projects", "huxley/project-budget-alerts"),
    ("billing", "huxley/billing-credit-hold"),
    ("inventory", "huxley/inventory-stock-alerts"),
    // Approvals on the approval step (sc-333 slice 4).
    ("inventory", "huxley/purchase-approvals"),
    ("workforce", "huxley/workforce-approvals"),
    ("knowledge", "huxley/knowledge-reviews"),
    // sc-347: the decline notice the client health docs promise.
    ("cx", "huxley/client-health"),
    // sc-333 slice 5: automations that were hidden in code.
    ("development", "huxley/dev-git"),
    ("cmdb", "huxley/agent-inventory"),
    ("sales", "huxley/sales-fulfilment"),
    ("marketing", "huxley/marketing-bounces"),
    // sc-333 slice 6: client-facing compliance requests reach the client.
    ("grc", "huxley/compliance-requests"),
    // sc-357: telling reviewers about newly discovered devices.
    ("cmdb", "huxley/network-discovery"),
];

/// Whether `key` is one of them.
pub fn is_required(key: &str) -> bool {
    PACKS.iter().any(|(_, k)| *k == key)
}

async fn root(conn: &mut PgConnection) -> sqlx::Result<Uuid> {
    sqlx::query_scalar("SELECT id FROM organizations WHERE parent_id IS NULL")
        .fetch_one(conn)
        .await
}

/// Installs built-in pack `key` at the top organization with its triggers
/// on (an upgrade, if it's there already), and notes it was installed
/// this way. Returns the organization.
pub async fn install_at_root(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    expr: &huxley_expr::Engine,
    key: &str,
) -> Result<Uuid, InstallError> {
    let bytes = huxley_packs::builtin::bytes(key)
        .ok_or_else(|| InstallError::Content(format!("there's no built-in pack {key}")))?;
    let pack = Pack::read(bytes).map_err(|e| InstallError::Content(e.to_string()))?;
    let org_id = root(&mut *conn).await?;
    let trust = Trust::BuiltIn {
        publisher: pack.manifest.publisher.clone(),
    };
    // Put back to work: its workflows archived here come back first
    // (installing over an archived workflow is refused).
    let archived: Vec<Uuid> = sqlx::query_scalar(
        "SELECT w.id FROM pack_installs p \
           CROSS JOIN LATERAL jsonb_each_text(p.items->'workflows') AS i(key, id) \
           JOIN workflows w ON w.id = i.id::uuid \
          WHERE p.org_id = $1 AND p.pack_key = $2 AND w.status = 'archived'",
    )
    .bind(org_id)
    .bind(key)
    .fetch_all(&mut *conn)
    .await?;
    for id in archived {
        huxley_workflows::set_archived(&mut *conn, ctx, id, false)
            .await
            .map_err(|e| InstallError::Content(e.to_string()))?;
    }
    crate::packs::install(
        &mut *conn,
        ctx,
        expr,
        &pack,
        org_id,
        &trust,
        &InstallChoices {
            triggers_on: true,
            ..InstallChoices::default()
        },
    )
    .await?;
    // Kept, to roll back to, as installing by hand does.
    sqlx::query(
        "INSERT INTO pack_install_history (id, org_id, pack_key, version, bytes, installed_by) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (org_id, pack_key, version) DO UPDATE \
             SET bytes = EXCLUDED.bytes, installed_by = EXCLUDED.installed_by, installed_at = now()",
    )
    .bind(huxley_core::new_id())
    .bind(org_id)
    .bind(key)
    .bind(&pack.manifest.version)
    .bind(bytes)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO builtin_pack_auto_installs (pack_key, org_id) VALUES ($1, $2) \
         ON CONFLICT (pack_key) DO NOTHING",
    )
    .bind(key)
    .bind(org_id)
    .execute(&mut *conn)
    .await?;
    Ok(org_id)
}

/// Installs each pack whose module is on and that Huxley hasn't installed
/// this way before. A pack that's installed already (by hand, or by the
/// setup wizard) is only noted. Returns the keys installed. Idempotent.
pub async fn ensure_in(
    conn: &mut PgConnection,
    expr: &huxley_expr::Engine,
) -> Result<Vec<&'static str>, InstallError> {
    // One at a time: startup on several API processes, or a module turned
    // on twice at once, installs each pack once.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('huxley_required_packs'))")
        .execute(&mut *conn)
        .await?;
    let ctx = RequestContext::system(Via::System);
    let enabled = huxley_modules::enabled_set(&mut *conn)
        .await
        .map_err(|e| InstallError::Db(sqlx::Error::Protocol(e.to_string())))?;
    let mut installed = Vec::new();
    for &(module, key) in PACKS {
        if !enabled.contains(module) {
            continue;
        }
        let done: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM builtin_pack_auto_installs WHERE pack_key = $1)",
        )
        .bind(key)
        .fetch_one(&mut *conn)
        .await?;
        if done {
            continue;
        }
        let org_id = root(&mut *conn).await?;
        let there: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pack_installs WHERE org_id = $1 AND pack_key = $2)",
        )
        .bind(org_id)
        .bind(key)
        .fetch_one(&mut *conn)
        .await?;
        if there {
            sqlx::query(
                "INSERT INTO builtin_pack_auto_installs (pack_key, org_id) VALUES ($1, $2) \
                 ON CONFLICT (pack_key) DO NOTHING",
            )
            .bind(key)
            .bind(org_id)
            .execute(&mut *conn)
            .await?;
            continue;
        }
        install_at_root(&mut *conn, &ctx, expr, key).await?;
        huxley_db::audit::record(
            &mut *conn,
            &ctx,
            huxley_db::audit::AuditRecord::new("pack.auto_installed")
                .org(org_id)
                .details(json!({ "pack": key, "module": module })),
        )
        .await
        .map_err(|e| InstallError::Db(sqlx::Error::Protocol(e.to_string())))?;
        installed.push(key);
    }
    Ok(installed)
}

/// Upgrades each required pack of a module that's on to the version this
/// Huxley ships, where the installed one (at the top organization) is
/// older and nothing it installed was changed here
/// ([`crate::packs::untouched`]), none of its workflows archived. The rest
/// are left for someone to review: Settings → Packs offers the update. A
/// pack that was removed stays removed. Returns the keys upgraded.
pub async fn upgrade_in(
    conn: &mut PgConnection,
    expr: &huxley_expr::Engine,
) -> Result<Vec<&'static str>, InstallError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('huxley_required_packs'))")
        .execute(&mut *conn)
        .await?;
    let ctx = RequestContext::system(Via::System);
    let enabled = huxley_modules::enabled_set(&mut *conn)
        .await
        .map_err(|e| InstallError::Db(sqlx::Error::Protocol(e.to_string())))?;
    let org_id = root(&mut *conn).await?;
    let mut upgraded = Vec::new();
    for &(module, key) in PACKS {
        if !enabled.contains(module) || upgraded.contains(&key) {
            continue;
        }
        let Some(bytes) = huxley_packs::builtin::bytes(key) else {
            continue;
        };
        let installed: Option<String> = sqlx::query_scalar(
            "SELECT version FROM pack_installs WHERE org_id = $1 AND pack_key = $2",
        )
        .bind(org_id)
        .bind(key)
        .fetch_optional(&mut *conn)
        .await?;
        let Some(installed) = installed else {
            continue;
        };
        let pack = Pack::read(bytes).map_err(|e| InstallError::Content(e.to_string()))?;
        if crate::packs::compare_versions(&pack.manifest.version, &installed)
            != std::cmp::Ordering::Greater
        {
            continue;
        }
        let archived: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pack_installs p \
               CROSS JOIN LATERAL jsonb_each_text(p.items->'workflows') AS i(key, id) \
               JOIN workflows w ON w.id = i.id::uuid \
              WHERE p.org_id = $1 AND p.pack_key = $2 AND w.status = 'archived')",
        )
        .bind(org_id)
        .bind(key)
        .fetch_one(&mut *conn)
        .await?;
        if archived {
            continue;
        }
        // Each in a savepoint: one that can't be upgraded (it's logged)
        // doesn't hold up the others.
        let mut sp = sqlx::Connection::begin(&mut *conn).await?;
        match upgrade_one(&mut sp, &ctx, expr, &pack, org_id, key).await {
            Ok(false) => {
                sp.rollback().await?;
                continue;
            }
            Ok(true) => sp.commit().await?,
            Err(e) => {
                sp.rollback().await?;
                tracing::warn!(pack = key, error = %e, "couldn't upgrade a required pack");
                continue;
            }
        }
        huxley_db::audit::record(
            &mut *conn,
            &ctx,
            huxley_db::audit::AuditRecord::new("pack.auto_upgraded")
                .org(org_id)
                .details(json!({
                    "pack": key,
                    "module": module,
                    "from": installed,
                    "to": pack.manifest.version,
                })),
        )
        .await
        .map_err(|e| InstallError::Db(sqlx::Error::Protocol(e.to_string())))?;
        upgraded.push(key);
    }
    Ok(upgraded)
}

/// Upgrades `pack` if it's [`crate::packs::untouched`] here.
async fn upgrade_one(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    expr: &huxley_expr::Engine,
    pack: &Pack,
    org_id: Uuid,
    key: &str,
) -> Result<bool, InstallError> {
    let review = crate::packs::review(&mut *conn, expr, Uuid::nil(), pack, org_id, &[]).await?;
    if !crate::packs::untouched(&review) {
        return Ok(false);
    }
    install_at_root(&mut *conn, ctx, expr, key).await?;
    Ok(true)
}

/// [`ensure_in`] in a transaction of its own; failures are logged, never
/// fatal (startup and module changes go ahead).
pub async fn ensure(db: &PgPool) {
    let expr = huxley_expr::Engine::new();
    let result = async {
        let mut tx = begin_scoped(db, &OrgScope::System)
            .await
            .map_err(|e| InstallError::Db(sqlx::Error::Protocol(e.to_string())))?;
        let installed = ensure_in(&mut tx, &expr).await?;
        let upgraded = upgrade_in(&mut tx, &expr).await?;
        tx.commit().await?;
        Ok::<_, InstallError>((installed, upgraded))
    }
    .await;
    match result {
        Ok((installed, upgraded)) => {
            if !installed.is_empty() {
                tracing::info!(packs = ?installed, "installed the built-in packs modules rely on");
            }
            if !upgraded.is_empty() {
                tracing::info!(packs = ?upgraded, "upgraded the built-in packs modules rely on");
            }
        }
        Err(e) => tracing::warn!(error = %e, "couldn't install the built-in packs modules rely on"),
    }
}

/// Whether a module's built-in pack is doing its job.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RequiredPack {
    pub key: String,
    pub name: String,
    pub module: String,
    /// Installed at the top organization, with a published workflow whose
    /// automatic trigger is on.
    pub active: bool,
}

/// The state of each pack `module` relies on.
pub async fn status(conn: &mut PgConnection, module: &str) -> sqlx::Result<Vec<RequiredPack>> {
    let org_id = root(&mut *conn).await?;
    let mut out = Vec::new();
    for (m, key) in PACKS.iter().filter(|(m, _)| *m == module) {
        let Some(pack) = huxley_packs::builtin::list()
            .into_iter()
            .find(|p| p.manifest.key == *key)
        else {
            continue;
        };
        let items: Option<Json> = sqlx::query_scalar(
            "SELECT items FROM pack_installs WHERE org_id = $1 AND pack_key = $2",
        )
        .bind(org_id)
        .bind(key)
        .fetch_optional(&mut *conn)
        .await?;
        let workflows = items.as_ref().and_then(|i| i["workflows"].as_object());
        // A workflow the pack ships switched off (e.g. Development Git's
        // start-on-pull-request) is optional: it doesn't count.
        let ids: Vec<Uuid> = workflows.map_or_default(|m| {
            m.iter()
                .filter(|(k, _)| !ships_off(&pack, k))
                .filter_map(|(_, v)| v.as_str()?.parse().ok())
                .collect()
        });
        let active =
            workflows.is_some_and(|m| !m.is_empty()) && live_with_trigger(&mut *conn, &ids).await?;
        out.push(RequiredPack {
            key: (*key).to_owned(),
            name: pack.manifest.name,
            module: (*m).to_owned(),
            active,
        });
    }
    Ok(out)
}

/// Whether `pack` ships its workflow `key` with no automatic trigger on.
fn ships_off(pack: &Pack, key: &str) -> bool {
    pack.text(&format!("workflows/{key}.yaml"))
        .and_then(|t| huxley_hwf::parse_yaml(t).ok())
        .and_then(|d| serde_json::to_value(d).ok())
        .is_some_and(|d| !has_live_trigger(&d))
}

/// Whether a workflow document has an automatic trigger switched on.
fn has_live_trigger(document: &Json) -> bool {
    document["spec"]["triggers"]
        .as_array()
        .is_some_and(|triggers| {
            triggers
                .iter()
                .any(|t| t["type"] != "manual" && t["disabled"] != json!(true))
        })
}

/// Whether every one of these workflows is published, not archived, and
/// has an automatic trigger switched on.
async fn live_with_trigger(conn: &mut PgConnection, ids: &[Uuid]) -> sqlx::Result<bool> {
    let documents: Vec<Json> = sqlx::query_scalar(
        "SELECT v.document FROM workflows w \
           JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version \
          WHERE w.id = ANY($1) AND w.status = 'active'",
    )
    .bind(ids)
    .fetch_all(conn)
    .await?;
    Ok(documents.len() == ids.len() && documents.iter().all(has_live_trigger))
}
