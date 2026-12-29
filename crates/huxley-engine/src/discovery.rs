//! Network discovery in workflows (ADR-158): `core.discovery.*`, the
//! `cmdb` module's. Each checks the run may touch the organization (its
//! own or one below), then works in system scope: module settings live on
//! the top organization, outside a client run's scope (sc-362).

use huxley_agent_proto::discovery::{Host, MAX_HOSTS, ScanResults, VERSION};
use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_discovery::reconcile::{self, CreateMissing, Reconciled, ScanRef};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::journal::Record;
use crate::triage::{id, internal};
use crate::walk::error;

fn discovery_error(e: huxley_discovery::DiscoveryError) -> Json {
    match e {
        huxley_discovery::DiscoveryError::NotFound => error("not_found", "not found here"),
        huxley_discovery::DiscoveryError::Invalid(m) => error("input", m),
        other => internal(other),
    }
}

fn mode(input: &Json) -> Result<Option<CreateMissing>, Json> {
    match &input["create_missing"] {
        Json::Null => Ok(None),
        Json::String(s) => CreateMissing::parse(s)
            .map(Some)
            .ok_or_else(|| error("input", "create_missing is review, auto or never")),
        _ => Err(error("input", "create_missing is review, auto or never")),
    }
}

fn source(input: &Json) -> Result<String, Json> {
    let wrong = || {
        error(
            "input",
            "source is lowercase letters, digits and _, e.g. dhcp",
        )
    };
    match &input["source"] {
        Json::Null => Ok("import".to_owned()),
        Json::String(s) => {
            let s = s.trim();
            let mut chars = s.chars();
            if s.len() > 32
                || !chars.next().is_some_and(|c| c.is_ascii_lowercase())
                || !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                // A collector's scans are `agent`.
                || s == "agent"
            {
                return Err(wrong());
            }
            Ok(s.to_owned())
        }
        _ => Err(wrong()),
    }
}

/// Warnings kept in a step's output, at most.
const MAX_WARNINGS: usize = 50;

/// The hosts to import, each checked on its own: one that isn't in the
/// discovery results format (a vendor's record with a bad address, say)
/// is left out with a warning instead of failing the import (sc-408).
fn hosts_of(input: &Json) -> Result<(Vec<Host>, Vec<String>), Json> {
    let Json::Array(items) = &input["hosts"] else {
        return Err(error("input", "hosts is a list of hosts"));
    };
    if items.len() > MAX_HOSTS {
        return Err(error("input", format!("at most {MAX_HOSTS} hosts at once")));
    }
    let mut hosts = Vec::with_capacity(items.len());
    let mut warnings = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let what = item["ip"].as_str().map_or_else(
            || format!("hosts/{i}"),
            |ip| {
                let ip: String = ip.chars().filter(|c| !c.is_control()).take(64).collect();
                format!("hosts/{i} ({ip})")
            },
        );
        let host = match serde_json::from_value::<Host>(item.clone()) {
            Ok(host) => host,
            Err(e) => {
                warnings.push(format!("{what} left out: {e}"));
                continue;
            }
        };
        let one = ScanResults {
            version: VERSION,
            hosts: vec![host],
            ..ScanResults::default()
        };
        match one.check() {
            Ok(()) => hosts.extend(one.hosts),
            Err(e) => {
                let e = e.to_string();
                let e = e.strip_prefix("hosts/0: ").unwrap_or(&e).to_owned();
                warnings.push(format!("{what} left out: {e}"));
            }
        }
    }
    Ok((hosts, warnings))
}

/// `skipped` (how many hosts were left out) and the first warnings.
fn with_warnings(out: &mut Json, warnings: &[String]) {
    out["skipped"] = json!(warnings.len());
    let shown: Vec<String> = warnings
        .iter()
        .take(MAX_WARNINGS)
        .map(|w| w.chars().filter(|c| !c.is_control()).take(300).collect())
        .collect();
    out["warnings"] = json!(shown);
}

fn output(scan_id: Uuid, r: &Reconciled) -> Json {
    let mut out = serde_json::to_value(r).unwrap_or_else(|_| json!({}));
    out["scanId"] = json!(scan_id);
    out
}

impl Engine {
    /// The organization a step works on (`org_id`, default the run's),
    /// once it's known to be in the run's subtree and to have Assets and
    /// CMDB on.
    async fn discovery_org(&self, org_id: Uuid, input: &Json) -> Result<(Uuid, Vec<Uuid>), Json> {
        let target = id(input, "org_id")?.unwrap_or(org_id);
        let subtree = self.subtree(org_id).await?;
        if !subtree.contains(&target) {
            return Err(error("not_found", "there's no such organization here"));
        }
        self.discovery_module_on(target).await?;
        Ok((target, subtree))
    }

    /// Assets and CMDB is on at `org` (checked in system scope: module
    /// settings live on the top organization).
    pub(crate) async fn discovery_module_on(&self, org: Uuid) -> Result<(), Json> {
        if self.module_on(huxley_cmdb::MODULE, org).await? {
            Ok(())
        } else {
            Err(error("module_disabled", "Assets and CMDB is turned off"))
        }
    }

    /// `core.discovery.ingest`: the hosts kept as a scan and reconciled at
    /// once. A retried attempt finds its scan instead of adding another.
    pub(crate) async fn discovery_ingest(
        &self,
        run_id: Uuid,
        org_id: Uuid,
        record: &Record,
        input: &Json,
    ) -> Result<Json, Json> {
        let (hosts, warnings) = hosts_of(input)?;
        let results = ScanResults {
            version: VERSION,
            hosts,
            ..ScanResults::default()
        };
        let source = source(input)?;
        let create_missing = mode(input)?.unwrap_or_default();
        let site = id(input, "site_id")?;
        let (org, _) = self.discovery_org(org_id, input).await?;

        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        // The client's off switch (sc-406): no network discovery for it,
        // whatever the source.
        let allowed = huxley_agent_gateway::scans::settings(&mut tx, org)
            .await
            .map_err(internal)?
            .client_allowed;
        if !allowed {
            return Err(error(
                "discovery_off",
                "the client has switched network discovery off in its portal, so nothing was imported",
            ));
        }
        let done: Option<(Uuid, Option<Json>)> = sqlx::query_as(
            "SELECT id, result FROM discovery_scans WHERE run_id = $1 AND step_key = $2 AND attempt = $3",
        )
        .bind(run_id)
        .bind(&record.step_key)
        .bind(record.attempt)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?;
        if let Some((scan, Some(result))) = done {
            let mut out = result;
            out["scanId"] = json!(scan);
            with_warnings(&mut out, &warnings);
            return Ok(out);
        }
        if let Some(site) = site {
            let ok: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM crm_sites WHERE id = $1 AND org_id = $2)",
            )
            .bind(site)
            .bind(org)
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;
            if !ok {
                return Err(error("not_found", "the site isn't the organization's"));
            }
        }
        let scan = huxley_core::new_id();
        sqlx::query(
            "INSERT INTO discovery_scans (id, org_id, site_id, source, status, run_id, step_key, attempt, \
                    picked_up_at, finished_at, stats) \
             VALUES ($1, $2, $3, $4, 'succeeded', $5, $6, $7, now(), now(), $8)",
        )
        .bind(scan)
        .bind(org)
        .bind(site)
        .bind(&source)
        .bind(run_id)
        .bind(&record.step_key)
        .bind(record.attempt)
        .bind(json!({ "hosts": results.hosts.len() }))
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        sqlx::query(
            "INSERT INTO discovery_scan_chunks (scan_id, org_id, seq, data) VALUES ($1, $2, 0, $3)",
        )
        .bind(scan)
        .bind(org)
        .bind(serde_json::to_value(&results).map_err(internal)?)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let r = reconcile::reconcile(
            &mut tx,
            &ctx,
            ScanRef {
                id: scan,
                org_id: org,
                site_id: site,
            },
            &results.hosts,
            create_missing,
        )
        .await
        .map_err(discovery_error)?;
        tx.commit().await.map_err(internal)?;
        let mut out = output(scan, &r);
        with_warnings(&mut out, &warnings);
        Ok(out)
    }

    /// `core.discovery.connected_clients`: the organizations below with
    /// their own connection to an integration, for a per-client import
    /// (sc-408). Clients that switched discovery off, or have Assets and
    /// CMDB off, are skipped with the reason.
    pub(crate) async fn discovery_connected_clients(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let integration = match &input["integration"] {
            Json::String(s) if !s.trim().is_empty() => s.trim().to_owned(),
            _ => {
                return Err(error(
                    "input",
                    "integration is an integration's key, e.g. unifi",
                ));
            }
        };
        let base = id(input, "org_id")?.unwrap_or(org_id);
        let subtree = self.subtree(org_id).await?;
        if !subtree.contains(&base) {
            return Err(error("not_found", "there's no such organization here"));
        }
        let below: Vec<Uuid> = self
            .subtree(base)
            .await?
            .into_iter()
            .filter(|o| *o != base)
            .collect();
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let found: Vec<(Uuid, String, Vec<String>)> = sqlx::query_as(
            "SELECT o.id, o.name, array_agg(c.key ORDER BY c.key) \
               FROM connections c \
               JOIN integrations i ON i.id = c.integration_id \
               JOIN organizations o ON o.id = c.org_id \
              WHERE c.org_id = ANY ($1) AND i.key = $2 \
              GROUP BY o.id, o.name ORDER BY lower(o.name), o.id",
        )
        .bind(&below)
        .bind(&integration)
        .fetch_all(&mut *tx)
        .await
        .map_err(internal)?;
        let mut allowed = Vec::with_capacity(found.len());
        for (org, ..) in &found {
            allowed.push(
                huxley_agent_gateway::scans::settings(&mut tx, *org)
                    .await
                    .map_err(internal)?
                    .client_allowed,
            );
        }
        tx.commit().await.map_err(internal)?;
        let mut clients = Vec::new();
        let mut skipped = Vec::new();
        for ((org, name, keys), allowed) in found.into_iter().zip(allowed) {
            if !self.module_on(huxley_cmdb::MODULE, org).await? {
                skipped.push(json!({ "orgId": org, "name": name, "reason": "Assets and CMDB is turned off" }));
            } else if !allowed {
                skipped.push(json!({
                    "orgId": org, "name": name,
                    "reason": "the client has switched network discovery off in its portal",
                }));
            } else {
                clients.push(json!({ "orgId": org, "name": name, "connections": keys }));
            }
        }
        Ok(json!({ "clients": clients, "skipped": skipped }))
    }

    /// `core.discovery.reconcile`: a scan's kept results, matched again.
    pub(crate) async fn discovery_reconcile(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let scan = id(input, "scan_id")?.ok_or_else(|| error("input", "scan_id is required"))?;
        let requested = mode(input)?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let found: Option<(Uuid, Option<Uuid>, Option<String>)> = sqlx::query_as(
            "SELECT s.org_id, s.site_id, p.create_missing FROM discovery_scans s \
               LEFT JOIN discovery_profiles p ON p.id = s.profile_id WHERE s.id = $1",
        )
        .bind(scan)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        let Some((org, site, profile_mode)) = found.filter(|(o, ..)| subtree.contains(o)) else {
            return Err(error("not_found", "there's no such scan here"));
        };
        self.discovery_module_on(org).await?;
        let create_missing = requested
            .or_else(|| profile_mode.as_deref().and_then(CreateMissing::parse))
            .unwrap_or_default();

        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let chunks: Vec<Json> = sqlx::query_scalar(
            "SELECT data FROM discovery_scan_chunks WHERE scan_id = $1 ORDER BY seq",
        )
        .bind(scan)
        .fetch_all(&mut *tx)
        .await
        .map_err(internal)?;
        let mut hosts = Vec::new();
        for chunk in chunks {
            // Kept as received; checked again, as hostile input.
            let results: ScanResults = serde_json::from_value(chunk)
                .map_err(|e| error("invalid", format!("a results chunk isn't valid: {e}")))?;
            results
                .check()
                .map_err(|e| error("invalid", e.to_string()))?;
            hosts.extend(results.hosts);
            if hosts.len() > MAX_HOSTS {
                return Err(error("invalid", format!("more than {MAX_HOSTS} hosts")));
            }
        }
        let ctx = RequestContext::system(Via::Workflow);
        let r = reconcile::reconcile(
            &mut tx,
            &ctx,
            ScanRef {
                id: scan,
                org_id: org,
                site_id: site,
            },
            &hosts,
            create_missing,
        )
        .await
        .map_err(discovery_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(output(scan, &r))
    }

    /// `core.discovery.list_devices`.
    pub(crate) async fn discovery_list_devices(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let text = |key: &str| match &input[key] {
            Json::Null => Ok(None),
            Json::String(s) if !s.trim().is_empty() => Ok(Some(s.trim().to_owned())),
            _ => Err(error("input", format!("{key} is text"))),
        };
        let missing = match &input["missing"] {
            Json::Null => None,
            Json::Bool(b) => Some(*b),
            Json::String(s) if s == "true" || s == "false" => Some(s == "true"),
            _ => return Err(error("input", "missing is true or false")),
        };
        let limit = match &input["limit"] {
            Json::Null => None,
            v => Some(
                v.as_i64()
                    .filter(|n| (1..=huxley_discovery::devices::MAX_LIMIT).contains(n))
                    .ok_or_else(|| error("input", "limit is a whole number from 1 to 1000"))?,
            ),
        };
        let query = huxley_discovery::devices::DeviceQuery {
            status: text("status")?,
            org_id: id(input, "org_id")?,
            site_id: id(input, "site_id")?,
            type_key: text("suggested_type")?,
            missing,
            q: None,
            limit,
            offset: None,
        };
        let (_, subtree) = self.discovery_org(org_id, input).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let devices = huxley_discovery::devices::list(&mut tx, &query)
            .await
            .map_err(discovery_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "devices": devices }))
    }

    /// `core.discovery.approve` and `core.discovery.ignore`: each device
    /// decided on its own, as the run's identity, which needs
    /// `discovery:review` where the device is.
    #[allow(clippy::too_many_lines)] // one pass per device, kept together
    pub(crate) async fn discovery_decide(
        &self,
        run_id: Uuid,
        org_id: Uuid,
        approve: bool,
        input: &Json,
    ) -> Result<Json, Json> {
        let ids = device_ids(input)?;
        let merge_into = id(input, "merge_into")?;
        if merge_into.is_some() && ids.len() != 1 {
            return Err(error("input", "merge_into takes one device"));
        }
        let text = |key: &str| match &input[key] {
            Json::Null => Ok(None),
            Json::String(s) => Ok(Some(s.clone())),
            _ => Err(error("input", format!("{key} is text"))),
        };
        let type_key = text("type_key")?;
        let reason = text("reason")?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let actor: Option<Uuid> = sqlx::query_scalar("SELECT actor_id FROM runs WHERE id = $1")
            .bind(run_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal)?
            .flatten();
        let orgs: Vec<(Uuid, Uuid)> =
            sqlx::query_as("SELECT id, org_id FROM discovered_devices WHERE id = ANY($1)")
                .bind(&ids)
                .fetch_all(&mut *tx)
                .await
                .map_err(internal)?;
        let principal = match actor {
            Some(actor) => Some(
                huxley_authz::load_principal(&mut tx, actor)
                    .await
                    .map_err(internal)?,
            ),
            None => None,
        };
        tx.commit().await.map_err(internal)?;
        let mut devices = Vec::new();
        let mut problems = Vec::new();
        for device in ids {
            let Some(&(_, org)) = orgs
                .iter()
                .find(|(d, o)| *d == device && subtree.contains(o))
            else {
                problems.push(json!({ "id": device, "reason": "there's no such device here" }));
                continue;
            };
            self.discovery_module_on(org).await?;
            let Some(principal) = &principal else {
                return Err(error(
                    "forbidden",
                    "deciding on discovered devices needs a run with an identity: start it yourself, or set the workflow's run-as service account",
                ));
            };
            let mut tx = begin_scoped(self.db(), &OrgScope::System)
                .await
                .map_err(internal)?;
            let path = huxley_authz::org_path(&mut tx, org)
                .await
                .map_err(internal)?;
            if !principal.can_at_path(huxley_authz::permissions::DISCOVERY_REVIEW, &path) {
                return Err(error(
                    "forbidden",
                    "the run's identity may not review discovered devices there (it needs discovery:review)",
                ));
            }
            let ctx = RequestContext::system(Via::Workflow);
            let done = if approve {
                huxley_discovery::decide::approve(
                    &mut tx,
                    &ctx,
                    device,
                    &huxley_discovery::decide::ApproveInput {
                        type_key: type_key.clone(),
                        merge_into,
                        version: None,
                    },
                )
                .await
            } else {
                huxley_discovery::decide::ignore(
                    &mut tx,
                    &ctx,
                    device,
                    &huxley_discovery::decide::IgnoreInput {
                        reason: reason.clone(),
                        version: None,
                    },
                )
                .await
            };
            match done {
                Ok(d) => {
                    tx.commit().await.map_err(internal)?;
                    devices.push(serde_json::to_value(d).map_err(internal)?);
                }
                Err(huxley_discovery::DiscoveryError::Invalid(why)) => {
                    problems.push(json!({ "id": device, "reason": why }));
                }
                Err(e) => return Err(discovery_error(e)),
            }
        }
        Ok(json!({ "devices": devices, "problems": problems }))
    }
}

/// Device IDs from a list of IDs (or of objects with an `id`), at most 200.
fn device_ids(input: &Json) -> Result<Vec<Uuid>, Json> {
    let wrong = || error("input", "device_ids is a list of discovered devices' ids");
    let list = match &input["device_ids"] {
        Json::Array(items) => items.clone(),
        Json::String(s) => vec![Json::String(s.clone())],
        _ => return Err(wrong()),
    };
    if list.is_empty() || list.len() > 200 {
        return Err(error("input", "device_ids has 1 to 200 devices"));
    }
    list.iter()
        .map(|v| {
            v.as_str()
                .or_else(|| v["id"].as_str())
                .and_then(|s| s.parse().ok())
                .ok_or_else(wrong)
        })
        .collect()
}
