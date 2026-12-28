//! Network discovery scans in workflows (ADR-158 §7, slice D4):
//! `core.discovery.scan`, `core.discovery.list_profiles` and
//! `core.discovery.missing_devices`, the `cmdb` module's.
//!
//! A scan goes through the same gates as one from the API (the
//! collector's own config, the MSP's opt-in, the client's off switch and
//! the signed policy). Only profile ids pass through the workflow: its
//! collectors are always the profile's own organization's devices.

use std::time::Duration as StdDuration;

use huxley_agent_gateway::dispatch::StepLink;
use huxley_agent_gateway::registry::RegistryError;
use huxley_agent_gateway::scans::{self, ProfileScan, ScanView};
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

/// How often a waiting scan step looks at its scan.
const POLL: Duration = Duration::seconds(10);

fn scan_error(e: RegistryError) -> Json {
    match e {
        RegistryError::NotFound => error("not_found", "there's no such profile here"),
        RegistryError::Invalid(message) => error("discovery", message),
        other => internal(other),
    }
}

fn texts(input: &Json, key: &str) -> Result<Vec<String>, Json> {
    match &input[key] {
        Json::Null => Ok(Vec::new()),
        Json::String(s) => Ok(vec![s.trim().to_owned()]),
        Json::Array(items) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(|s| s.trim().to_owned())
                    .ok_or_else(|| error("input", format!("{key} is a list of text")))
            })
            .collect(),
        _ => Err(error("input", format!("{key} is a list of text"))),
    }
}

fn flag(input: &Json, key: &str) -> Result<Option<bool>, Json> {
    match &input[key] {
        Json::Null => Ok(None),
        Json::Bool(b) => Ok(Some(*b)),
        Json::String(s) if s == "true" || s == "false" => Ok(Some(s == "true")),
        _ => Err(error("input", format!("{key} is true or false"))),
    }
}

fn output(s: &ScanView) -> Json {
    json!({
        "scanId": s.id,
        "profileId": s.profile_id,
        "deviceId": s.device_id,
        "status": s.status,
        "succeeded": s.status == "succeeded",
        "reason": s.reason,
        "found": s.hosts,
        "refusedRanges": s.refused_ranges,
        "stats": s.stats,
    })
}

impl Engine {
    /// The step job of `core.discovery.scan`: starts the profile's scan,
    /// then (unless `wait` is false) checks it every few seconds until it
    /// has finished, following it when a collector hands it on.
    pub(crate) async fn park_discovery_scan(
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
        let existing = scans::for_step(&mut tx, &link)
            .await
            .map_err(|e| crate::EngineError::Document(e.to_string()))?;
        tx.commit().await?;
        let Some(scan) = existing else {
            return Ok(
                match self.start_discovery_scan(org_id, &link, input).await {
                    Ok(scan) if input["wait"] == Json::Bool(false) => Executed::Done(output(&scan)),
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
                },
            );
        };
        if input["wait"] == Json::Bool(false)
            || (scan.announced_at.is_some() && scan.reissued_as.is_none())
        {
            return Ok(Executed::Done(output(&scan)));
        }
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let started: Option<OffsetDateTime> = sqlx::query_scalar(
            "SELECT min(created_at) FROM discovery_scans WHERE run_id = $1 AND step_key = $2 AND attempt = $3",
        )
        .bind(run_id)
        .bind(&record.step_key)
        .bind(record.attempt)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        let started = started.unwrap_or(scan.created_at);
        // Long enough for the last collector to take the job, run it to its
        // own limit and send its results, unless the step sets a timeout.
        let deadline = match timeout {
            Some(t) => started + Duration::try_from(t).unwrap_or(Duration::hours(1)),
            None => {
                scan.expires_at.unwrap_or(scan.created_at)
                    + Duration::seconds(i64::from(scan.max_duration_secs.unwrap_or(900)) + 660)
            }
        };
        let now = OffsetDateTime::now_utc();
        if now >= deadline {
            let mut failure = error("timeout", "the scan didn't finish in time");
            failure["scan"] = output(&scan);
            return Ok(Executed::Failed(failure));
        }
        Ok(Executed::NotYet((now + POLL).min(deadline)))
    }

    /// Starts the scan of a profile at the run's organization or below.
    async fn start_discovery_scan(
        &self,
        org_id: Uuid,
        link: &StepLink,
        input: &Json,
    ) -> Result<ScanView, Json> {
        let profile =
            id(input, "profile_id")?.ok_or_else(|| error("input", "profile_id is required"))?;
        let ask = ProfileScan {
            collector: id(input, "collector")?,
            ranges: texts(input, "ranges")?,
            methods: texts(input, "methods")?,
        };
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let org = scans::profile_org(&mut tx, profile)
            .await
            .map_err(scan_error)?
            .filter(|o| subtree.contains(o))
            .ok_or_else(|| error("not_found", "there's no such profile here"))?;
        tx.commit().await.map_err(internal)?;
        self.discovery_module_on(org).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let scan = scans::start_profile(
            &mut tx,
            &self.crypto,
            &ctx,
            profile,
            &ask,
            Some(link.clone()),
        )
        .await
        .map_err(scan_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(scan)
    }

    /// The organizations of the run's subtree (or of `org_id` in it) with
    /// Assets and CMDB on.
    async fn discovery_orgs(&self, org_id: Uuid, input: &Json) -> Result<Vec<Uuid>, Json> {
        let subtree = self.subtree(org_id).await?;
        let orgs = match id(input, "org_id")? {
            Some(target) if !subtree.contains(&target) => {
                return Err(error("not_found", "there's no such organization here"));
            }
            Some(target) => self.subtree(target).await?,
            None => subtree,
        };
        let mut on = Vec::with_capacity(orgs.len());
        for org in orgs {
            if self.module_on(huxley_cmdb::MODULE, org).await? {
                on.push(org);
            }
        }
        Ok(on)
    }

    /// `core.discovery.list_profiles`.
    pub(crate) async fn discovery_list_profiles(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let enabled = flag(input, "enabled")?;
        let allowed = flag(input, "allowed")?;
        let site = id(input, "site_id")?;
        let mut orgs = self.discovery_orgs(org_id, input).await?;
        if allowed == Some(true) {
            let mut tx = begin_scoped(self.db(), &OrgScope::System)
                .await
                .map_err(internal)?;
            orgs = scans::allowed_orgs(&mut tx, &orgs)
                .await
                .map_err(scan_error)?;
            tx.commit().await.map_err(internal)?;
        }
        if orgs.is_empty() {
            return Ok(json!({ "profiles": [] }));
        }
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(orgs))
            .await
            .map_err(internal)?;
        let profiles = huxley_discovery::profiles::list(
            &mut tx,
            &huxley_discovery::profiles::ProfileQuery {
                org_id: None,
                site_id: site,
                enabled,
            },
        )
        .await
        .map_err(|e| error("internal", e.to_string()))?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "profiles": profiles }))
    }

    /// `core.discovery.missing_devices`.
    pub(crate) async fn discovery_missing_devices(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let days = match &input["days"] {
            Json::Null => 14,
            v => v
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .filter(|n| (1..=365).contains(n))
                .ok_or_else(|| error("input", "days is a whole number from 1 to 365"))?,
        };
        let orgs = self.discovery_orgs(org_id, input).await?;
        if orgs.is_empty() {
            return Ok(json!({ "devices": [], "count": 0 }));
        }
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(orgs.clone()))
            .await
            .map_err(internal)?;
        let devices = huxley_discovery::devices::mark_missing(&mut tx, &orgs, days)
            .await
            .map_err(|e| error("internal", e.to_string()))?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "count": devices.len(), "devices": devices }))
    }
}
