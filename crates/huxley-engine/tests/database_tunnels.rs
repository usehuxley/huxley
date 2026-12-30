//! Database steps through a Huxley Agent (ADR-151), end to end: a real
//! gateway with its tunnel broker, an agent (core and network process)
//! with `[tunnels]`, and the engine connecting through it to the test
//! databases, which stand in for databases on the client's network.
//!
//! The engine's egress policy here allows public addresses only, so every
//! connection to the local test databases can only have gone through the
//! agent. PostgreSQL always; MySQL, SQL Server, Redis, MongoDB and
//! `DynamoDB` Local when their `HUXLEY_TEST_*_URL` is set (as in CI), each
//! by Test Connection, and PostgreSQL by a `sql.query` step in a run too.
//!
//! And the refusals: a client using another client's agent (`forbidden`),
//! a target the agent's allowlist doesn't have (`not_allowed`), tunnels
//! switched off in Huxley (`disabled`), and an agent that's gone
//! (`offline`), all as `route` failures, and an audit record per tunnel.

mod tunnel_world;

use std::time::{Duration, Instant};

use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{RunStatus, StartRun};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::store;
use serde_json::{Value as Json, json};
use tunnel_world::{World, wait_for, world};
use uuid::Uuid;

/// A database URL from the environment, pointed at 127.0.0.1 (the agent's
/// allowlist has IP-literal entries: loopback needs them).
struct Login {
    url: String,
    target: String,
    username: String,
    password: String,
}

fn login(raw: &str, scheme: &str) -> Login {
    let parsed = url::Url::parse(raw).expect("a database URL");
    let port = parsed.port().expect("a port");
    let query = parsed.query().map_or_default(|q| format!("?{q}"));
    Login {
        url: format!("{scheme}://127.0.0.1:{port}{}{query}", parsed.path()),
        target: format!("127.0.0.1:{port}"),
        username: parsed.username().to_owned(),
        password: parsed
            .password()
            .unwrap_or_default()
            .replace("%21", "!")
            .replace("%40", "@"),
    }
}

impl World {
    /// A database `key` in the provider, with a connection `<key>-<org>`
    /// in `org` routed through the device.
    async fn add(&self, key: &str, doc: &Json, l: &Login, org: Uuid, via: &str) -> String {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let existing: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM integrations WHERE org_id = $1 AND key = $2")
                .bind(self.provider)
                .bind(key)
                .fetch_optional(&mut *tx)
                .await
                .unwrap();
        let integration = if let Some(id) = existing {
            id
        } else {
            store::create(&mut tx, &ctx, self.provider, Some(key), &doc.to_string())
                .await
                .unwrap()
                .summary
                .id
        };
        let connection = format!(
            "{key}-{}{}",
            &org.simple().to_string()[24..],
            if via.is_empty() { "-direct" } else { "" }
        );
        let mut settings = serde_json::Map::new();
        settings.insert("via".into(), json!(via));
        if !via.is_empty() {
            // The test databases' TLS isn't verifiable: opted out, as a
            // connection must be to route without `verify`.
            settings.insert("allow_unverified_tls_over_tunnel".into(), json!(true));
        }
        let mut input = ConnectionInput {
            name: connection.clone(),
            key: Some(connection.clone()),
            settings,
            ..ConnectionInput::default()
        };
        if !l.password.is_empty() {
            input.auth_scheme = Some("login".into());
            input.settings.insert("username".into(), json!(l.username));
            input.secrets = [("password".to_owned(), l.password.clone())].into();
        }
        connections::create(&mut tx, &self.crypto, &ctx, org, integration, &input)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        connection
    }

    async fn test(&self, org: Uuid, key: &str, connection: &str) -> Result<Json, Json> {
        self.engine
            .test_database(org, key, Some(connection))
            .await
            .unwrap()
    }

    /// Points a connection at a route behind the save-time checks' back
    /// (as if the device had moved since): run time checks again.
    async fn force_via(&self, org: Uuid, connection: &str, via: &str) {
        sqlx::query(
            "UPDATE connections SET settings = settings || jsonb_build_object('via', $3::text, \
                 'allow_unverified_tls_over_tunnel', true) \
              WHERE org_id = $1 AND key = $2",
        )
        .bind(org)
        .bind(connection)
        .bind(via)
        .execute(&self.pools.owner)
        .await
        .unwrap();
    }

    /// Runs a one-step workflow (`sql.query` step `s` on `database`
    /// through `connection`) in `org`: its outputs, or its error.
    async fn run_sql(
        &self,
        org: Uuid,
        database: &str,
        connection: &str,
    ) -> (Uuid, Result<Json, Json>) {
        self.run_statement(org, database, connection, "SELECT 41 + 1 AS n")
            .await
    }

    /// Like [`World::run_sql`], with the step's statement.
    async fn run_statement(
        &self,
        org: Uuid,
        database: &str,
        connection: &str,
        sql: &str,
    ) -> (Uuid, Result<Json, Json>) {
        let yaml = format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n  steps:\n    - {{ id: s, type: sql.query, database: {database}, connection: {connection}, sql: \"{sql}\" }}\n    - {{ id: done, type: return, outputs: {{ out: \"{{{{ steps.s.output }}}}\" }} }}\n"
        );
        let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let run = self
            .engine
            .start_run(
                &mut tx,
                StartRun {
                    org_id: org,
                    workflow_id: None,
                    version: None,
                    document: Some(document),
                    trigger_type: "manual".into(),
                    trigger: json!({}),
                    inputs: json!({}),
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            self.engine.drain("test", 50).await.unwrap();
            let (status, outputs, error): (RunStatus, Option<Json>, Option<Json>) =
                sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                    .bind(run)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if status.is_finished() {
                return if status == RunStatus::Succeeded {
                    (run, Ok(outputs.unwrap()))
                } else {
                    (run, Err(error.unwrap_or(Json::Null)))
                };
            }
            assert!(Instant::now() < deadline, "the run didn't finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn via(&self) -> String {
        format!("agent:{}", self.device)
    }

    async fn tunnel_audits(&self) -> Vec<Json> {
        sqlx::query_scalar(
            "SELECT details FROM audit_events WHERE action = 'tunnel.opened' \
              AND details->>'device' = $1 ORDER BY occurred_at",
        )
        .bind(self.device.to_string())
        .fetch_all(&self.pools.owner)
        .await
        .unwrap()
    }
}

fn assert_route(result: &Result<Json, Json>, code: &str) {
    match result {
        Err(f) => assert_eq!(
            (f["kind"].as_str(), f["code"].as_str()),
            (Some("route"), Some(code)),
            "{f}"
        ),
        Ok(v) => panic!("connected, expected route/{code}: {v}"),
    }
}

/// The test PostgreSQL server, as the client's "LAN" database.
fn postgres() -> Login {
    // The test server's own database: Test Connection only asks for the
    // version, and the step only selects a constant.
    login(
        &std::env::var("HUXLEY_TEST_DATABASE_URL").unwrap(),
        "postgres",
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // each database kind, then each refusal
async fn database_steps_go_through_the_agent_and_only_as_allowed() {
    let pg = postgres();
    let mut envs = vec![("pg", pg)];
    for (name, var, scheme) in [
        ("mysql", "HUXLEY_TEST_MYSQL_URL", "mysql"),
        ("mssql", "HUXLEY_TEST_MSSQL_URL", "mssql"),
        ("redis", "HUXLEY_TEST_REDIS_URL", "redis"),
        ("mongo", "HUXLEY_TEST_MONGODB_URL", "mongodb"),
        ("dynamo", "HUXLEY_TEST_DYNAMODB_URL", "http"),
    ] {
        if let Ok(raw) = std::env::var(var) {
            envs.push((name, login(&raw, scheme)));
        }
    }
    let allow: Vec<String> = envs.iter().map(|(_, l)| l.target.clone()).collect();
    let Some(w) = world("db_tunnels", &allow).await else {
        return;
    };

    // Each kind by Test Connection, through the agent.
    for (name, l) in &envs {
        let doc = match *name {
            "pg" => json!({ "database": { "engine": "postgres", "url": l.url, "tls": "disable" } }),
            "mysql" => json!({ "database": { "engine": "mysql", "url": l.url,
                "tls": std::env::var("HUXLEY_TEST_MYSQL_TLS").unwrap_or_else(|_| "disable".into()) } }),
            "mssql" => json!({ "database": { "engine": "mssql", "url": l.url, "tls": "require" } }),
            "redis" => json!({ "database": { "engine": "redis", "url": l.url, "tls": "disable" } }),
            "mongo" => {
                json!({ "database": { "engine": "mongodb", "url": l.url, "tls": "disable" } })
            }
            _ => json!({ "database": { "engine": "dynamodb",
                "url": format!("{}?region=us-east-1", l.url), "tls": "disable" } }),
        };
        let login = if *name == "dynamo" {
            Login {
                url: l.url.clone(),
                target: l.target.clone(),
                username: "hxtest".into(),
                password: "secret".into(),
            }
        } else if *name == "redis" && l.username.is_empty() {
            Login {
                url: l.url.clone(),
                target: l.target.clone(),
                username: "default".into(),
                password: l.password.clone(),
            }
        } else {
            Login {
                url: l.url.clone(),
                target: l.target.clone(),
                username: l.username.clone(),
                password: l.password.clone(),
            }
        };
        let key = format!("{name}-db");
        let connection = w.add(&key, &doc, &login, w.client, &w.via()).await;
        let out = w.test(w.client, &key, &connection).await;
        assert!(out.is_ok(), "{name} through the agent: {out:?}");
    }
    let opened = w.tunnel_audits().await;
    assert!(
        opened.len() >= envs.len(),
        "a tunnel audited per connection: {opened:?}"
    );
    assert!(
        opened
            .iter()
            .all(|d| d["outcome"] == "opened" && d["for"] == "database"),
        "{opened:?}"
    );
    // Each records that it ran without verified TLS, by the connection's
    // choice.
    assert!(
        opened
            .iter()
            .all(|d| d["unverifiedTlsOverTunnel"] == true && d["tls"] != "verify"),
        "{opened:?}"
    );

    // A step in a run: the run's and step's IDs travel with the tunnel,
    // signed, into the server's audit and the device's own log.
    let pg_ours = format!("pg-db-{}", &w.client.simple().to_string()[24..]);
    let (run, out) = w.run_sql(w.client, "pg-db", &pg_ours).await;
    let outputs = out.unwrap();
    assert_eq!(outputs["out"]["rows"][0]["n"], 42, "{outputs}");
    let audits = w.tunnel_audits().await;
    let ran: Vec<&Json> = audits.iter().filter(|d| d["run"] == json!(run)).collect();
    assert_eq!(
        ran.len(),
        1,
        "the run's tunnel is audited with its run: {audits:?}"
    );
    assert_eq!(ran[0]["step"], "s", "{ran:?}");
    let log = std::fs::read_to_string(w.agent_state.join("audit.log")).unwrap();
    assert!(
        log.lines().any(|l| l.contains("tunnel.allowed")
            && l.contains(&run.to_string())
            && l.contains(r#""stepId":"s""#)),
        "the device logs the step: {log}"
    );
    // The next run reuses the pooled session (through the same device):
    // no new tunnel.
    let (again, out) = w.run_sql(w.client, "pg-db", &pg_ours).await;
    assert!(out.is_ok(), "{out:?}");
    assert!(
        !w.tunnel_audits()
            .await
            .iter()
            .any(|d| d["run"] == json!(again)),
        "a pooled session was reused"
    );

    // Another client can't route through this client's agent, even with a
    // connection of its own naming it.
    let pg = postgres();
    let pg_doc = json!({ "database": { "engine": "postgres", "url": pg.url, "tls": "disable" } });
    let theirs = w.add("pg-db", &pg_doc, &pg, w.other_client, "").await;
    w.force_via(w.other_client, &theirs, &w.via()).await;
    assert_route(&w.test(w.other_client, "pg-db", &theirs).await, "forbidden");
    // Nor a provider-level step: the device must be at or above the step's
    // organization.
    let msp = w.add("pg-db", &pg_doc, &pg, w.provider, "").await;
    w.force_via(w.provider, &msp, &w.via()).await;
    assert_route(&w.test(w.provider, "pg-db", &msp).await, "forbidden");

    // Without the opt-out, a routed connection's TLS must verify: refused
    // when the step runs (and when it's saved: see the other test).
    sqlx::query(
        "UPDATE connections SET settings = settings - 'allow_unverified_tls_over_tunnel' \
          WHERE org_id = $1 AND key = $2",
    )
    .bind(w.client)
    .bind(&pg_ours)
    .execute(&w.pools.owner)
    .await
    .unwrap();
    let out = w.test(w.client, "pg-db", &pg_ours).await;
    assert_route(&out, "bad_request");
    assert!(
        out.unwrap_err()["message"]
            .as_str()
            .unwrap()
            .contains("verify")
    );
    sqlx::query(
        "UPDATE connections SET settings = settings || '{\"allow_unverified_tls_over_tunnel\": true}' \
          WHERE org_id = $1 AND key = $2",
    )
    .bind(w.client)
    .bind(&pg_ours)
    .execute(&w.pools.owner)
    .await
    .unwrap();

    // An organization below the device's: refused until the device is
    // shared with it, and then by the device itself until the root signs
    // the share (the agent's own tests sign it).
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    let sub = huxley_orgs::create(
        &mut tx,
        &ctx,
        w.client,
        huxley_orgs::OrgKind::Client,
        &unique("Sub"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let sub_direct = w.add("pg-db", &pg_doc, &pg, sub, "").await;
    w.force_via(sub, &sub_direct, &w.via()).await;
    assert_route(&w.test(sub, "pg-db", &sub_direct).await, "forbidden");
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    huxley_agent_gateway::tunnel_allowlists::set_shares(&mut tx, &ctx, w.device, vec![sub])
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let shared = w.add("pg-db", &pg_doc, &pg, sub, &w.via()).await;
    let out = w.test(sub, "pg-db", &shared).await;
    assert_route(&out, "forbidden");
    assert!(
        out.unwrap_err()["message"]
            .as_str()
            .unwrap()
            .contains("shared"),
        "the device refuses it itself"
    );

    // A target the agent's allowlist doesn't have.
    let elsewhere = Login {
        url: "postgres://127.0.0.1:1/x".into(),
        target: "127.0.0.1:1".into(),
        username: pg.username.clone(),
        password: pg.password.clone(),
    };
    let doc =
        json!({ "database": { "engine": "postgres", "url": elsewhere.url, "tls": "disable" } });
    let c = w
        .add("elsewhere-db", &doc, &elsewhere, w.client, &w.via())
        .await;
    assert_route(&w.test(w.client, "elsewhere-db", &c).await, "not_allowed");
    // In a run, the gateway's own record of the refusal names the step.
    let (refused_run, out) = w.run_sql(w.client, "elsewhere-db", &c).await;
    assert!(out.is_err(), "{out:?}");
    let events: Vec<Json> = sqlx::query_scalar(
        "SELECT detail FROM agent_device_events WHERE device_id = $1 \
          AND kind = 'agent.tunnel_refused' AND detail->>'runId' = $2",
    )
    .bind(w.device)
    .bind(refused_run.to_string())
    .fetch_all(&w.pools.owner)
    .await
    .unwrap();
    assert!(
        !events.is_empty() && events.iter().all(|e| e["stepId"] == "s"),
        "{events:?}"
    );

    // Without a route, the same database is refused by the egress policy.
    let direct = w.add("pg-db", &pg_doc, &pg, w.client, "").await;
    let out = w.test(w.client, "pg-db", &direct).await;
    assert_eq!(
        out.as_ref().err().map(|f| f["kind"].clone()),
        Some(json!("egress")),
        "{out:?}"
    );

    // Switched off in Huxley.
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    huxley_agent_gateway::tunnel_state::set_enabled(&mut tx, &ctx, w.device, false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let ours = format!("pg-db-{}", &w.client.simple().to_string()[24..]);
    assert_route(&w.test(w.client, "pg-db", &ours).await, "disabled");
    // A pooled session through the device isn't reused either: its device
    // may no longer be used, so the step asks again and is refused.
    let (_, out) = w.run_sql(w.client, "pg-db", &ours).await;
    let error = out.unwrap_err().to_string();
    assert!(
        error.contains("route") && error.contains("disabled"),
        "{error}"
    );
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    huxley_agent_gateway::tunnel_state::set_enabled(&mut tx, &ctx, w.device, true)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // The device takes the switch at its next heartbeat.
    wait_for("tunnels back on", || async {
        w.test(w.client, "pg-db", &ours).await.ok()
    })
    .await;

    // The agent goes away: offline, fast.
    w.net_stop.cancel();
    wait_for("the control stream to close", || async {
        let n: i64 =
            sqlx::query_scalar("SELECT count(*) FROM agent_tunnel_presence WHERE device_id = $1")
                .bind(w.device)
                .fetch_one(&w.pools.owner)
                .await
                .unwrap();
        (n == 0).then_some(())
    })
    .await;
    let started = Instant::now();
    assert_route(&w.test(w.client, "pg-db", &ours).await, "offline");
    assert!(started.elapsed() < Duration::from_secs(5));
    w.stop.cancel();
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // each organization, then the TLS rule
async fn a_connection_can_only_name_its_own_organizations_agents() {
    let Some(db) = isolated("db_tunnel_via").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let msp = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Provider,
        &unique("MSP"),
    )
    .await
    .unwrap()
    .id;
    let a = huxley_orgs::create(
        &mut tx,
        &ctx,
        msp,
        huxley_orgs::OrgKind::Client,
        &unique("A"),
    )
    .await
    .unwrap()
    .id;
    let b = huxley_orgs::create(
        &mut tx,
        &ctx,
        msp,
        huxley_orgs::OrgKind::Client,
        &unique("B"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    // A device in client A (as the gateway would enrol it).
    let device = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO agent_devices (id, org_id, provider_org_id, status, hostname, os, \
                                    kem_public, kem_fingerprint, identity_key_hash) \
         VALUES ($1, $2, $3, 'active', 'gw-a', 'linux', '\\x00', $4, '\\x00')",
    )
    .bind(device)
    .bind(a)
    .bind(msp)
    .bind(Uuid::now_v7().to_string())
    .execute(&pools.owner)
    .await
    .unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let doc = json!({ "database": { "engine": "postgres", "url": "postgres://db.lan:5432/x", "tls": "disable" } });
    let integration = store::create(&mut tx, &ctx, msp, Some("erp"), &doc.to_string())
        .await
        .unwrap()
        .summary
        .id;
    tx.commit().await.unwrap();
    let make = |org: Uuid, via: String| {
        let (pools, crypto, ctx) = (pools.clone(), crypto.clone(), ctx.clone());
        async move {
            let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
            let mut settings = serde_json::Map::new();
            settings.insert("via".into(), json!(via));
            settings.insert("allow_unverified_tls_over_tunnel".into(), json!(true));
            let r = connections::create(
                &mut tx,
                &crypto,
                &ctx,
                org,
                integration,
                &ConnectionInput {
                    name: unique("c"),
                    settings,
                    ..ConnectionInput::default()
                },
            )
            .await;
            tx.rollback().await.unwrap();
            r.map(|_| ()).map_err(|e| e.to_string())
        }
    };
    // Not a route.
    assert!(make(a, "agent:nope".into()).await.is_err());
    assert!(make(a, "router:1".into()).await.is_err());
    // No such device or site.
    assert!(make(a, format!("agent:{}", Uuid::now_v7())).await.is_err());
    assert!(make(a, format!("site:{}", Uuid::now_v7())).await.is_err());
    // Client A may; client B may not, nor the MSP above A (routing skips
    // egress, so an ancestor isn't enough), nor an organization below A
    // until the device is shared with it.
    assert_eq!(make(a, format!("agent:{device}")).await, Ok(()));
    for org in [b, msp] {
        let theirs = make(org, format!("agent:{device}")).await;
        assert!(
            theirs
                .as_ref()
                .is_err_and(|e| e.contains("another organization")),
            "{theirs:?}"
        );
    }
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let below = huxley_orgs::create(
        &mut tx,
        &ctx,
        a,
        huxley_orgs::OrgKind::Client,
        &unique("A site"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    assert!(make(below, format!("agent:{device}")).await.is_err());
    sqlx::query(
        "INSERT INTO agent_tunnel_shares (device_id, device_org_id, org_id) VALUES ($1, $2, $3)",
    )
    .bind(device)
    .bind(a)
    .bind(below)
    .execute(&pools.owner)
    .await
    .unwrap();
    assert_eq!(make(below, format!("agent:{device}")).await, Ok(()));

    // A routed connection's TLS must verify unless it opts out.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let mut settings = serde_json::Map::new();
    settings.insert("via".into(), json!(format!("agent:{device}")));
    let r = connections::create(
        &mut tx,
        &crypto,
        &ctx,
        a,
        integration,
        &ConnectionInput {
            name: unique("c"),
            settings: settings.clone(),
            ..ConnectionInput::default()
        },
    )
    .await;
    assert!(
        r.as_ref().is_err_and(|e| e.to_string().contains("verify")),
        "{r:?}"
    );
    tx.rollback().await.unwrap();
    settings.insert("tls_mode".into(), json!("verify"));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let ok = connections::create(
        &mut tx,
        &crypto,
        &ctx,
        a,
        integration,
        &ConnectionInput {
            name: unique("c"),
            settings,
            ..ConnectionInput::default()
        },
    )
    .await;
    assert!(ok.is_ok(), "{ok:?}");
    tx.rollback().await.unwrap();
}

/// sc-430: a pooled session whose server closed it (here PostgreSQL
/// terminating the backend) ends its tunnel at once, not after the
/// agent's half-closed idle, and the next step gets a fresh session
/// instead of the dead one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pooled_session_the_server_closed_ends_its_tunnel_and_is_replaced() {
    let pg = postgres();
    let Some(w) = world("db_tunnels_closed", std::slice::from_ref(&pg.target)).await else {
        return;
    };
    let doc = json!({ "database": { "engine": "postgres", "url": pg.url, "tls": "disable" } });
    let connection = w.add("pg-db", &doc, &pg, w.client, &w.via()).await;
    let pid = |out: Json| out["out"]["rows"][0]["n"].as_i64().expect("a backend pid");
    let ask = "SELECT pg_backend_pid() AS n";
    let (first, out) = w.run_statement(w.client, "pg-db", &connection, ask).await;
    let backend = pid(out.expect("the first step"));
    let audits = w.tunnel_audits().await;
    let tunnel = audits
        .iter()
        .find(|d| d["run"] == json!(first))
        .map(|d| d["tunnelId"].clone())
        .expect("the first step's tunnel");

    // The server ends the pooled session.
    let started = Instant::now();
    let terminated: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1::int)")
        .bind(i32::try_from(backend).unwrap())
        .fetch_one(&w.pools.owner)
        .await
        .unwrap();
    assert!(terminated);
    wait_for("the tunnel to end", || async {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_events WHERE action = 'tunnel.closed' \
              AND details->'tunnelId' = $1",
        )
        .bind(&tunnel)
        .fetch_one(&w.pools.owner)
        .await
        .unwrap();
        (n == 1).then_some(())
    })
    .await;
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the tunnel ended in {:?}, not after the half-closed idle",
        started.elapsed()
    );

    // The next step doesn't get the dead session: a fresh one, through a
    // new tunnel.
    let (again, out) = w.run_statement(w.client, "pg-db", &connection, ask).await;
    let fresh = pid(out.expect("the next step gets a fresh session"));
    assert_ne!(fresh, backend);
    assert!(
        w.tunnel_audits()
            .await
            .iter()
            .any(|d| d["run"] == json!(again)),
        "a new tunnel for the fresh session"
    );
    w.stop.cancel();
}
