//! Vendor subscriptions for integration events (ADR-129).
//!
//! For integrations whose events declare a `subscription`, the scheduler
//! keeps one row in `integration_subscriptions` per subscription the
//! published triggers need, and makes the vendor match:
//!
//! - [`reconcile`] works out what's needed from the switched-on
//!   `integration_event` triggers of active, published workflows: for each
//!   connection they can receive from, one subscription (or one per
//!   distinct set of type parameters, `per: type`) with the event types
//!   they want. New ones are `pending`; ones no longer needed `removing`.
//! - [`work`] takes rows that are due, one at a time, and calls the
//!   integration's actions: subscribe (after unsubscribing a stale one),
//!   renew before expiry, unsubscribe. Failures are kept on the row and
//!   tried again with a backoff.
//! - [`on_events`]: lifecycle events (Microsoft Graph's
//!   `reauthorizationRequired`, `subscriptionRemoved`) make a subscription
//!   due for renewal, or for subscribing again.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use huxley_crypto::Crypto;
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::Engine;
use huxley_hwf::Trigger;
use huxley_integrations::connections;
use huxley_integrations::events::{self, Call, Events, Secret, SubscribePer, Subscription};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::TriggerResult;
use crate::integration_events::{Endpoint, load_endpoint};

const TICK: Duration = Duration::from_secs(10);
/// How long a claimed row is left alone while its calls are made.
const LEASE: Duration = Duration::from_secs(300);
/// When a subscription that doesn't expire is looked at again.
const RECHECK: Duration = Duration::from_hours(24);
/// Unsubscribing gives up (and forgets the row) after this many tries.
const MAX_REMOVE_ATTEMPTS: i32 = 5;
/// Rows one pass works on.
const BATCH: usize = 20;

/// Runs [`reconcile`] and [`work`] every few seconds until `shutdown`.
/// Never returns before then: the server stops when any task ends.
pub async fn run_keeper(engine: Engine, crypto: Crypto, shutdown: CancellationToken) {
    loop {
        if let Err(e) = reconcile(&engine).await {
            tracing::error!(error = %e, "integration subscriptions: reconcile failed");
        }
        match work(&engine, &crypto).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(n, "integration subscriptions updated"),
            Err(e) => tracing::error!(error = %e, "integration subscriptions: work failed"),
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(TICK) => {}
        }
    }
}

#[derive(sqlx::FromRow)]
struct Wanted {
    config: Json,
    connection_id: Uuid,
    org_id: Uuid,
    integration_id: Uuid,
}

/// The scopes a subscription declaration splits `types` into: `""` with
/// every type (per connection), or one per distinct `params` (per type).
pub fn scopes(
    events: &Events,
    subscription: &Subscription,
    types: &BTreeSet<String>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for name in types {
        let scope = match subscription.per {
            SubscribePer::Connection => String::new(),
            SubscribePer::Type => match events.params(name) {
                // Serialized from a BTreeMap-backed value: keys sorted.
                Some(params) => canonical(params),
                None => name.clone(),
            },
        };
        out.entry(scope).or_default().insert(name.clone());
    }
    out
}

fn canonical(value: &Json) -> String {
    match value {
        Json::Object(map) => {
            let sorted: BTreeMap<&String, String> =
                map.iter().map(|(k, v)| (k, canonical(v))).collect();
            let inner: Vec<String> = sorted
                .into_iter()
                .map(|(k, v)| format!("{}:{v}", Json::String(k.clone())))
                .collect();
            format!("{{{}}}", inner.join(","))
        }
        Json::Array(items) => format!(
            "[{}]",
            items.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

/// The declared types a trigger's `event` wants. Wildcards match the
/// declared types; plain names that aren't declared are kept as they are.
pub fn wanted_types(events: &Events, trigger: &huxley_hwf::EventNames) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = events
        .types
        .iter()
        .filter(|t| trigger.matches(&t.name))
        .map(|t| t.name.clone())
        .collect();
    for name in trigger.names() {
        if name != "*" && !name.ends_with(".*") {
            out.insert(name.to_owned());
        }
    }
    out
}

/// connection → (its org, scope → event types).
type WantedSubscriptions = BTreeMap<Uuid, (Uuid, BTreeMap<String, BTreeSet<String>>)>;

/// The subscriptions the switched-on triggers of active, published
/// workflows need.
async fn wanted(conn: &mut PgConnection) -> TriggerResult<WantedSubscriptions> {
    // Every connection a switched-on trigger can receive from: its
    // integration's, in the workflow's organization or below.
    let rows: Vec<Wanted> = sqlx::query_as(
        "SELECT t.config, c.id AS connection_id, c.org_id, c.integration_id \
           FROM workflow_triggers t \
           JOIN workflows w ON w.id = t.workflow_id \
           JOIN organizations wo ON wo.id = w.org_id \
           JOIN integrations i ON i.key = t.config->>'integration' \
           JOIN connections c ON c.integration_id = i.id \
           JOIN organizations co ON co.id = c.org_id \
          WHERE t.type = 'integration_event' AND t.enabled AND w.status = 'active' \
            AND w.current_version IS NOT NULL AND co.path <@ wo.path \
            AND (t.config->>'connection' IS NULL OR t.config->>'connection' = c.key)",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut declarations: HashMap<Uuid, Option<Events>> = HashMap::new();
    let mut types_for: BTreeMap<Uuid, (Uuid, Uuid, BTreeSet<String>)> = BTreeMap::new();
    for row in rows {
        let Ok(Trigger::IntegrationEvent(trigger)) = serde_json::from_value(row.config) else {
            continue;
        };
        if let std::collections::hash_map::Entry::Vacant(slot) =
            declarations.entry(row.integration_id)
        {
            let events = huxley_integrations::store::get(&mut *conn, row.integration_id)
                .await
                .ok()
                .and_then(|i| i.definition.events);
            slot.insert(events);
        }
        let Some(Some(events)) = declarations.get(&row.integration_id) else {
            continue;
        };
        if events.subscription.is_none() {
            continue;
        }
        let entry = types_for
            .entry(row.connection_id)
            .or_insert_with(|| (row.org_id, row.integration_id, BTreeSet::new()));
        entry.2.extend(wanted_types(events, &trigger.event));
    }
    let mut wanted = WantedSubscriptions::new();
    for (connection, (org, integration, types)) in types_for {
        let Some(Some(events)) = declarations.get(&integration) else {
            continue;
        };
        let Some(subscription) = &events.subscription else {
            continue;
        };
        if !types.is_empty() {
            wanted.insert(connection, (org, scopes(events, subscription, &types)));
        }
    }
    Ok(wanted)
}

/// Brings `integration_subscriptions` in line with the published triggers.
/// Returns how many rows it changed.
pub async fn reconcile(engine: &Engine) -> TriggerResult<usize> {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    // One at a time across servers: a pass that read the triggers before
    // another pass's changes would otherwise undo them.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('huxley.integration_subscriptions'))")
        .execute(&mut *tx)
        .await?;
    let wanted = wanted(&mut tx).await?;
    let existing: Vec<(Uuid, Uuid, String, Vec<String>, String)> = sqlx::query_as(
        "SELECT id, connection_id, scope, event_types, status FROM integration_subscriptions",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut changed = 0;
    let mut seen: BTreeSet<(Uuid, String)> = BTreeSet::new();
    for (id, connection, scope, types, status) in existing {
        let want = wanted
            .get(&connection)
            .and_then(|(_, scopes)| scopes.get(&scope));
        seen.insert((connection, scope));
        match want {
            None if status != "removing" => {
                sqlx::query(
                    "UPDATE integration_subscriptions SET status = 'removing', attempts = 0, \
                            last_error = NULL, next_check_at = now(), updated_at = now() \
                      WHERE id = $1",
                )
                .bind(id)
                .execute(&mut *tx)
                .await?;
                changed += 1;
            }
            None => {}
            Some(want) => {
                let want: Vec<String> = want.iter().cloned().collect();
                if want != types || status == "removing" {
                    // Subscribe again for the new types (the old one is
                    // unsubscribed first).
                    sqlx::query(
                        "UPDATE integration_subscriptions SET event_types = $2, \
                                status = 'pending', attempts = 0, last_error = NULL, \
                                next_check_at = now(), updated_at = now() WHERE id = $1",
                    )
                    .bind(id)
                    .bind(&want)
                    .execute(&mut *tx)
                    .await?;
                    changed += 1;
                }
            }
        }
    }
    for (connection, (org, scopes)) in &wanted {
        for (scope, types) in scopes {
            if seen.contains(&(*connection, scope.clone())) {
                continue;
            }
            let types: Vec<String> = types.iter().cloned().collect();
            sqlx::query(
                "INSERT INTO integration_subscriptions (id, org_id, connection_id, scope, \
                        event_types) VALUES ($1, $2, $3, $4, $5) \
                 ON CONFLICT (connection_id, scope) DO NOTHING",
            )
            .bind(huxley_core::new_id())
            .bind(org)
            .bind(connection)
            .bind(scope)
            .bind(&types)
            .execute(&mut *tx)
            .await?;
            changed += 1;
        }
    }
    tx.commit().await?;
    Ok(changed)
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    id: Uuid,
    connection_id: Uuid,
    scope: String,
    event_types: Vec<String>,
    vendor_id: Option<String>,
    expires_at: Option<OffsetDateTime>,
    status: String,
    attempts: i32,
}

/// Works on due rows. Returns how many it handled.
pub async fn work(engine: &Engine, crypto: &Crypto) -> TriggerResult<usize> {
    work_on(engine, crypto, None).await
}

/// [`work`], but only on one connection's rows. Lets tests that share a
/// database work on their own rows without claiming each other's.
#[doc(hidden)]
pub async fn work_connection(
    engine: &Engine,
    crypto: &Crypto,
    connection: Uuid,
) -> TriggerResult<usize> {
    work_on(engine, crypto, Some(connection)).await
}

async fn work_on(
    engine: &Engine,
    crypto: &Crypto,
    connection: Option<Uuid>,
) -> TriggerResult<usize> {
    let mut done = 0;
    for _ in 0..BATCH {
        let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
        let row: Option<Row> = sqlx::query_as(
            "UPDATE integration_subscriptions SET next_check_at = now() + make_interval(secs => $1) \
              WHERE id = (SELECT id FROM integration_subscriptions \
                           WHERE next_check_at <= now() \
                             AND ($2::uuid IS NULL OR connection_id = $2) \
                           ORDER BY next_check_at LIMIT 1 FOR UPDATE SKIP LOCKED) \
             RETURNING id, connection_id, scope, event_types, vendor_id, expires_at, status, \
                       attempts",
        )
        .bind(LEASE.as_secs_f64())
        .bind(connection)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.commit().await?;
            break;
        };
        let endpoint = load_endpoint(&mut tx, row.connection_id).await?;
        tx.commit().await?;
        handle(engine, crypto, &row, endpoint).await?;
        done += 1;
    }
    Ok(done)
}

/// What a call needs.
struct Context<'a> {
    engine: &'a Engine,
    crypto: &'a Crypto,
    endpoint: &'a Endpoint,
    row: &'a Row,
}

async fn handle(
    engine: &Engine,
    crypto: &Crypto,
    row: &Row,
    endpoint: Option<Endpoint>,
) -> TriggerResult<()> {
    let subscription = endpoint
        .as_ref()
        .and_then(|e| e.events.subscription.clone());
    let (Some(endpoint), Some(subscription)) = (endpoint, subscription) else {
        // The integration no longer subscribes: nothing to call.
        return delete(engine, row.id).await;
    };
    let ctx = Context {
        engine,
        crypto,
        endpoint: &endpoint,
        row,
    };
    match row.status.as_str() {
        "removing" => {
            let result = match (&subscription.unsubscribe, &row.vendor_id) {
                (Some(call), Some(_)) => ctx.call(call, &subscription).await?.map(|_| ()),
                _ => Ok(()),
            };
            match result {
                Ok(()) => delete(engine, row.id).await,
                Err(_) if row.attempts + 1 >= MAX_REMOVE_ATTEMPTS => {
                    tracing::warn!(subscription = %row.id, "giving up unsubscribing");
                    delete(engine, row.id).await
                }
                Err(message) => failed(engine, row, "removing", &message).await,
            }
        }
        "active" => {
            let near_expiry = row
                .expires_at
                .is_some_and(|at| at <= OffsetDateTime::now_utc() + renew_before(&subscription));
            match (&subscription.renew, &row.vendor_id) {
                (Some(call), Some(_)) => match ctx.call(call, &subscription).await? {
                    Ok(answer) => {
                        let expires = expiry(call, &answer, &subscription);
                        active(
                            engine,
                            row.id,
                            row.vendor_id.as_deref(),
                            expires,
                            &subscription,
                        )
                        .await
                    }
                    Err(message) => failed(engine, row, "error", &message).await,
                },
                _ if near_expiry => ctx.subscribe(&subscription).await,
                _ => {
                    active(
                        engine,
                        row.id,
                        row.vendor_id.as_deref(),
                        row.expires_at,
                        &subscription,
                    )
                    .await
                }
            }
        }
        // pending, error
        _ => ctx.subscribe(&subscription).await,
    }
}

impl Context<'_> {
    /// Unsubscribes a stale subscription (best effort), then subscribes.
    async fn subscribe(&self, subscription: &Subscription) -> TriggerResult<()> {
        if let (Some(call), Some(_)) = (&subscription.unsubscribe, &self.row.vendor_id)
            && let Err(message) = self.call(call, subscription).await?
        {
            tracing::info!(subscription = %self.row.id, %message, "couldn't unsubscribe a stale subscription");
        }
        let call = &subscription.subscribe;
        match self.call(call, subscription).await? {
            Ok(answer) => {
                let id = call
                    .id
                    .as_deref()
                    .and_then(|path| events::at(&answer, path))
                    .and_then(events::as_text);
                let Some(id) = id else {
                    let message =
                        "the vendor's answer has no subscription id where the integration says";
                    return failed(self.engine, self.row, "error", message).await;
                };
                let expires = expiry(call, &answer, subscription);
                active(self.engine, self.row.id, Some(&id), expires, subscription).await
            }
            Err(message) => failed(self.engine, self.row, "error", &message).await,
        }
    }

    /// Calls one of the integration's actions with `call.with` evaluated.
    /// `Ok` holds the answer's body; `Err` why it failed.
    async fn call(
        &self,
        call: &Call,
        subscription: &Subscription,
    ) -> TriggerResult<Result<Json, String>> {
        let Some(public_url) = self.engine.public_url() else {
            return Ok(Err(
                "set auth.public_url: the vendor needs Huxley's public address".to_owned(),
            ));
        };
        let secret = match self.secret().await? {
            Ok(secret) => secret,
            Err(message) => return Ok(Err(message)),
        };
        let mut tx = begin_scoped(self.engine.db(), &OrgScope::System).await?;
        let made =
            connections::event_endpoint(&mut tx, self.crypto, self.endpoint.connection_id).await;
        tx.commit().await?;
        let Ok(made) = made else {
            return Ok(Err("the connection's endpoint can't be read".to_owned()));
        };
        let url = format!(
            "{}/hooks/c/{}/{}",
            public_url.trim_end_matches('/'),
            self.endpoint.connection_id,
            made.token
        );
        let lifetime = subscription
            .lifetime
            .as_deref()
            .and_then(huxley_hwf::duration::parse);
        let expires_at = lifetime
            .map(|d| OffsetDateTime::now_utc() + d)
            .and_then(|at| at.format(&Rfc3339).ok());
        let first = self.row.event_types.first().cloned().unwrap_or_default();
        let params = self
            .endpoint
            .events
            .params(&first)
            .cloned()
            .unwrap_or(Json::Null);
        let scope = huxley_expr::Scope::new()
            .with("url", &json!(url))
            .with("secret", &json!(secret.as_str()))
            .with("events", &json!(self.row.event_types))
            .with("type", &json!(first))
            .with("params", &params)
            .with("expires_at", &json!(expires_at))
            .with(
                "subscription",
                &json!({
                    "id": self.row.vendor_id,
                    "expires_at": self.row.expires_at.and_then(|at| at.format(&Rfc3339).ok()),
                }),
            )
            .with(
                "connection",
                &json!({
                    "id": self.endpoint.connection_id,
                    "key": self.endpoint.connection_key,
                    "name": self.endpoint.connection_name,
                }),
            );
        let inputs = match &call.inputs {
            None => json!({}),
            Some(with) => match self.engine.expr().eval(with, &scope) {
                Ok(evaluated) => evaluated.value,
                Err(e) => return Ok(Err(format!("the call's inputs: {e}"))),
            },
        };
        let input = json!({
            "action": format!("{}/{}", self.endpoint.integration_key, call.action),
            "connection": self.endpoint.connection_key,
            "inputs": inputs,
        });
        Ok(
            match self
                .engine
                .poll_action(self.endpoint.org_id, &input)
                .await?
            {
                Ok(answer) => Ok(answer),
                Err(failure) => Err(failure["message"]
                    .as_str()
                    .unwrap_or("the call failed")
                    .chars()
                    .take(1000)
                    .collect()),
            },
        )
    }

    /// The verification secret the vendor is told (a generated one, or
    /// the connection's field); empty for keys the vendor serves itself.
    async fn secret(&self) -> TriggerResult<Result<zeroize::Zeroizing<String>, String>> {
        let mut tx = begin_scoped(self.engine.db(), &OrgScope::System).await?;
        let id = self.endpoint.connection_id;
        let secret = match self.endpoint.events.verify.secret() {
            Secret::Generated => connections::event_endpoint(&mut tx, self.crypto, id)
                .await
                .map(|e| e.secret)
                .map_err(|e| e.to_string()),
            Secret::Field(name) => connections::secret_value(&mut tx, self.crypto, id, name)
                .await
                .map_err(|e| e.to_string())
                .and_then(|v| v.ok_or_else(|| format!("the connection's {name} isn't set"))),
            Secret::KeyUrl(_) => Ok(zeroize::Zeroizing::new(String::new())),
        };
        tx.commit().await?;
        Ok(secret)
    }
}

fn renew_before(subscription: &Subscription) -> Duration {
    subscription
        .renew_before
        .as_deref()
        .and_then(huxley_hwf::duration::parse)
        .or_else(|| {
            subscription
                .lifetime
                .as_deref()
                .and_then(huxley_hwf::duration::parse)
                .map(|d| d / 4)
        })
        .unwrap_or(Duration::from_secs(3600))
}

/// When a subscription expires: from the answer, else now plus the
/// lifetime, else never.
fn expiry(call: &Call, answer: &Json, subscription: &Subscription) -> Option<OffsetDateTime> {
    call.expires_at
        .as_deref()
        .and_then(|path| events::at(answer, path))
        .and_then(Json::as_str)
        .and_then(|text| OffsetDateTime::parse(text, &Rfc3339).ok())
        .or_else(|| {
            subscription
                .lifetime
                .as_deref()
                .and_then(huxley_hwf::duration::parse)
                .map(|d| OffsetDateTime::now_utc() + d)
        })
}

async fn active(
    engine: &Engine,
    id: Uuid,
    vendor_id: Option<&str>,
    expires_at: Option<OffsetDateTime>,
    subscription: &Subscription,
) -> TriggerResult<()> {
    let now = OffsetDateTime::now_utc();
    let next = match expires_at {
        Some(at) => (at - renew_before(subscription)).max(now + Duration::from_secs(60)),
        None => now + RECHECK,
    };
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    sqlx::query(
        "UPDATE integration_subscriptions SET status = 'active', vendor_id = $2, expires_at = $3, \
                attempts = 0, last_error = NULL, next_check_at = $4, updated_at = now() \
          WHERE id = $1",
    )
    .bind(id)
    .bind(vendor_id)
    .bind(expires_at)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Records a failed call; tried again after a backoff (1, 2, 4… minutes,
/// at most an hour).
async fn failed(engine: &Engine, row: &Row, status: &str, message: &str) -> TriggerResult<()> {
    tracing::warn!(subscription = %row.id, connection = %row.connection_id, scope = %row.scope, %message, "integration subscription call failed");
    let attempts = row.attempts.saturating_add(1);
    let backoff = 60_f64 * 2_f64.powi(attempts.clamp(1, 7) - 1);
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    sqlx::query(
        "UPDATE integration_subscriptions SET status = $2, attempts = $3, last_error = $4, \
                next_check_at = now() + make_interval(secs => $5), updated_at = now() \
          WHERE id = $1",
    )
    .bind(row.id)
    .bind(status)
    .bind(attempts)
    .bind(message)
    .bind(backoff.min(3600.0))
    .execute(&mut *tx)
    .await?;
    // For workflows (sc-333): once, when a subscription first stops
    // working (it's still retried), not on every retry.
    if status != "removing" && row.attempts == 0 {
        let org: Option<Uuid> = sqlx::query_scalar("SELECT org_id FROM connections WHERE id = $1")
            .bind(row.connection_id)
            .fetch_optional(&mut *tx)
            .await?;
        huxley_db::outbox::emit(
            &mut tx,
            huxley_db::outbox::DomainEvent {
                event_type: "integration.subscription_failed",
                org_id: org,
                subject_type: "connection",
                subject_id: row.connection_id,
                payload: serde_json::json!({
                    "connectionId": row.connection_id, "subscriptionId": row.id,
                    "scope": row.scope, "eventTypes": row.event_types, "error": message,
                    "renewing": row.status == "active",
                }),
            },
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn delete(engine: &Engine, id: Uuid) -> TriggerResult<()> {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    sqlx::query("DELETE FROM integration_subscriptions WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Lifecycle events just received on a connection: types in `renewOn`
/// make its active subscriptions due now, types in `resubscribeOn` mark
/// them gone at the vendor, to subscribe again.
pub async fn on_events(
    conn: &mut PgConnection,
    endpoint: &Endpoint,
    types: &[String],
) -> TriggerResult<()> {
    let Some(subscription) = &endpoint.events.subscription else {
        return Ok(());
    };
    if types
        .iter()
        .any(|t| subscription.resubscribe_on.contains(t))
    {
        sqlx::query(
            "UPDATE integration_subscriptions SET status = 'pending', vendor_id = NULL, \
                    next_check_at = now(), updated_at = now() \
              WHERE connection_id = $1 AND status <> 'removing'",
        )
        .bind(endpoint.connection_id)
        .execute(&mut *conn)
        .await?;
    } else if types.iter().any(|t| subscription.renew_on.contains(t)) {
        sqlx::query(
            "UPDATE integration_subscriptions SET next_check_at = now(), updated_at = now() \
              WHERE connection_id = $1 AND status = 'active'",
        )
        .bind(endpoint.connection_id)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events() -> Events {
        serde_json::from_value(json!({
            "verify": { "type": "header", "header": "x", "secret": "generated" },
            "type": "body.t",
            "types": [
                { "name": "ticket.added", "params": { "type": "Ticket", "level": "Owner" } },
                { "name": "ticket.updated", "params": { "level": "Owner", "type": "Ticket" } },
                { "name": "company.added", "params": { "type": "Company", "level": "Owner" } },
                { "name": "ping" }
            ],
            "subscription": { "per": "type", "subscribe": { "action": "s", "id": "id" } }
        }))
        .unwrap()
    }

    #[test]
    fn wildcards_take_the_declared_types() {
        let e = events();
        let wanted = wanted_types(&e, &huxley_hwf::EventNames::One("ticket.*".into()));
        assert_eq!(
            wanted.into_iter().collect::<Vec<_>>(),
            ["ticket.added", "ticket.updated"]
        );
        let all = wanted_types(&e, &huxley_hwf::EventNames::One("*".into()));
        assert_eq!(all.len(), 4);
        let odd = wanted_types(
            &e,
            &huxley_hwf::EventNames::Many(vec!["custom.thing".into(), "ping".into()]),
        );
        assert_eq!(
            odd.into_iter().collect::<Vec<_>>(),
            ["custom.thing", "ping"]
        );
    }

    #[test]
    fn types_with_the_same_params_share_a_subscription() {
        let e = events();
        let sub = e.subscription.clone().unwrap();
        let all = wanted_types(&e, &huxley_hwf::EventNames::One("*".into()));
        let scopes = scopes(&e, &sub, &all);
        // Ticket (both types, params in any order), Company, and ping.
        assert_eq!(scopes.len(), 3);
        assert!(
            scopes
                .values()
                .any(|t| t.iter().collect::<Vec<_>>() == ["ticket.added", "ticket.updated"])
        );
        assert_eq!(scopes["ping"].len(), 1);
        let mut per_connection = sub;
        per_connection.per = SubscribePer::Connection;
        let one = super::scopes(&e, &per_connection, &all);
        assert_eq!(one.len(), 1);
        assert_eq!(one[""].len(), 4);
    }
}
