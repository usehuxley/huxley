//! The Huxley Agent in workflows (design §6.10.5.5): running approved
//! scripts on devices, and reading devices, tasks and inventory.
//!
//! `core.agent.run_script` builds tasks through the same dispatch the API
//! uses (each one checked as the device will check it), linked to the step
//! attempt so a retried job finds them instead of running twice, and waits
//! by checking the tasks every few seconds until every device has
//! finished. Devices only ever run what the org root's policy and the
//! script's approvals allow; the workflow can't widen that.

use std::time::Duration as StdDuration;

use huxley_agent_gateway::dispatch::{self, NewTasks, StepLink, TaskView};
use huxley_agent_gateway::registry::{self, RegistryError};
use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value as Json, json};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::journal::Record;
use crate::step::Executed;
use crate::triage::{id, internal};
use crate::walk::error;
use crate::{Engine, EngineResult};

/// How often a waiting step looks at its tasks.
const POLL: Duration = Duration::seconds(10);
/// Statuses a task doesn't leave.
const FINISHED: &[&str] = &["succeeded", "failed", "timed_out", "rejected", "expired"];

fn agent_error(e: RegistryError) -> Json {
    match e {
        RegistryError::NotFound => error("not_found", "not found here"),
        RegistryError::Invalid(message) => error("agent", message),
        other => internal(other),
    }
}

fn task_json(t: &TaskView) -> Json {
    json!({
        "id": t.id,
        "deviceId": t.device_id,
        "hostname": t.hostname,
        "scriptId": t.script_id,
        "version": t.version,
        "status": t.status,
        "exitCode": t.exit_code,
        "stdout": t.stdout,
        "stderr": t.stderr,
        "outputTruncated": t.output_truncated,
        "reason": t.reason,
    })
}

fn output(tasks: &[TaskView]) -> Json {
    json!({
        "tasks": tasks.iter().map(task_json).collect::<Vec<_>>(),
        "allSucceeded": !tasks.is_empty() && tasks.iter().all(|t| t.status == "succeeded"),
    })
}

fn number(input: &Json, key: &str) -> Result<Option<u32>, Json> {
    match &input[key] {
        Json::Null => Ok(None),
        v => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| error("input", format!("{key} is a whole number"))),
    }
}

/// The vault item filling each secret slot: `{ slot: item id }`. Only the
/// items' IDs pass through the workflow; their values never do.
fn secret_refs(input: &Json) -> Result<std::collections::BTreeMap<String, Uuid>, Json> {
    let wrong = || {
        error(
            "input",
            "secrets maps each of the script's secret slots to a vault item's id",
        )
    };
    match &input["secrets"] {
        Json::Null => Ok(std::collections::BTreeMap::new()),
        Json::Object(map) => map
            .iter()
            .map(|(slot, item)| {
                item.as_str()
                    .and_then(|s| s.trim().parse().ok())
                    .map(|id| (slot.clone(), id))
                    .ok_or_else(wrong)
            })
            .collect(),
        _ => Err(wrong()),
    }
}

/// Device IDs from a list of IDs (or of objects with an `id`).
fn device_ids(input: &Json) -> Result<Vec<Uuid>, Json> {
    let list = match &input["devices"] {
        Json::Array(items) => items.clone(),
        Json::String(s) => vec![Json::String(s.clone())],
        _ => return Err(error("input", "devices is a list of device ids")),
    };
    list.iter()
        .map(|v| {
            v.as_str()
                .or_else(|| v["id"].as_str())
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| error("input", "devices is a list of device ids"))
        })
        .collect()
}

impl Engine {
    /// The step job of `core.agent.run_script`.
    pub(crate) async fn park_agent_run(
        &self,
        run_id: Uuid,
        org_id: Uuid,
        record: &Record,
        input: &Json,
        timeout: Option<StdDuration>,
    ) -> EngineResult<Executed> {
        let link = StepLink {
            run_id,
            step_key: record.step_key.clone(),
            attempt: record.attempt,
        };
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let existing = dispatch::tasks_for_step(&mut tx, &link)
            .await
            .map_err(|e| crate::EngineError::Document(e.to_string()))?;
        tx.commit().await?;
        if existing.is_empty() {
            return Ok(match self.start_agent_run(org_id, &link, input).await {
                Ok(tasks) if input["wait"] == Json::Bool(false) => Executed::Done(output(&tasks)),
                Ok(_) => {
                    let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
                    sqlx::query(
                        "UPDATE step_runs SET status = 'waiting' \
                          WHERE run_id = $1 AND step_key = $2 AND attempt = $3 AND status = 'running'",
                    )
                    .bind(run_id)
                    .bind(&record.step_key)
                    .bind(record.attempt)
                    .execute(&mut *tx)
                    .await?;
                    tx.commit().await?;
                    Executed::NotYet(OffsetDateTime::now_utc() + POLL)
                }
                Err(failure) => Executed::Failed(failure),
            });
        }
        if existing
            .iter()
            .all(|t| FINISHED.contains(&t.status.as_str()))
        {
            return Ok(Executed::Done(output(&existing)));
        }
        // Long enough for an offline device to pick the task up and run it,
        // unless the step sets its own timeout.
        let started = existing
            .iter()
            .map(|t| t.created_at)
            .min()
            .unwrap_or_else(OffsetDateTime::now_utc);
        let deadline = if let Some(t) = timeout {
            started + Duration::try_from(t).unwrap_or(Duration::hours(1))
        } else {
            let run_for = i64::from(
                number(input, "timeout_secs")
                    .ok()
                    .flatten()
                    .unwrap_or(dispatch::DEFAULT_TIMEOUT_SECS),
            );
            existing
                .iter()
                .map(|t| t.expires_at)
                .max()
                .unwrap_or(started)
                + Duration::seconds(run_for + 60)
        };
        let now = OffsetDateTime::now_utc();
        if now >= deadline {
            let mut failure = error("timeout", "not every device finished in time");
            failure["tasks"] = output(&existing)["tasks"].clone();
            return Ok(Executed::Failed(failure));
        }
        Ok(Executed::NotYet((now + POLL).min(deadline)))
    }

    /// Builds the tasks: the script by key, devices in the run's
    /// organization or below only.
    async fn start_agent_run(
        &self,
        org_id: Uuid,
        link: &StepLink,
        input: &Json,
    ) -> Result<Vec<TaskView>, Json> {
        let key = input["script"].as_str().map_or_default(str::trim);
        if key.is_empty() {
            return Err(error("input", "script is the library script's key"));
        }
        let devices = device_ids(input)?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let script = huxley_scripts::find(&mut tx, org_id, key)
            .await
            .map_err(internal)?
            .ok_or_else(|| {
                error(
                    "definition",
                    format!("there's no published script `{key}` here"),
                )
            })?;
        let orgs: Vec<Uuid> =
            sqlx::query_scalar("SELECT org_id FROM agent_devices WHERE id = ANY($1)")
                .bind(&devices)
                .fetch_all(&mut *tx)
                .await
                .map_err(internal)?;
        if orgs.len() != devices.len() || orgs.iter().any(|o| !subtree.contains(o)) {
            return Err(error("not_found", "a device isn't in this organization"));
        }
        let version = match &input["version"] {
            Json::Null => None,
            v => Some(
                v.as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .ok_or_else(|| error("input", "version is a whole number"))?,
            ),
        };
        let request = NewTasks {
            script_id: script.id,
            version,
            device_ids: devices,
            parameters: match &input["parameters"] {
                Json::Null => json!({}),
                p => p.clone(),
            },
            timeout_secs: number(input, "timeout_secs")?,
            expires_in_minutes: number(input, "expires_in_minutes")?,
            secrets: secret_refs(input)?,
            confirmation: None,
        };
        self.may_reveal(&mut tx, link.run_id, &request).await?;
        let ctx = RequestContext::system(Via::Workflow);
        let tasks =
            dispatch::create_tasks(&mut tx, &self.crypto, &ctx, &request, Some(link), false)
                .await
                .map_err(agent_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(tasks)
    }

    /// Whoever the run acts as (the person who started it, or the
    /// workflow's run-as service account) may reveal every vault item the
    /// run uses (the ones it names, and the bindings' for bound slots):
    /// `vault:reveal` where each item is, with the vault module on there.
    async fn may_reveal(
        &self,
        conn: &mut sqlx::PgConnection,
        run_id: Uuid,
        request: &NewTasks,
    ) -> Result<(), Json> {
        let items = dispatch::run_secret_item_orgs(&mut *conn, request)
            .await
            .map_err(agent_error)?;
        if items.is_empty() {
            return Ok(());
        }
        let actor: Option<Uuid> = sqlx::query_scalar("SELECT actor_id FROM runs WHERE id = $1")
            .bind(run_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(internal)?
            .flatten();
        let Some(actor) = actor else {
            return Err(error(
                "forbidden",
                "filling secrets from the vault needs a run with an identity: start it yourself, or set the workflow's run-as service account",
            ));
        };
        let principal = huxley_authz::load_principal(&mut *conn, actor)
            .await
            .map_err(internal)?;
        for (item, org) in items {
            let path = huxley_authz::org_path(&mut *conn, org)
                .await
                .map_err(internal)?;
            let on = huxley_modules::is_active_at(&mut *conn, huxley_vault::MODULE, org)
                .await
                .map_err(internal)?;
            if !on || !principal.can_at_path(huxley_authz::permissions::VAULT_REVEAL, &path) {
                return Err(error(
                    "forbidden",
                    format!(
                        "the run's identity may not reveal the vault item {item} (it needs vault:reveal there)"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// `core.agent.get_task`.
    pub(crate) async fn agent_get_task(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let task_id = id(input, "task_id")?.ok_or_else(|| error("input", "task_id is required"))?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let task = dispatch::get_task(&mut tx, task_id)
            .await
            .map_err(agent_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(task_json(&task))
    }

    /// `core.agent.list_devices`.
    pub(crate) async fn agent_list_devices(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let devices = registry::list_devices(&mut tx).await.map_err(agent_error)?;
        tx.commit().await.map_err(internal)?;
        let status = input["status"].as_str();
        let os = input["os"].as_str();
        // Devices not seen for this long (sc-333): `agent.device_offline`
        // comes after ten minutes; a scheduled workflow picks its own wait.
        let unseen = match &input["offline_minutes"] {
            Json::Null => None,
            v => Some(
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                    .filter(|m| (1..=525_600).contains(m))
                    .ok_or_else(|| {
                        error(
                            "input",
                            "offline_minutes is a whole number from 1 to 525600",
                        )
                    })?,
            ),
        };
        let cutoff = unseen.map(|m| OffsetDateTime::now_utc() - Duration::minutes(m));
        let devices: Vec<Json> = devices
            .iter()
            .filter(|d| status.is_none_or(|s| d.status.as_str() == s))
            .filter(|d| os.is_none_or(|o| d.os == o))
            .filter(|d| cutoff.is_none_or(|c| d.last_seen_at.is_none_or(|seen| seen < c)))
            .map(|d| serde_json::to_value(d).unwrap_or(Json::Null))
            .collect();
        Ok(json!({ "devices": devices }))
    }

    /// `core.agent.revoke_device` and `core.agent.quarantine_device`: a
    /// device at the run's organization or below stops being trusted (for
    /// incident response, e.g. from an EDR alert). There's no approve step:
    /// only staff bring a device back (sc-333). Output: the device.
    pub(crate) async fn agent_contain_device(
        &self,
        org_id: Uuid,
        input: &Json,
        revoke: bool,
    ) -> Result<Json, Json> {
        let device =
            id(input, "device_id")?.ok_or_else(|| error("input", "device_id is required"))?;
        let reason = match &input["reason"] {
            Json::Null => None,
            Json::String(s) => Some(s.clone()),
            _ => return Err(error("input", "reason is text")),
        };
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        registry::get_device(&mut tx, device)
            .await
            .map_err(agent_error)?;
        tx.commit().await.map_err(internal)?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let done = if revoke {
            registry::revoke_device(&mut tx, &ctx, device, reason.as_deref()).await
        } else {
            registry::quarantine_device(&mut tx, &ctx, device, reason.as_deref()).await
        }
        .map_err(agent_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(serde_json::to_value(done).unwrap_or(Json::Null))
    }

    /// `core.agent.get_inventory`.
    pub(crate) async fn agent_get_inventory(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let device =
            id(input, "device_id")?.ok_or_else(|| error("input", "device_id is required"))?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let inventory = registry::get_inventory(&mut tx, device)
            .await
            .map_err(agent_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(serde_json::to_value(inventory).unwrap_or(Json::Null))
    }

    /// `core.agent.sync_inventory`: a device at the run's organization or
    /// below, merged into the CMDB in system scope once it's known to be
    /// one the run may sync (as the upkeep loop did before, sc-333).
    pub(crate) async fn agent_sync_inventory(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let device =
            id(input, "device_id")?.ok_or_else(|| error("input", "device_id is required"))?;
        let create_missing = match &input["create_missing"] {
            Json::Null => true,
            Json::Bool(b) => *b,
            Json::String(s) if s == "true" || s == "false" => s == "true",
            _ => return Err(error("input", "create_missing is true or false")),
        };
        let conflict = match &input["conflict"] {
            Json::Null => "manual_wins".to_owned(),
            Json::String(s) if s == "manual_wins" || s == "source_wins" => s.clone(),
            _ => return Err(error("input", "conflict is manual_wins or source_wins")),
        };
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let device_org: Option<Uuid> =
            sqlx::query_scalar("SELECT org_id FROM agent_devices WHERE id = $1")
                .bind(device)
                .fetch_optional(&mut *tx)
                .await
                .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        let device_org =
            device_org.ok_or_else(|| error("not_found", "there's no such device here"))?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, huxley_cmdb::MODULE, device_org)
            .await
            .map_err(internal)?;
        if !on {
            return Err(error("module_disabled", "Assets and CMDB is turned off"));
        }
        let ctx = RequestContext::system(Via::Workflow);
        let synced = huxley_agent_gateway::cmdb_sync::sync_device(
            &mut tx,
            &ctx,
            device,
            &huxley_agent_gateway::cmdb_sync::SyncOptions {
                create_missing,
                conflict,
            },
        )
        .await
        .map_err(agent_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(match synced {
            Some(synced) => {
                let mut out = serde_json::to_value(synced).map_err(internal)?;
                out["synced"] = json!(true);
                out
            }
            None => json!({ "deviceId": device, "synced": false, "outcome": "no_inventory" }),
        })
    }

    /// `core.agent.get_evidence`: for the run's organization, or one below
    /// it. Read in system scope once the organization is known to be in
    /// the run's subtree: the provider's root, policy and approvers live
    /// above a client.
    pub(crate) async fn agent_get_evidence(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let target = id(input, "org_id")?.unwrap_or(org_id);
        let days = match &input["days"] {
            Json::Null => 30,
            v => v
                .as_i64()
                .filter(|d| (1..=huxley_agent_gateway::evidence::MAX_DAYS).contains(d))
                .ok_or_else(|| error("input", "days is a whole number from 1 to 366"))?,
        };
        let subtree = self.subtree(org_id).await?;
        if !subtree.contains(&target) {
            return Err(error("not_found", "not found here"));
        }
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let evidence = huxley_agent_gateway::evidence::snapshot(&mut tx, target, days)
            .await
            .map_err(agent_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(serde_json::to_value(evidence).unwrap_or(Json::Null))
    }
}
