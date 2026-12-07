//! Evidence for audits and GRC (design §6.10.8, §8.18): an organization's
//! Huxley agent posture and what ran on its devices, as one snapshot.
//! "Who can run code on our endpoints, and what did they run?" is a common
//! questionnaire item; GRC control tests (workflows) read this through
//! `core.agent.get_evidence` and record it as evidence.
//!
//! It holds metadata only: no script sources, outputs or secrets.

use serde::Serialize;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::registry::RegistryResult;

/// The longest period a snapshot covers.
pub const MAX_DAYS: i64 = 366;
/// Script groups listed (the totals count them all).
const MAX_SCRIPTS: i64 = 200;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentEvidence)]
pub struct Evidence {
    pub org_id: Uuid,
    pub provider_org_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub generated_at: OffsetDateTime,
    /// The period the runs cover, in days up to `generatedAt`.
    pub period_days: i64,
    pub root: Option<RootEvidence>,
    pub policy: Option<PolicyEvidence>,
    pub controls: ControlsEvidence,
    pub approvers: ApproverCounts,
    pub devices: DeviceCounts,
    pub runs: RunEvidence,
}

/// The provider's signing root.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentRootEvidence)]
pub struct RootEvidence {
    pub fingerprint: String,
    /// `offline` (hardware security keys) or `kms`.
    pub custody: String,
}

/// What the signed policy in force says about this organization.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentPolicyEvidence)]
#[allow(clippy::struct_excessive_bools)] // a report: each is a fact an auditor asks about
pub struct PolicyEvidence {
    pub version: u64,
    #[serde(with = "time::serde::rfc3339")]
    pub issued_at: OffsetDateTime,
    /// The most a device of this organization may do.
    pub ceiling: String,
    pub adhoc_allowed: bool,
    /// Approvals a script needs from the provider's approvers.
    pub quorum: u32,
    pub author_may_approve: bool,
    /// Both halves (passkey and ML-DSA-87) on every approval.
    pub require_post_quantum: bool,
    /// Approvals this organization's own approvers must add.
    pub client_quorum: u32,
    pub cli_only_scripts: usize,
    pub cli_only_adhoc: bool,
    pub revoked_approvals: usize,
}

/// The organization's own controls (set in the portal).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentControlsEvidence)]
pub struct ControlsEvidence {
    pub ceiling: String,
    pub adhoc_enabled: bool,
    pub co_approvals: i32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentApproverCounts)]
pub struct ApproverCounts {
    /// The provider's live approvers.
    pub provider: i64,
    /// Of them, how many have a post-quantum key.
    pub provider_post_quantum: i64,
    /// This organization's own live approvers (co-approval).
    pub client: i64,
}

#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentDeviceCounts)]
pub struct DeviceCounts {
    pub total: i64,
    /// By status: pending, active, quarantined, revoked.
    pub by_status: std::collections::BTreeMap<String, i64>,
    /// Active devices by installed ceiling.
    pub by_ceiling: std::collections::BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentRunEvidence)]
pub struct RunEvidence {
    pub total: i64,
    pub by_status: std::collections::BTreeMap<String, i64>,
    pub adhoc: i64,
    /// What ran, grouped by script version or ad-hoc run, newest first.
    pub scripts: Vec<ScriptRuns>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentScriptRuns)]
pub struct ScriptRuns {
    /// The script's name, or the ad-hoc run's title.
    pub name: String,
    pub script_id: Option<Uuid>,
    pub version: Option<i32>,
    pub adhoc_run_id: Option<Uuid>,
    pub runs: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub rejected: i64,
    /// Who approved it (the approvers' names).
    pub approvers: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub last_run_at: OffsetDateTime,
}

/// The snapshot for `org_id` over the last `days` days. Run in system
/// scope after the caller's permission at `org_id` is checked: the
/// provider's root, policy and approvers live above the organization.
pub async fn snapshot(
    conn: &mut PgConnection,
    org_id: Uuid,
    days: i64,
) -> RegistryResult<Evidence> {
    let days = days.clamp(1, MAX_DAYS);
    let now = OffsetDateTime::now_utc();
    let since = now - Duration::days(days);
    let provider = crate::policy::provider_of(&mut *conn, org_id).await?;
    let root = crate::policy::get_root(&mut *conn, provider)
        .await?
        .map(|r| RootEvidence {
            fingerprint: r.fingerprint,
            custody: r.custody,
        });
    let policy = crate::approvals::current_policy(&mut *conn, provider)
        .await?
        .map(|p| {
            let ceiling = p
                .ceilings
                .per_client
                .get(&org_id)
                .unwrap_or(&p.ceilings.default)
                .clone();
            PolicyEvidence {
                version: p.version,
                issued_at: OffsetDateTime::from_unix_timestamp(p.issued_at)
                    .unwrap_or(OffsetDateTime::UNIX_EPOCH),
                adhoc_allowed: ceiling == "scripts+adhoc"
                    && p.adhoc.enabled
                    && p.adhoc.per_client.get(&org_id) != Some(&false),
                ceiling,
                quorum: p.approvals.quorum.default.max(1),
                author_may_approve: p.approvals.quorum.author_may_approve,
                require_post_quantum: p.approvals.require_post_quantum,
                client_quorum: p.approvals.client_quorum.get(&org_id).copied().unwrap_or(0),
                cli_only_scripts: p.approvals.cli_only_scripts.len(),
                cli_only_adhoc: p.approvals.cli_only_adhoc,
                revoked_approvals: p.revoked_approvals.len(),
            }
        });
    let c = crate::controls::get(&mut *conn, org_id).await?;
    let controls = ControlsEvidence {
        ceiling: c.ceiling,
        adhoc_enabled: c.adhoc_enabled,
        co_approvals: c.co_approvals,
    };
    let (provider_approvers, provider_pq, client_approvers): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE client_org_id IS NULL), \
                count(*) FILTER (WHERE client_org_id IS NULL AND key ? 'mlDsa87'), \
                count(*) FILTER (WHERE client_org_id = $2) \
           FROM agent_approvers WHERE org_id = $1 AND revoked_at IS NULL",
    )
    .bind(provider)
    .bind(org_id)
    .fetch_one(&mut *conn)
    .await?;

    let devices = device_counts(&mut *conn, org_id).await?;
    let runs = run_evidence(&mut *conn, org_id, since).await?;
    Ok(Evidence {
        org_id,
        provider_org_id: provider,
        generated_at: now,
        period_days: days,
        root,
        policy,
        controls,
        approvers: ApproverCounts {
            provider: provider_approvers,
            provider_post_quantum: provider_pq,
            client: client_approvers,
        },
        devices,
        runs,
    })
}

async fn device_counts(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<DeviceCounts> {
    let mut devices = DeviceCounts::default();
    let rows: Vec<(String, Option<String>, i64)> = sqlx::query_as(
        "SELECT status::text, ceiling, count(*) FROM agent_devices WHERE org_id = $1 GROUP BY 1, 2",
    )
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    for (status, ceiling, n) in rows {
        devices.total += n;
        if status == "active" {
            *devices
                .by_ceiling
                .entry(ceiling.unwrap_or_else(|| "unknown".into()))
                .or_default() += n;
        }
        *devices.by_status.entry(status).or_default() += n;
    }

    Ok(devices)
}

#[derive(sqlx::FromRow)]
/// One script version's (or ad-hoc run's) runs in the period.
struct Group {
    name: String,
    script_id: Option<Uuid>,
    version: Option<i32>,
    adhoc_run_id: Option<Uuid>,
    runs: i64,
    succeeded: i64,
    failed: i64,
    rejected: i64,
    last_run_at: OffsetDateTime,
}

async fn run_evidence(
    conn: &mut PgConnection,
    org_id: Uuid,
    since: OffsetDateTime,
) -> RegistryResult<RunEvidence> {
    let mut runs = RunEvidence::default();
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT CASE WHEN status IN ('queued', 'delivered') AND expires_at <= now() THEN 'expired' ELSE status END, \
                count(*), count(*) FILTER (WHERE adhoc_run_id IS NOT NULL) \
           FROM agent_tasks WHERE org_id = $1 AND created_at >= $2 GROUP BY 1",
    )
    .bind(org_id)
    .bind(since)
    .fetch_all(&mut *conn)
    .await?;
    for (status, n, adhoc) in rows {
        runs.total += n;
        runs.adhoc += adhoc;
        runs.by_status.insert(status, n);
    }
    let groups: Vec<Group> = sqlx::query_as(
        "SELECT coalesce(s.name, a.title, '') AS name, t.script_id, t.version, t.adhoc_run_id, \
                count(*) AS runs, \
                count(*) FILTER (WHERE t.status = 'succeeded') AS succeeded, \
                count(*) FILTER (WHERE t.status IN ('failed', 'timed_out')) AS failed, \
                count(*) FILTER (WHERE t.status = 'rejected') AS rejected, \
                max(t.created_at) AS last_run_at \
           FROM agent_tasks t \
           LEFT JOIN scripts s ON s.id = t.script_id \
           LEFT JOIN agent_adhoc_runs a ON a.id = t.adhoc_run_id \
          WHERE t.org_id = $1 AND t.created_at >= $2 \
          GROUP BY 1, 2, 3, 4 ORDER BY max(t.created_at) DESC LIMIT $3",
    )
    .bind(org_id)
    .bind(since)
    .bind(MAX_SCRIPTS)
    .fetch_all(&mut *conn)
    .await?;
    for g in groups {
        let approvers: Vec<String> = sqlx::query_scalar(
            "SELECT p.name FROM agent_script_approvals x JOIN agent_approvers p ON p.id = x.approver_id \
              WHERE x.script_id = $1 AND x.version = $2 \
             UNION ALL \
             SELECT p.name FROM agent_adhoc_approvals x JOIN agent_approvers p ON p.id = x.approver_id \
              WHERE x.run_id = $3",
        )
        .bind(g.script_id)
        .bind(g.version)
        .bind(g.adhoc_run_id)
        .fetch_all(&mut *conn)
        .await?;
        runs.scripts.push(ScriptRuns {
            name: g.name,
            script_id: g.script_id,
            version: g.version,
            adhoc_run_id: g.adhoc_run_id,
            runs: g.runs,
            succeeded: g.succeeded,
            failed: g.failed,
            rejected: g.rejected,
            approvers,
            last_run_at: g.last_run_at,
        });
    }
    Ok(runs)
}
