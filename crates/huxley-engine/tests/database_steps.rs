//! Database steps (ADR-143) against real databases: `sql.query` and
//! `sql.execute` on PostgreSQL (the test server itself, always), and on
//! MySQL/MariaDB and SQL Server when `HUXLEY_TEST_MYSQL_URL` /
//! `HUXLEY_TEST_MSSQL_URL` point at one (`mysql://user:pass@host:port/db`,
//! `mssql://user:pass@host:port/db`); `redis.command` when
//! `HUXLEY_TEST_REDIS_URL` points at a Redis or Valkey server
//! (`redis://user:pass@host:port`), over TLS too when
//! `HUXLEY_TEST_REDIS_TLS_URL` (`rediss://…`, its host name in the
//! certificate) and `HUXLEY_TEST_REDIS_CA` (the CA's PEM file) are set;
//! `nosql.*` when `HUXLEY_TEST_MONGODB_URL` points at a `MongoDB` server
//! (`mongodb://user:pass@host:port/db?authSource=admin`), and on
//! emulators: `HUXLEY_TEST_DYNAMODB_URL` (`DynamoDB` Local,
//! `http://host:port`), `HUXLEY_TEST_AZURITE_URL` (Azurite's table
//! service, `http://host:port/devstoreaccount1`) and
//! `HUXLEY_TEST_COSMOS_URL` (the Cosmos DB emulator over http,
//! `http://host:port`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, RunStatus, StartRun};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::database::{DocumentInput, document};
use huxley_integrations::store;
use serde_json::{Value as Json, json};
use uuid::Uuid;

struct Harness {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    crypto: Crypto,
    msp: Uuid,
    client: Uuid,
}

#[derive(Debug, sqlx::FromRow)]
struct RunRow {
    status: RunStatus,
    outputs: Option<Json>,
    error: Option<Json>,
}

async fn org(pools: &TestPools, parent: Uuid, kind: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, $3::org_kind, $4, '')",
    )
    .bind(id)
    .bind(parent)
    .bind(kind)
    .bind(unique("org"))
    .execute(&pools.owner)
    .await
    .unwrap();
    id
}

async fn harness_with(prefix: &str, egress: EgressConfig) -> Option<Harness> {
    harness_config(
        prefix,
        EngineConfig {
            egress,
            ..EngineConfig::default()
        },
    )
    .await
}

async fn harness_config(prefix: &str, config: EngineConfig) -> Option<Harness> {
    let db = isolated(prefix).await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let msp = org(&pools, root, "provider").await;
    let client = org(&pools, msp, "client").await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let engine = Engine::with_config(pools.app.clone(), crypto.clone(), &config);
    Some(Harness {
        _db: db,
        pools,
        engine,
        crypto,
        msp,
        client,
    })
}

fn local() -> EgressConfig {
    EgressConfig {
        private_hosts: vec!["127.0.0.1".into(), "localhost".into()],
        ..EgressConfig::default()
    }
}

/// Where a database URL from the environment points, and its login.
struct Login {
    url: String,
    username: String,
    password: String,
}

fn login(raw: &str, scheme: &str) -> Login {
    let parsed = url::Url::parse(raw).expect("a database URL");
    let host = parsed.host_str().unwrap();
    let port = parsed.port().map_or_default(|p| format!(":{p}"));
    Login {
        url: format!("{scheme}://{host}{port}{}", parsed.path()),
        username: parsed.username().to_owned(),
        password: parsed
            .password()
            .unwrap_or_default()
            .replace("%21", "!")
            .replace("%40", "@"),
    }
}

impl Harness {
    /// Registers a database `key` in the MSP with two shared connections
    /// to it, `<key>-main` (the nearest) and `<key>-other`.
    async fn add_database(&self, key: &str, doc: &Json, login: &Login) -> Uuid {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let integration = store::create(&mut tx, &ctx, self.msp, Some(key), &doc.to_string())
            .await
            .unwrap();
        for name in ["main", "other"] {
            // A server without a password (Redis): a connection without one.
            let input = if login.password.is_empty() {
                ConnectionInput {
                    name: name.into(),
                    key: Some(format!("{key}-{name}")),
                    shared: true,
                    ..ConnectionInput::default()
                }
            } else {
                ConnectionInput {
                    name: name.into(),
                    key: Some(format!("{key}-{name}")),
                    auth_scheme: Some("login".into()),
                    settings: [("username".to_owned(), json!(login.username))]
                        .into_iter()
                        .collect(),
                    secrets: [("password".to_owned(), login.password.clone())].into(),
                    shared: true,
                    ..ConnectionInput::default()
                }
            };
            connections::create(
                &mut tx,
                &self.crypto,
                &ctx,
                self.msp,
                integration.summary.id,
                &input,
            )
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        integration.summary.id
    }

    async fn run(&self, org: Uuid, steps: &str) -> (Uuid, RunRow) {
        let yaml = format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n  steps:\n{steps}"
        );
        let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let id = self
            .engine
            .start_run(
                &mut tx,
                StartRun {
                    org_id: org,
                    workflow_id: None,
                    version: None,
                    document: Some(document),
                    trigger_type: "manual".into(),
                    trigger: json!({ "min": 2, "name": "beta", "since": "2026-01-01T00:00:00Z" }),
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
            let run: RunRow =
                sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if run.status.is_finished() {
                return (id, run);
            }
            assert!(Instant::now() < deadline, "run didn't finish: {run:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn step_error(&self, run: Uuid, key: &str) -> Json {
        sqlx::query_scalar(
            "SELECT error FROM step_runs WHERE run_id = $1 AND step_key = $2 ORDER BY attempt DESC LIMIT 1",
        )
        .bind(run)
        .bind(key)
        .fetch_one(&self.pools.owner)
        .await
        .unwrap()
    }

    /// Runs one step and returns its output (asserting it succeeded).
    async fn output(&self, org: Uuid, step: &str) -> Json {
        let steps = format!(
            "    - {step}\n    - {{ id: done, type: return, outputs: {{ out: \"{{{{ steps.s.output }}}}\" }} }}\n"
        );
        let (_, run) = self.run(org, &steps).await;
        assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
        run.outputs.unwrap()["out"].clone()
    }

    /// Runs one step that fails and returns its error.
    async fn failure(&self, org: Uuid, step: &str) -> Json {
        let (id, run) = self.run(org, &format!("    - {step}\n")).await;
        assert_eq!(run.status, RunStatus::Failed, "{run:?}");
        let _ = run.error;
        self.step_error(id, "s").await
    }
}

/// The test PostgreSQL server, as a database integration pointing at the
/// isolated test database itself.
async fn postgres_login(h: &Harness) -> Login {
    let admin = std::env::var("HUXLEY_TEST_DATABASE_URL").unwrap();
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
    let mut l = login(&admin, "postgres");
    let (base, _) = l.url.rsplit_once('/').unwrap();
    l.url = format!("{base}/{name}");
    l
}

fn pg_doc(url: &str, extra: &Json) -> Json {
    let mut db = json!({ "engine": "postgres", "url": url, "tls": "disable" });
    for (k, v) in extra.as_object().unwrap() {
        db[k] = v.clone();
    }
    json!({ "database": db })
}

async fn seed_postgres(h: &Harness) {
    sqlx::raw_sql(
        "CREATE TABLE ext_invoices (id serial PRIMARY KEY, number text NOT NULL, total numeric(12,2), \
           due_at timestamptz, ref uuid, tags text[], meta jsonb, paid boolean DEFAULT false, day date); \
         INSERT INTO ext_invoices (number, total, due_at, ref, tags, meta, day) VALUES \
           ('A-1', 10.50, '2025-06-01T00:00:00Z', '0191d1a2-0000-7000-8000-000000000001', '{x,y}', '{\"k\": 1}', '2025-06-01'), \
           ('B-2', 99.99, '2026-06-01T00:00:00Z', NULL, '{}', NULL, NULL), \
           ('C-3', 5, '2026-07-01T00:00:00Z', NULL, NULL, '[1,2]', '2026-07-01'); \
         GRANT ALL ON ext_invoices TO PUBLIC; GRANT ALL ON SEQUENCE ext_invoices_id_seq TO PUBLIC;",
    )
    .execute(&h.pools.owner)
    .await
    .unwrap();
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn postgres_queries_bind_values_as_parameters() {
    let Some(h) = harness_with("sql_pg", local()).await else {
        return;
    };
    seed_postgres(&h).await;
    let l = postgres_login(&h).await;
    h.add_database("erp", &pg_doc(&l.url, &json!({})), &l).await;

    // Typed parameters: a string fills a timestamptz, a number a numeric.
    let out = h
        .output(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "SELECT id, number, total, due_at, ref, tags, meta, paid, day, total AS number FROM ext_invoices WHERE due_at > $1 AND total > $2 ORDER BY id", params: ["{{ trigger.since }}", "{{ trigger.min }}"] }"#,
        )
        .await;
    assert_eq!(out["row_count"], 2, "{out}");
    assert_eq!(out["truncated"], false);
    let row = &out["rows"][0];
    assert_eq!(row["number"], "B-2");
    assert_eq!(row["number_2"], 99.99);
    assert_eq!(row["total"], 99.99);
    assert_eq!(row["due_at"], "2026-06-01T00:00:00Z");
    assert_eq!(row["ref"], Json::Null);
    assert_eq!(row["tags"], json!([]));
    assert_eq!(row["paid"], false);
    assert_eq!(out["rows"][1]["meta"], json!([1, 2]));
    assert_eq!(out["rows"][1]["day"], "2026-07-01");
    assert_eq!(
        out["columns"][3],
        json!({ "name": "due_at", "type": "TIMESTAMPTZ" })
    );

    // A value that looks like SQL is only ever a value.
    let out = h
        .output(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "SELECT count(*) AS n FROM ext_invoices WHERE number = $1", params: ["A-1' OR '1'='1"] }"#,
        )
        .await;
    assert_eq!(out["rows"][0]["n"], 0);

    // Arrays, UUIDs and JSON parameters.
    let out = h
        .output(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "SELECT number FROM ext_invoices WHERE number = ANY($1) OR ref = $2 OR meta @> $3 ORDER BY id", params: [["C-3"], "0191d1a2-0000-7000-8000-000000000001", { k: 1 }] }"#,
        )
        .await;
    assert_eq!(
        out["rows"],
        json!([{ "number": "A-1" }, { "number": "C-3" }])
    );

    // Row limits truncate rather than fail.
    let out = h
        .output(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "SELECT id FROM ext_invoices ORDER BY id", max_rows: 2 }"#,
        )
        .await;
    assert_eq!(out["row_count"], 2);
    assert_eq!(out["truncated"], true);

    // Writes report what they changed, and commit.
    let out = h
        .output(
            h.client,
            r#"{ id: s, type: sql.execute, database: erp, sql: "UPDATE ext_invoices SET paid = true WHERE total < $1", params: [50] }"#,
        )
        .await;
    assert_eq!(out, json!({ "rows_affected": 2 }));
    let paid: i64 = sqlx::query_scalar("SELECT count(*) FROM ext_invoices WHERE paid")
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
    assert_eq!(paid, 2);
    let out = h
        .output(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "INSERT INTO ext_invoices (number) VALUES ($1) RETURNING id, number", params: ["D-4"] }"#,
        )
        .await;
    assert_eq!(out["rows"][0]["number"], "D-4");

    // Failures say why, with the database's code.
    let e = h
        .failure(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "SELECT * FROM nowhere" }"#,
        )
        .await;
    assert_eq!(e["kind"], "database", "{e}");
    assert_eq!(e["code"], "42P01");
    let e = h
        .failure(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "SELECT $1::int + $2::int AS n", params: [1] }"#,
        )
        .await;
    assert_eq!(e["kind"], "definition", "{e}");
    assert!(e["message"].as_str().unwrap().contains("$1, $2"), "{e}");
    let e = h
        .failure(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "SELECT $1::int AS n", params: ["many"] }"#,
        )
        .await;
    assert_eq!(e["kind"], "definition", "{e}");
    let e = h
        .failure(
            h.client,
            r#"{ id: s, type: sql.query, database: nope, sql: "SELECT 1" }"#,
        )
        .await;
    assert_eq!(e["kind"], "definition", "{e}");
}

#[tokio::test]
async fn read_only_databases_refuse_writes() {
    let Some(h) = harness_with("sql_ro", local()).await else {
        return;
    };
    seed_postgres(&h).await;
    let l = postgres_login(&h).await;
    h.add_database(
        "erp",
        &pg_doc(
            &l.url,
            &json!({ "read_only": true, "limits": { "max_rows": 1, "statement_timeout": "1s" } }),
        ),
        &l,
    )
    .await;
    let e = h
        .failure(
            h.client,
            r#"{ id: s, type: sql.execute, database: erp, sql: "DELETE FROM ext_invoices" }"#,
        )
        .await;
    assert_eq!(e["kind"], "read_only", "{e}");
    // A write hidden in a query fails on the server (read-only transaction).
    let e = h
        .failure(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "DELETE FROM ext_invoices RETURNING id" }"#,
        )
        .await;
    assert_eq!(e["kind"], "database", "{e}");
    assert_eq!(e["code"], "25006");
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM ext_invoices")
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
    assert_eq!(left, 3);
    // The database's row limit caps what a step asks for.
    let out = h
        .output(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "SELECT id FROM ext_invoices", max_rows: 100 }"#,
        )
        .await;
    assert_eq!(out["row_count"], 1);
    // And its statement time-out stops long ones on the server.
    let e = h
        .failure(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "SELECT pg_sleep(5)" }"#,
        )
        .await;
    assert_eq!(e["kind"], "timeout", "{e}");
}

#[tokio::test]
async fn pooled_connections_are_never_shared_across_organizations_or_connections() {
    let Some(h) = harness_with("sql_pool", local()).await else {
        return;
    };
    let l = postgres_login(&h).await;
    h.add_database("erp", &pg_doc(&l.url, &json!({})), &l).await;
    let pid = |org: Uuid, connection: &'static str| {
        let h = &h;
        async move {
            h.output(
                org,
                &format!(
                    r#"{{ id: s, type: sql.query, database: erp, connection: {connection}, sql: "SELECT pg_backend_pid() AS pid" }}"#
                ),
            )
            .await["rows"][0]["pid"]
                .as_i64()
                .unwrap()
        }
    };
    let first = pid(h.client, "erp-main").await;
    assert_eq!(
        pid(h.client, "erp-main").await,
        first,
        "reused for the same org"
    );
    assert_ne!(pid(h.msp, "erp-main").await, first, "not for another org");
    assert_ne!(
        pid(h.client, "erp-other").await,
        first,
        "not for another connection"
    );
}

/// sc-434: a direct pooled connection whose backend the server ended
/// while it sat idle is replaced: the next step runs on a fresh one. And
/// a statement whose connection broke while it ran is never run again.
#[tokio::test]
async fn pooled_connections_the_server_closed_are_replaced() {
    let Some(h) = harness_with("sql_pool_closed", local()).await else {
        return;
    };
    let l = postgres_login(&h).await;
    h.add_database("erp", &pg_doc(&l.url, &json!({})), &l).await;
    let pid = || async {
        h.output(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, connection: erp-main, sql: "SELECT pg_backend_pid() AS pid" }"#,
        )
        .await["rows"][0]["pid"]
            .as_i64()
            .unwrap()
    };
    let owner = &h.pools.owner;
    let gone = |pid: i64| async move {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left: i64 =
                sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE pid = $1")
                    .bind(i32::try_from(pid).unwrap())
                    .fetch_one(owner)
                    .await
                    .unwrap();
            if left == 0 {
                return;
            }
            assert!(Instant::now() < deadline, "backend {pid} didn't end");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let first = pid().await;
    assert_eq!(pid().await, first, "pooled");
    // The server ends the idle connection (as a restart or an idle
    // timeout would).
    let ended: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(i32::try_from(first).unwrap())
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
    assert!(ended);
    gone(first).await;
    let second = pid().await;
    assert_ne!(second, first, "a fresh connection");
    assert_eq!(pid().await, second, "which is pooled in turn");

    // A statement that ran, then lost its connection: the step fails, and
    // the statement isn't run again on a fresh connection (the sequence
    // moved once, which no rollback undoes).
    sqlx::raw_sql("CREATE SEQUENCE sc434_runs; GRANT ALL ON SEQUENCE sc434_runs TO PUBLIC;")
        .execute(&h.pools.owner)
        .await
        .unwrap();
    let failure = h
        .failure(
            h.client,
            r#"{ id: s, type: sql.execute, database: erp, connection: erp-main, sql: "SELECT nextval('sc434_runs'), pg_terminate_backend(pg_backend_pid())" }"#,
        )
        .await;
    assert!(failure["message"].is_string(), "{failure}");
    let runs: i64 = sqlx::query_scalar("SELECT last_value FROM sc434_runs")
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
    assert_eq!(runs, 1, "run once, never retried: {failure}");
    gone(second).await;
    let third = pid().await;
    assert_ne!(third, second, "the broken connection wasn't kept");
}

#[tokio::test]
async fn the_egress_policy_applies() {
    let Some(h) = harness_with("sql_egress", EgressConfig::default()).await else {
        return;
    };
    let l = postgres_login(&h).await;
    h.add_database("erp", &pg_doc(&l.url, &json!({})), &l).await;
    let e = h
        .failure(
            h.client,
            r#"{ id: s, type: sql.query, database: erp, sql: "SELECT 1" }"#,
        )
        .await;
    assert_eq!(e["kind"], "egress", "{e}");
    // Test Connection says the same.
    let tested = h.engine.test_database(h.client, "erp", None).await.unwrap();
    assert_eq!(tested.unwrap_err()["kind"], "egress");
}

#[tokio::test]
async fn test_connection_reports_the_server() {
    let Some(h) = harness_with("sql_test", local()).await else {
        return;
    };
    let l = postgres_login(&h).await;
    h.add_database("erp", &pg_doc(&l.url, &json!({})), &l).await;
    let tested = h
        .engine
        .test_database(h.client, "erp", Some("erp-main"))
        .await
        .unwrap()
        .unwrap();
    assert!(
        tested["server"].as_str().unwrap().starts_with("PostgreSQL"),
        "{tested}"
    );
    // A refused login is an auth failure, and says nothing of the password.
    let wrong = Login {
        username: "nobody_sc305".into(),
        password: "not-the-password".into(),
        ..postgres_login(&h).await
    };
    h.add_database("erp2", &pg_doc(&wrong.url, &json!({})), &wrong)
        .await;
    let e = h
        .engine
        .test_database(h.client, "erp2", None)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(e["kind"], "auth", "{e}");
    assert!(!e.to_string().contains("not-the-password"));
}

#[tokio::test]
async fn mysql_and_mariadb() {
    let Ok(raw) = std::env::var("HUXLEY_TEST_MYSQL_URL") else {
        eprintln!("skipping: HUXLEY_TEST_MYSQL_URL is not set");
        return;
    };
    let Some(h) = harness_with("sql_my", local()).await else {
        return;
    };
    let l = login(&raw, "mysql");
    let table = unique("t").replace(' ', "_");
    // MariaDB's image has no TLS; MySQL 8's logins need it.
    let tls = std::env::var("HUXLEY_TEST_MYSQL_TLS").unwrap_or_else(|_| "disable".into());
    let doc = json!({ "database": { "engine": "mysql", "url": l.url, "tls": tls } });
    h.add_database("shop", &doc, &l).await;
    let create = format!(
        r#"{{ id: s, type: sql.execute, database: shop, sql: "CREATE TABLE {table} (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(50), price DECIMAL(8,2), seen DATETIME, flags BIGINT UNSIGNED, doc JSON)" }}"#
    );
    h.output(h.client, &create).await;
    let out = h
        .output(
            h.client,
            &format!(
                r#"{{ id: s, type: sql.execute, database: shop, sql: "INSERT INTO {table} (name, price, seen, flags, doc) VALUES (?, ?, ?, ?, ?), ('beta', 2.5, NULL, 1, NULL)", params: ["alpha", 1.25, "2026-01-02 03:04:05", 18446744073709551615, "{{\"a\": 1}}"] }}"#
            ),
        )
        .await;
    assert_eq!(out["rows_affected"], 2);
    let out = h
        .output(
            h.client,
            &format!(
                r#"{{ id: s, type: sql.query, database: shop, sql: "SELECT id, name, price, seen, flags, doc FROM {table} WHERE name <> ? ORDER BY id", params: ["{{{{ trigger.name }}}}"] }}"#
            ),
        )
        .await;
    assert_eq!(out["row_count"], 1, "{out}");
    let row = &out["rows"][0];
    assert_eq!(row["name"], "alpha");
    assert_eq!(row["price"], 1.25);
    assert_eq!(row["seen"], "2026-01-02T03:04:05");
    assert_eq!(row["flags"], json!(18_446_744_073_709_551_615_u64));
    // MySQL's JSON type comes back as JSON; MariaDB's is text.
    assert!(
        row["doc"] == json!({ "a": 1 }) || row["doc"] == json!("{\"a\": 1}"),
        "{row}"
    );
    let e = h
        .failure(
            h.client,
            &format!(r#"{{ id: s, type: sql.query, database: shop, sql: "SELECT * FROM {table} WHERE id = ?" }}"#),
        )
        .await;
    assert_eq!(e["kind"], "definition", "{e}");
    h.output(
        h.client,
        &format!(r#"{{ id: s, type: sql.execute, database: shop, sql: "DROP TABLE {table}" }}"#),
    )
    .await;
}

#[tokio::test]
async fn sql_server() {
    let Ok(raw) = std::env::var("HUXLEY_TEST_MSSQL_URL") else {
        eprintln!("skipping: HUXLEY_TEST_MSSQL_URL is not set");
        return;
    };
    let Some(h) = harness_with("sql_ms", local()).await else {
        return;
    };
    let l = login(&raw, "mssql");
    let table = unique("t").replace(' ', "_");
    let doc = json!({ "database": { "engine": "mssql", "url": l.url, "tls": "require" } });
    h.add_database("ms", &doc, &l).await;
    let ro = json!({ "database": { "engine": "mssql", "url": l.url, "tls": "require", "read_only": true } });
    h.add_database("ms-ro", &ro, &l).await;
    h.output(
        h.client,
        &format!(
            r#"{{ id: s, type: sql.execute, database: ms, sql: "CREATE TABLE {table} (id INT IDENTITY PRIMARY KEY, name NVARCHAR(50), price DECIMAL(8,2), seen DATETIME2, ref UNIQUEIDENTIFIER, ok BIT)" }}"#
        ),
    )
    .await;
    let out = h
        .output(
            h.client,
            &format!(
                r#"{{ id: s, type: sql.execute, database: ms, sql: "INSERT INTO {table} (name, price, seen, ref, ok) VALUES (@P1, @P2, @P3, @P4, @P5)", params: ["alpha", 1.25, "2026-01-02T03:04:05", "0191d1a2-0000-7000-8000-000000000001", true] }}"#
            ),
        )
        .await;
    assert_eq!(out["rows_affected"], 1);
    let out = h
        .output(
            h.client,
            &format!(
                r#"{{ id: s, type: sql.query, database: ms, sql: "SELECT id, name, price, seen, ref, ok FROM {table} WHERE name = @P1", params: ["alpha"] }}"#
            ),
        )
        .await;
    let row = &out["rows"][0];
    assert_eq!(row["name"], "alpha", "{out}");
    assert_eq!(row["price"], 1.25);
    assert_eq!(row["seen"], "2026-01-02T03:04:05");
    assert_eq!(row["ok"], true);
    // Read only rolls back what a query changed.
    h.output(
        h.client,
        &format!(
            r#"{{ id: s, type: sql.query, database: ms-ro, sql: "DELETE FROM {table}; SELECT COUNT(*) AS n FROM {table}" }}"#
        ),
    )
    .await;
    let out = h
        .output(
            h.client,
            &format!(r#"{{ id: s, type: sql.query, database: ms, sql: "SELECT COUNT(*) AS n FROM {table}" }}"#),
        )
        .await;
    assert_eq!(out["rows"][0]["n"], 1, "{out}");
    let e = h
        .failure(
            h.client,
            &format!(
                r#"{{ id: s, type: sql.execute, database: ms-ro, sql: "DROP TABLE {table}" }}"#
            ),
        )
        .await;
    assert_eq!(e["kind"], "read_only");
    h.output(
        h.client,
        &format!(r#"{{ id: s, type: sql.execute, database: ms, sql: "DROP TABLE {table}" }}"#),
    )
    .await;
}

#[test]
fn add_database_documents_import() {
    let input: DocumentInput = serde_json::from_value(json!({
        "engine": "postgres", "host": "db.example.com", "database": "erp", "readOnly": true
    }))
    .unwrap();
    let imported = huxley_integrations::import_value(document(&input)).unwrap();
    assert!(huxley_integrations::database::is_database(
        &imported.definition
    ));
}

/// A Redis database document.
fn redis_doc(url: &str, extra: &Json) -> Json {
    let mut db = json!({ "engine": "redis", "url": url, "tls": "disable" });
    for (k, v) in extra.as_object().unwrap() {
        db[k] = v.clone();
    }
    json!({ "database": db })
}

/// A Redis login from a URL: `default` when it names no user.
fn redis_login(raw: &str, scheme: &str) -> Login {
    let mut l = login(raw, scheme);
    if l.username.is_empty() {
        l.username = "default".into();
    }
    l
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn redis_commands_send_arguments_as_values() {
    let Ok(raw) = std::env::var("HUXLEY_TEST_REDIS_URL") else {
        eprintln!("skipping: HUXLEY_TEST_REDIS_URL is not set");
        return;
    };
    let Some(h) = harness_with("redis_steps", local()).await else {
        return;
    };
    let l = redis_login(&raw, "redis");
    let prefix = unique("hx").replace(' ', "_");
    h.add_database("cache", &redis_doc(&l.url, &json!({})), &l)
        .await;
    h.add_database(
        "cache-ro",
        &redis_doc(&l.url, &json!({ "read_only": true })),
        &l,
    )
    .await;

    // An argument holding a newline and another command stays one value.
    let hostile = r"v\r\nFLUSHALL\r\n";
    let out = h
        .output(
            h.client,
            &format!(
                "{{ id: s, type: redis.command, database: cache, command: set, \
                 args: [\"{prefix}:k\", \"{hostile}\", EX, 60] }}"
            ),
        )
        .await;
    assert_eq!(out, json!({ "result": "OK" }));
    let out = h
        .output(
            h.client,
            &format!("{{ id: s, type: redis.command, database: cache, command: GET, args: [\"{prefix}:k\"] }}"),
        )
        .await;
    assert_eq!(out["result"], json!("v\r\nFLUSHALL\r\n"));
    let out = h
        .output(
            h.client,
            &format!("{{ id: s, type: redis.command, database: cache, command: TTL, args: [\"{prefix}:k\"] }}"),
        )
        .await;
    assert!(
        out["result"]
            .as_i64()
            .is_some_and(|t| (1..=60).contains(&t)),
        "{out}"
    );

    // Numbers, hashes as objects, lists, nil.
    for (command, args, expected) in [
        ("INCRBY", json!([format!("{prefix}:n"), 5]), json!(5)),
        ("INCR", json!([format!("{prefix}:n")]), json!(6)),
        (
            "HSET",
            json!([format!("{prefix}:h"), "a", "1", "b", "{{ trigger.name }}"]),
            json!(2),
        ),
        (
            "HGETALL",
            json!([format!("{prefix}:h")]),
            json!({ "a": "1", "b": "beta" }),
        ),
        ("RPUSH", json!([format!("{prefix}:l"), "x", "y"]), json!(2)),
        (
            "LRANGE",
            json!([format!("{prefix}:l"), 0, -1]),
            json!(["x", "y"]),
        ),
        ("GET", json!([format!("{prefix}:missing")]), Json::Null),
        (
            "DEL",
            json!([
                format!("{prefix}:k"),
                format!("{prefix}:n"),
                format!("{prefix}:h"),
                format!("{prefix}:l")
            ]),
            json!(4),
        ),
    ] {
        let step = json!({ "id": "s", "type": "redis.command", "database": "cache",
                           "command": command, "args": args });
        let out = h.output(h.client, &step.to_string()).await;
        assert_eq!(out["result"], expected, "{command}");
    }

    // Error replies keep their code.
    h.output(
        h.client,
        &format!("{{ id: s, type: redis.command, database: cache, command: SET, args: [\"{prefix}:s\", x] }}"),
    )
    .await;
    let failure = h
        .failure(
            h.client,
            &format!("{{ id: s, type: redis.command, database: cache, command: LPUSH, args: [\"{prefix}:s\", y] }}"),
        )
        .await;
    assert_eq!(failure["kind"], "database", "{failure}");
    assert_eq!(failure["code"], "WRONGTYPE", "{failure}");

    // Read-only databases only read.
    let failure = h
        .failure(
            h.client,
            &format!("{{ id: s, type: redis.command, database: cache-ro, command: DEL, args: [\"{prefix}:s\"] }}"),
        )
        .await;
    assert_eq!(failure["kind"], "read_only", "{failure}");
    let out = h
        .output(
            h.client,
            &format!("{{ id: s, type: redis.command, database: cache-ro, command: GET, args: [\"{prefix}:s\"] }}"),
        )
        .await;
    assert_eq!(out["result"], "x");

    // A big SCAN COUNT is refused before connecting.
    let failure = h
        .failure(
            h.client,
            "{ id: s, type: redis.command, database: cache, command: SCAN, args: [0, COUNT, 100000] }",
        )
        .await;
    assert_eq!(failure["kind"], "definition", "{failure}");

    // A SQL step can't use it, nor a Redis step a SQL database.
    let failure = h
        .failure(
            h.client,
            "{ id: s, type: sql.query, database: cache, sql: SELECT 1 }",
        )
        .await;
    assert_eq!(failure["kind"], "definition", "{failure}");

    // A wrong password is an auth failure, without the password (on a
    // server that has one: without, Redis takes any).
    if !l.password.is_empty() {
        wrong_password(&h, &raw, &l).await;
    }

    let tested = h
        .engine
        .test_database(h.client, "cache", None)
        .await
        .unwrap()
        .unwrap();
    assert!(
        tested["server"]
            .as_str()
            .is_some_and(|s| s.starts_with("Redis") || s.starts_with("Valkey")),
        "{tested}"
    );
}

async fn wrong_password(h: &Harness, raw: &str, l: &Login) {
    let bad = Login {
        password: "not-the-password-sc305".into(),
        ..redis_login(raw, "redis")
    };
    h.add_database("cache-bad", &redis_doc(&l.url, &json!({})), &bad)
        .await;
    let failure = h
        .failure(
            h.client,
            "{ id: s, type: redis.command, database: cache-bad, command: PING }",
        )
        .await;
    assert_eq!(failure["kind"], "auth", "{failure}");
    assert!(!failure.to_string().contains("not-the-password-sc305"));
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn redis_cluster_commands_go_to_the_slots_node() {
    let Ok(raw) = std::env::var("HUXLEY_TEST_REDIS_CLUSTER_URL") else {
        eprintln!("skipping: HUXLEY_TEST_REDIS_CLUSTER_URL is not set");
        return;
    };
    let Some(h) = harness_with("redis_cluster", local()).await else {
        return;
    };
    let l = redis_login(&raw, "redis");
    let prefix = unique("hx").replace(' ', "_");
    h.add_database("cluster", &redis_doc(&l.url, &json!({})), &l)
        .await;
    // `hxmoved` may not run CLUSTER (see tests/redis-cluster.sh): its steps
    // get no slot map and only find the node by following MOVED.
    let moved = Login {
        url: l.url.clone(),
        username: "hxmoved".into(),
        password: "hxmoved".into(),
    };
    h.add_database("cluster-moved", &redis_doc(&l.url, &json!({})), &moved)
        .await;
    for database in ["cluster", "cluster-moved"] {
        // Keys all over the slots, so on every node.
        for i in 0..24 {
            let out = h
                .output(
                    h.client,
                    &format!(
                        "{{ id: s, type: redis.command, database: {database}, command: SET, \
                         args: [\"{prefix}:{database}:{i}\", \"v{i}\", EX, 60] }}"
                    ),
                )
                .await;
            assert_eq!(out, json!({ "result": "OK" }), "{database} {i}");
        }
        for i in 0..24 {
            let out = h
                .output(
                    h.client,
                    &format!(
                        "{{ id: s, type: redis.command, database: {database}, command: GET, \
                         args: [\"{prefix}:{database}:{i}\"] }}"
                    ),
                )
                .await;
            assert_eq!(out["result"], json!(format!("v{i}")), "{database} {i}");
        }
        // Keys with one hash tag share a slot, so multi-key commands work.
        let out = h
            .output(
                h.client,
                &format!(
                    "{{ id: s, type: redis.command, database: {database}, command: MSET, \
                     args: [\"{{{prefix}}}:a\", \"1\", \"{{{prefix}}}:b\", \"2\"] }}"
                ),
            )
            .await;
        assert_eq!(out, json!({ "result": "OK" }));
        let out = h
            .output(
                h.client,
                &format!(
                    "{{ id: s, type: redis.command, database: {database}, command: MGET, \
                     args: [\"{{{prefix}}}:a\", \"{{{prefix}}}:b\"] }}"
                ),
            )
            .await;
        assert_eq!(out["result"], json!(["1", "2"]));
        // Keys in different slots: the cluster's own error.
        let failure = h
            .failure(
                h.client,
                &format!(
                    "{{ id: s, type: redis.command, database: {database}, command: MGET, \
                     args: [\"{prefix}:{database}:1\", \"{prefix}:{database}:2\", \"{prefix}:{database}:3\"] }}"
                ),
            )
            .await;
        assert_eq!(failure["code"], "CROSSSLOT", "{failure}");
    }
    let tested = h
        .engine
        .test_database(h.client, "cluster", None)
        .await
        .unwrap()
        .unwrap();
    assert!(
        tested["server"]
            .as_str()
            .is_some_and(|s| s.ends_with("(cluster)")),
        "{tested}"
    );

    // SCAN walks every master, its cursor naming the node.
    let all: std::collections::BTreeSet<String> =
        (0..24).map(|i| format!("{prefix}:cluster:{i}")).collect();
    assert_eq!(scan_all(&h, "cluster", &prefix).await, all);
    let failure = h
        .failure(
            h.client,
            "{ id: s, type: redis.command, database: cluster, command: SCAN, args: [\"17\"] }",
        )
        .await;
    assert_eq!(failure["kind"], "definition", "{failure}");
    // Without the slot map, a SCAN can't cover the cluster.
    let failure = h
        .failure(
            h.client,
            "{ id: s, type: redis.command, database: cluster-moved, command: SCAN, args: [\"0\"] }",
        )
        .await;
    assert_eq!(failure["kind"], "database", "{failure}");

    // Replica reads: `hxreplica` exists only on the replicas (PORT+3 to
    // PORT+5), so its reads work only if they go to one, and its writes
    // (which go to the masters) are refused.
    let port: u16 = l.url.rsplit(':').next().unwrap().parse().unwrap();
    let replica = Login {
        url: format!("redis://127.0.0.1:{}", port + 3),
        username: "hxreplica".into(),
        password: "hxreplica".into(),
    };
    h.add_database(
        "cluster-replica",
        &redis_doc(
            &replica.url,
            &json!({ "redis": { "read_from": "replica" } }),
        ),
        &replica,
    )
    .await;
    for i in 0..24 {
        let step = format!(
            "{{ id: s, type: redis.command, database: cluster-replica, command: GET, \
             args: [\"{prefix}:cluster:{i}\"] }}"
        );
        let mut out = Json::Null;
        // Replication is asynchronous: wait for it.
        for _ in 0..50 {
            out = h.output(h.client, &step).await;
            if out["result"] == json!(format!("v{i}")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(out["result"], json!(format!("v{i}")), "replica {i}");
    }
    assert_eq!(scan_all(&h, "cluster-replica", &prefix).await, all);
    let failure = h
        .failure(
            h.client,
            &format!(
                "{{ id: s, type: redis.command, database: cluster-replica, command: SET, \
                 args: [\"{prefix}:w\", \"1\"] }}"
            ),
        )
        .await;
    assert_eq!(failure["kind"], "auth", "{failure}");
}

/// Every key matching `<prefix>:<database>:*`, by `SCAN` until the cursor
/// is `0` again.
async fn scan_all(h: &Harness, database: &str, prefix: &str) -> std::collections::BTreeSet<String> {
    let source = if database == "cluster-replica" {
        "cluster"
    } else {
        database
    };
    let mut keys = std::collections::BTreeSet::new();
    let mut cursor = "0".to_owned();
    for _ in 0..100 {
        let out = h
            .output(
                h.client,
                &format!(
                    "{{ id: s, type: redis.command, database: {database}, command: SCAN, \
                     args: [\"{cursor}\", MATCH, \"{prefix}:{source}:*\", COUNT, 100] }}"
                ),
            )
            .await;
        for k in out["result"][1].as_array().unwrap() {
            keys.insert(k.as_str().unwrap().to_owned());
        }
        out["result"][0].as_str().unwrap().clone_into(&mut cursor);
        if cursor == "0" {
            return keys;
        }
        assert!(cursor.contains(':'), "{out}");
    }
    panic!("the SCAN didn't end");
}

/// Redis Sentinel (sc-340): `HUXLEY_TEST_REDIS_SENTINEL_URL` is the
/// Sentinel without a password from `tests/redis-sentinel.sh`; the next
/// port is one with the password `hxpw`.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn redis_sentinel_finds_the_master_and_replicas() {
    let Ok(raw) = std::env::var("HUXLEY_TEST_REDIS_SENTINEL_URL") else {
        eprintln!("skipping: HUXLEY_TEST_REDIS_SENTINEL_URL is not set");
        return;
    };
    let Some(h) = harness_with("redis_sentinel", local()).await else {
        return;
    };
    let open = login(&raw, "redis");
    let port: u16 = open.url.rsplit(':').next().unwrap().parse().unwrap();
    let at = |p: u16, user: &str, password: &str| Login {
        url: format!("redis://127.0.0.1:{p}"),
        username: user.into(),
        password: password.into(),
    };
    let sentinel = |extra: Json| {
        let mut redis = json!({ "sentinel": { "master": "hxmaster" } });
        for (k, v) in extra.as_object().unwrap() {
            redis[k] = v.clone();
        }
        json!({ "redis": redis })
    };
    let main = at(port, "default", "hxpw");
    h.add_database(
        "sentinel",
        &redis_doc(&main.url, &sentinel(json!({}))),
        &main,
    )
    .await;
    // This Sentinel asks for the password: the connection's is used.
    let locked = at(port + 1, "default", "hxpw");
    h.add_database(
        "sentinel-locked",
        &redis_doc(&locked.url, &sentinel(json!({}))),
        &locked,
    )
    .await;
    // The URL's Sentinel is down: the next one listed answers.
    let down = at(port + 7, "default", "hxpw");
    h.add_database(
        "sentinel-next",
        &redis_doc(
            &down.url,
            &json!({ "redis": { "sentinel": { "master": "hxmaster", "nodes": [format!("127.0.0.1:{port}")] } } }),
        ),
        &down,
    )
    .await;
    let replica = at(port, "hxreplica", "hxreplica");
    h.add_database(
        "sentinel-replica",
        &redis_doc(&replica.url, &sentinel(json!({ "read_from": "replica" }))),
        &replica,
    )
    .await;
    h.add_database(
        "sentinel-unknown",
        &redis_doc(
            &main.url,
            &json!({ "redis": { "sentinel": { "master": "nope" } } }),
        ),
        &main,
    )
    .await;
    let key = unique("hx").replace(' ', "_");
    for database in ["sentinel", "sentinel-locked", "sentinel-next"] {
        let out = h
            .output(
                h.client,
                &format!(
                    "{{ id: s, type: redis.command, database: {database}, command: SET, \
                     args: [\"{key}:{database}\", \"v\", EX, 60] }}"
                ),
            )
            .await;
        assert_eq!(out, json!({ "result": "OK" }), "{database}");
        let out = h
            .output(
                h.client,
                &format!(
                    "{{ id: s, type: redis.command, database: {database}, command: GET, \
                     args: [\"{key}:{database}\"] }}"
                ),
            )
            .await;
        assert_eq!(out["result"], "v", "{database}");
    }
    // `hxreplica` exists only on the replica.
    let step = format!(
        "{{ id: s, type: redis.command, database: sentinel-replica, command: GET, \
         args: [\"{key}:sentinel\"] }}"
    );
    let mut out = Json::Null;
    for _ in 0..50 {
        out = h.output(h.client, &step).await;
        if out["result"] == "v" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(out["result"], "v", "{out}");
    let failure = h
        .failure(
            h.client,
            &format!(
                "{{ id: s, type: redis.command, database: sentinel-replica, command: SET, \
                 args: [\"{key}:w\", \"1\"] }}"
            ),
        )
        .await;
    assert_eq!(failure["kind"], "auth", "{failure}");
    let failure = h
        .failure(
            h.client,
            "{ id: s, type: redis.command, database: sentinel-unknown, command: GET, args: [k] }",
        )
        .await;
    assert_eq!(failure["kind"], "connection", "{failure}");
    assert!(
        failure["message"].as_str().unwrap().contains("nope"),
        "{failure}"
    );
    let tested = h
        .engine
        .test_database(h.client, "sentinel", None)
        .await
        .unwrap()
        .unwrap();
    assert!(
        tested["server"]
            .as_str()
            .is_some_and(|s| s.contains("Sentinel master hxmaster")),
        "{tested}"
    );

    // A failover: the master Huxley kept becomes a replica and refuses
    // writes (READONLY), so the Sentinels are asked again.
    let replica_port = (port - 1).to_string();
    sentinel_command(port, "SENTINEL FAILOVER hxmaster").await;
    let mut moved = false;
    for _ in 0..150 {
        let said = sentinel_command(port, "SENTINEL GET-MASTER-ADDR-BY-NAME hxmaster").await;
        if said.contains(&replica_port) {
            moved = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(moved, "the failover didn't happen");
    // The old master turns into a replica a moment after Sentinel says.
    let set = format!(
        "    - {{ id: s, type: redis.command, database: sentinel, command: SET, \
         args: [\"{key}:after\", \"v\", EX, 60] }}\n"
    );
    let mut status = None;
    for _ in 0..50 {
        let (_, run) = h.run(h.client, &set).await;
        status = Some(run.status);
        if run.status == RunStatus::Succeeded {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(status, Some(RunStatus::Succeeded));
}

/// Sends an inline command to a Sentinel and reads what comes back.
async fn sentinel_command(port: u16, command: &str) -> String {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let mut tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    tcp.write_all(format!("{command}\r\n").as_bytes())
        .await
        .unwrap();
    let mut buf = vec![0; 4096];
    let n = tokio::time::timeout(Duration::from_secs(5), tcp.read(&mut buf))
        .await
        .unwrap()
        .unwrap();
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

#[tokio::test]
async fn redis_over_tls_checks_the_certificate() {
    let (Ok(raw), Ok(ca_file)) = (
        std::env::var("HUXLEY_TEST_REDIS_TLS_URL"),
        std::env::var("HUXLEY_TEST_REDIS_CA"),
    ) else {
        eprintln!("skipping: HUXLEY_TEST_REDIS_TLS_URL or HUXLEY_TEST_REDIS_CA is not set");
        return;
    };
    let Some(h) = harness_with("redis_tls", local()).await else {
        return;
    };
    let ca = std::fs::read_to_string(ca_file).unwrap();
    let l = redis_login(&raw, "rediss");
    let ping =
        |key: &str| format!("{{ id: s, type: redis.command, database: {key}, command: PING }}");
    // With its CA: verified.
    h.add_database(
        "tls-ca",
        &redis_doc(&l.url, &json!({ "tls": { "mode": "verify", "ca": ca } })),
        &l,
    )
    .await;
    assert_eq!(h.output(h.client, &ping("tls-ca")).await["result"], "PONG");
    // Without it: the public roots don't know it.
    h.add_database(
        "tls-public",
        &redis_doc(&l.url, &json!({ "tls": "verify" })),
        &l,
    )
    .await;
    let failure = h.failure(h.client, &ping("tls-public")).await;
    assert_eq!(failure["kind"], "connection", "{failure}");
    // Require: encrypted, not checked.
    h.add_database(
        "tls-require",
        &redis_doc(&l.url, &json!({ "tls": "require" })),
        &l,
    )
    .await;
    assert_eq!(
        h.output(h.client, &ping("tls-require")).await["result"],
        "PONG"
    );
    // rediss:// with TLS off still uses TLS (and so fails to verify here).
    h.add_database("tls-off", &redis_doc(&l.url, &json!({})), &l)
        .await;
    let failure = h.failure(h.client, &ping("tls-off")).await;
    assert_eq!(failure["kind"], "connection", "{failure}");
}

// ---- Cloud stores: Cosmos DB, DynamoDB, Table Storage (nosql.*) ----

/// Base64 of HMAC-SHA256, for setting up emulators the way their
/// services sign.
fn hmac_b64(key_b64: &str, text: &str) -> String {
    use base64::Engine as _;
    use hmac::{KeyInit, Mac};
    let b64 = base64::engine::general_purpose::STANDARD;
    let key = b64.decode(key_b64).unwrap();
    let mut mac = <hmac::Hmac<sha2::Sha256> as KeyInit>::new_from_slice(&key).unwrap();
    mac.update(text.as_bytes());
    b64.encode(mac.finalize().into_bytes())
}

fn http_date() -> String {
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let now = time::OffsetDateTime::now_utc();
    format!(
        "{}, {:02} {} {} {:02}:{:02}:{:02} GMT",
        DAYS[usize::from(now.weekday().number_days_from_monday())],
        now.day(),
        MONTHS[usize::from(u8::from(now.month())) - 1],
        now.year(),
        now.hour(),
        now.minute(),
        now.second()
    )
}

impl Harness {
    /// Registers a cloud store `key` with one shared connection,
    /// `<key>-main`, with these settings besides the user name.
    async fn add_store(
        &self,
        key: &str,
        doc: &Json,
        username: &str,
        password: &str,
        settings: &Json,
    ) {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let integration = store::create(&mut tx, &ctx, self.msp, Some(key), &doc.to_string())
            .await
            .unwrap();
        let mut all = settings.as_object().cloned().unwrap_or_default();
        all.insert("username".into(), json!(username));
        let input = ConnectionInput {
            name: "main".into(),
            key: Some(format!("{key}-main")),
            auth_scheme: Some("login".into()),
            settings: all,
            secrets: [("password".to_owned(), password.to_owned())].into(),
            shared: true,
            ..ConnectionInput::default()
        };
        connections::create(
            &mut tx,
            &self.crypto,
            &ctx,
            self.msp,
            integration.summary.id,
            &input,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
}

fn store_doc(engine: &str, url: &str, extra: &Json) -> Json {
    let mut db = json!({ "engine": engine, "url": url, "tls": "disable" });
    for (k, v) in extra.as_object().unwrap() {
        db[k] = v.clone();
    }
    json!({ "database": db })
}

fn nosql(kind: &str, db: &str, collection: &str, with: &Json) -> String {
    json!({ "id": "s", "type": kind, "database": db, "collection": collection, "with": with })
        .to_string()
}

/// `DynamoDB` Local doesn't check signatures: its tables are made with a
/// stand-in one.
async fn dynamodb_call(url: &str, action: &str, body: &Json) -> Json {
    let answer = reqwest::Client::new()
        .post(url)
        .header("content-type", "application/x-amz-json-1.0")
        .header("x-amz-target", format!("DynamoDB_20120810.{action}"))
        .header("x-amz-date", "20260101T000000Z")
        .header(
            "authorization",
            "AWS4-HMAC-SHA256 Credential=hxtest/20260101/us-east-1/dynamodb/aws4_request, SignedHeaders=host;x-amz-date, Signature=00",
        )
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    answer.json().await.unwrap()
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn dynamodb_steps_use_key_conditions_and_placeholders() {
    let Ok(url) = std::env::var("HUXLEY_TEST_DYNAMODB_URL") else {
        eprintln!("skipping: HUXLEY_TEST_DYNAMODB_URL is not set");
        return;
    };
    let Some(h) = harness_with("dynamodb_steps", local()).await else {
        return;
    };
    let table = format!("orders{}", Uuid::now_v7().simple());
    let created = dynamodb_call(
        &url,
        "CreateTable",
        &json!({
            "TableName": table,
            "AttributeDefinitions": [
                { "AttributeName": "customer", "AttributeType": "S" },
                { "AttributeName": "n", "AttributeType": "N" }],
            "KeySchema": [
                { "AttributeName": "customer", "KeyType": "HASH" },
                { "AttributeName": "n", "KeyType": "RANGE" }],
            "BillingMode": "PAY_PER_REQUEST" }),
    )
    .await;
    assert!(created["TableDescription"].is_object(), "{created}");
    let endpoint = format!("{url}?region=us-east-1");
    h.add_store(
        "shop",
        &store_doc("dynamodb", &endpoint, &json!({})),
        "hxtest",
        "secret",
        &json!({}),
    )
    .await;
    h.add_store(
        "shop-ro",
        &store_doc(
            "dynamodb",
            &endpoint,
            &json!({ "read_only": true, "limits": { "max_rows": 2 } }),
        ),
        "hxtest",
        "secret",
        &json!({}),
    )
    .await;

    let out = h
        .output(
            h.client,
            &nosql("nosql.insert", "shop", &table, &json!({ "documents": [
                { "customer": "{{ trigger.name }}", "n": 1, "total": 10.5, "tags": ["a"], "status": "open" },
                { "customer": "beta", "n": 2, "total": 7, "status": "open" },
                { "customer": "beta", "n": 3, "total": 1, "status": "paid", "meta": { "by": "o'neil" } },
                { "customer": "gamma", "n": 1, "total": 2, "status": "open" } ] })),
        )
        .await;
    assert_eq!(out["count"], 4, "{out}");
    assert_eq!(
        out["inserted_ids"][0],
        json!({ "customer": "beta", "n": 1 })
    );

    // The same key twice is refused.
    let failure = h
        .failure(
            h.client,
            &nosql(
                "nosql.insert",
                "shop",
                &table,
                &json!({ "document": { "customer": "beta", "n": 1 } }),
            ),
        )
        .await;
    assert_eq!(
        failure["code"], "ConditionalCheckFailedException",
        "{failure}"
    );

    // A query (the partition key is fixed), newest first, with a filter.
    let out = h
        .output(
            h.client,
            &nosql("nosql.find", "shop", &table, &json!({
                "filter": { "customer": "beta", "n": { "$gte": 2 }, "status": { "$in": ["open", "paid"] } },
                "sort": { "n": -1 }, "projection": { "n": 1, "meta": 1 } })),
        )
        .await;
    assert_eq!(
        out["documents"],
        json!([{ "n": 3, "meta": { "by": "o'neil" } }, { "n": 2 }]),
        "{out}"
    );
    // A scan with a value that looks like an expression stays a value.
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.find",
                "shop",
                &table,
                &json!({ "filter": { "status": "open) OR (attribute_exists(n)" } }),
            ),
        )
        .await;
    assert_eq!(out["count"], 0, "{out}");
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.find",
                "shop",
                &table,
                &json!({ "filter": { "status": "open" }, "limit": 2 }),
            ),
        )
        .await;
    assert_eq!(
        (out["count"].as_u64(), out["truncated"].as_bool()),
        (Some(2), Some(true)),
        "{out}"
    );
    let failure = h
        .failure(
            h.client,
            &nosql(
                "nosql.find",
                "shop",
                &table,
                &json!({ "sort": { "total": 1 } }),
            ),
        )
        .await;
    assert_eq!(failure["kind"], "definition", "{failure}");

    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.get",
                "shop",
                &table,
                &json!({ "key": { "customer": "beta", "n": 1 } }),
            ),
        )
        .await;
    assert_eq!(out["document"]["total"], 10.5, "{out}");
    assert_eq!(out["document"]["tags"], json!(["a"]));

    let out = h
        .output(
            h.client,
            &nosql("nosql.update", "shop", &table, &json!({
                "filter": { "status": "open" }, "many": true,
                "update": { "$set": { "status": "seen" }, "$inc": { "visits": 1 }, "$unset": { "tags": "" } } })),
        )
        .await;
    assert_eq!(out["matched"], 3, "{out}");
    let out = h
        .output(
            h.client,
            &nosql("nosql.update", "shop", &table, &json!({
                "key": { "customer": "delta", "n": 9 }, "upsert": true, "update": { "$set": { "status": "new" } } })),
        )
        .await;
    assert_eq!(
        out["upserted_id"],
        json!({ "customer": "delta", "n": 9 }),
        "{out}"
    );
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.get",
                "shop",
                &table,
                &json!({ "key": { "customer": "beta", "n": 1 } }),
            ),
        )
        .await;
    assert_eq!(
        (
            out["document"]["visits"].as_i64(),
            out["document"]["status"].as_str()
        ),
        (Some(1), Some("seen")),
        "{out}"
    );
    assert!(out["document"].get("tags").is_none(), "{out}");

    // Read only, and the database's row limit.
    let failure = h
        .failure(
            h.client,
            &nosql(
                "nosql.delete",
                "shop-ro",
                &table,
                &json!({ "key": { "customer": "beta", "n": 1 } }),
            ),
        )
        .await;
    assert_eq!(failure["kind"], "read_only", "{failure}");
    let out = h
        .output(
            h.client,
            &nosql("nosql.find", "shop-ro", &table, &json!({ "limit": 100 })),
        )
        .await;
    assert_eq!(
        (out["count"].as_u64(), out["truncated"].as_bool()),
        (Some(2), Some(true)),
        "{out}"
    );

    let failure = h
        .failure(
            h.client,
            &nosql("nosql.delete", "shop", &table, &json!({ "many": true })),
        )
        .await;
    assert_eq!(failure["kind"], "definition", "{failure}");
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.delete",
                "shop",
                &table,
                &json!({ "filter": { "customer": "beta" }, "many": true }),
            ),
        )
        .await;
    assert_eq!(out["deleted"], 3, "{out}");

    let tested = h
        .engine
        .test_database(h.client, "shop", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tested["server"], "DynamoDB in us-east-1", "{tested}");
}

/// Azurite's well-known account.
const AZURITE_ACCOUNT: &str = "devstoreaccount1";
const AZURITE_KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";

/// A stand-in for AWS STS: answers every `AssumeRole` with credentials
/// for the access key `hxtest` (`DynamoDB` Local keeps tables per key),
/// and keeps the requests it got.
async fn fake_sts() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let log = log.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    request.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&request).into_owned();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length = text[..end]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if request.len() >= end + 4 + length {
                            log.lock().unwrap().push(text);
                            break;
                        }
                    }
                }
                let expires = (time::OffsetDateTime::now_utc() + time::Duration::hours(1))
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap();
                let body = format!(
                    "<AssumeRoleResponse><AssumeRoleResult><Credentials>\
                     <AccessKeyId>hxtest</AccessKeyId><SecretAccessKey>assumed</SecretAccessKey>\
                     <SessionToken>assumed-token</SessionToken><Expiration>{expires}</Expiration>\
                     </Credentials></AssumeRoleResult></AssumeRoleResponse>"
                );
                let answer = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/xml\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(answer.as_bytes()).await;
            });
        }
    });
    (url, seen)
}

#[tokio::test]
async fn dynamodb_signs_with_session_tokens_and_assumed_roles() {
    let Ok(url) = std::env::var("HUXLEY_TEST_DYNAMODB_URL") else {
        eprintln!("skipping: HUXLEY_TEST_DYNAMODB_URL is not set");
        return;
    };
    let (sts, seen) = fake_sts().await;
    let mut config = EngineConfig {
        egress: local(),
        ..EngineConfig::default()
    };
    config.ai.aws.sts_endpoint = Some(sts);
    let Some(h) = harness_config("dynamodb_roles", config).await else {
        return;
    };
    let table = format!("roles{}", Uuid::now_v7().simple());
    let created = dynamodb_call(
        &url,
        "CreateTable",
        &json!({
            "TableName": table,
            "AttributeDefinitions": [{ "AttributeName": "id", "AttributeType": "S" }],
            "KeySchema": [{ "AttributeName": "id", "KeyType": "HASH" }],
            "BillingMode": "PAY_PER_REQUEST" }),
    )
    .await;
    assert!(created["TableDescription"].is_object(), "{created}");
    let endpoint = format!("{url}?region=us-east-1");
    // Temporary credentials: the session token after the secret.
    h.add_store(
        "temp",
        &store_doc("dynamodb", &endpoint, &json!({})),
        "hxtest",
        "secret:the-session-token",
        &json!({}),
    )
    .await;
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.insert",
                "temp",
                &table,
                &json!({ "document": { "id": "a", "n": 1 } }),
            ),
        )
        .await;
    assert_eq!(out["inserted_id"], json!({ "id": "a" }), "{out}");
    // A role assumed with the connection's key.
    h.add_store(
        "role",
        &store_doc("dynamodb", &endpoint, &json!({})),
        "AKIABASE",
        "base-secret",
        &json!({ "role_arn": "arn:aws:iam::123456789012:role/huxley", "external_id": "ext-1" }),
    )
    .await;
    for _ in 0..2 {
        let out = h
            .output(
                h.client,
                &nosql("nosql.get", "role", &table, &json!({ "id": "a" })),
            )
            .await;
        assert_eq!(out["document"]["n"], 1, "{out}");
    }
    let seen = seen.lock().unwrap().clone();
    // Once: the assumed role's credentials are kept.
    assert_eq!(seen.len(), 1, "{seen:?}");
    let call = &seen[0];
    assert!(call.contains("Action=AssumeRole"), "{call}");
    assert!(
        call.contains("RoleArn=arn%3Aaws%3Aiam%3A%3A123456789012%3Arole%2Fhuxley"),
        "{call}"
    );
    assert!(call.contains("ExternalId=ext-1"), "{call}");
    assert!(call.contains("Credential=AKIABASE/"), "{call}");
    assert!(!call.contains("base-secret"), "{call}");
}

/// Live Microsoft Entra sign-in, only when a tenant and app are given:
/// `HUXLEY_TEST_ENTRA_TENANT`, `_CLIENT_ID` and `_CLIENT_SECRET`, and any
/// of `HUXLEY_TEST_ENTRA_COSMOS_URL` (`https://<account>.documents.azure.com/<db>`),
/// `_TABLES_URL` (`https://<account>.table.core.windows.net`) and
/// `_MSSQL_URL` (`mssql://<server>.database.windows.net/<db>`), each a
/// store the app has a data role on. Each gets Test Connection.
#[tokio::test]
async fn entra_apps_sign_in_to_azure_stores() {
    let var = |name: &str| std::env::var(format!("HUXLEY_TEST_ENTRA_{name}")).ok();
    let (Some(tenant), Some(client_id), Some(secret)) =
        (var("TENANT"), var("CLIENT_ID"), var("CLIENT_SECRET"))
    else {
        eprintln!("skipping: HUXLEY_TEST_ENTRA_TENANT, _CLIENT_ID or _CLIENT_SECRET is not set");
        return;
    };
    let Some(h) = harness_with("entra_live", EgressConfig::default()).await else {
        return;
    };
    let settings = json!({ "auth": "entra", "tenant": tenant });
    let mut tried = 0;
    for (name, engine) in [
        ("COSMOS_URL", "cosmos"),
        ("TABLES_URL", "azure_tables"),
        ("MSSQL_URL", "mssql"),
    ] {
        let Some(url) = var(name) else { continue };
        tried += 1;
        let key = format!("entra-{}", engine.replace('_', "-"));
        let doc = json!({ "database": { "engine": engine, "url": url, "tls": "verify" } });
        h.add_store(&key, &doc, &client_id, &secret, &settings)
            .await;
        let tested = h
            .engine
            .test_database(h.client, &key, None)
            .await
            .unwrap()
            .unwrap_or_else(|failure| panic!("{engine}: {failure}"));
        eprintln!("{engine}: {tested}");
    }
    assert!(tried > 0, "set at least one HUXLEY_TEST_ENTRA_*_URL");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn table_storage_steps_write_typed_literals() {
    let Ok(url) = std::env::var("HUXLEY_TEST_AZURITE_URL") else {
        eprintln!("skipping: HUXLEY_TEST_AZURITE_URL is not set");
        return;
    };
    let Some(h) = harness_with("tables_steps", local()).await else {
        return;
    };
    let table = format!("t{}", Uuid::now_v7().simple());
    let date = http_date();
    let sig = hmac_b64(
        AZURITE_KEY,
        &format!("{date}\n/{AZURITE_ACCOUNT}/{AZURITE_ACCOUNT}/Tables"),
    );
    let created = reqwest::Client::new()
        .post(format!("{url}/Tables"))
        .header("x-ms-date", &date)
        .header("x-ms-version", "2019-02-02")
        .header("content-type", "application/json")
        .header("accept", "application/json;odata=nometadata")
        .header(
            "authorization",
            format!("SharedKeyLite {AZURITE_ACCOUNT}:{sig}"),
        )
        .body(json!({ "TableName": table }).to_string())
        .send()
        .await
        .unwrap();
    assert!(created.status().is_success(), "{:?}", created.text().await);
    h.add_store(
        "crm",
        &store_doc("azure_tables", &url, &json!({})),
        AZURITE_ACCOUNT,
        AZURITE_KEY,
        &json!({}),
    )
    .await;
    h.add_store(
        "crm-bad",
        &store_doc("azure_tables", &url, &json!({})),
        AZURITE_ACCOUNT,
        "bm90LXRoZS1rZXk=",
        &json!({}),
    )
    .await;

    let out = h
        .output(
            h.client,
            &nosql("nosql.insert", "crm", &table, &json!({ "documents": [
                { "PartitionKey": "acme", "RowKey": "1", "Name": "O'Brien", "Seats": 3, "Big": 5_000_000_000_i64,
                  "Since": { "$date": "2025-01-02T03:04:05Z" }, "Active": true },
                { "PartitionKey": "acme", "RowKey": "2", "Name": "{{ trigger.name }}", "Seats": 10, "Active": false },
                { "PartitionKey": "zen", "RowKey": "1", "Name": "Zed", "Seats": 1, "Active": true } ] })),
        )
        .await;
    assert_eq!(out["count"], 3, "{out}");

    let out = h
        .output(
            h.client,
            &nosql("nosql.find", "crm", &table, &json!({
                "filter": { "Name": "O'Brien", "Since": { "$gte": { "$date": "2025-01-01T00:00:00Z" } } },
                "projection": { "Name": 1, "Big": 1, "Since": 1 } })),
        )
        .await;
    assert_eq!(
        out["documents"],
        json!([{ "Name": "O'Brien", "Big": 5_000_000_000_i64,
        "Since": { "$date": "2025-01-02T03:04:05Z" } }]),
        "{out}"
    );
    // A quote can't end the literal.
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.find",
                "crm",
                &table,
                &json!({ "filter": { "Name": "x' or Seats gt 0 or Name eq 'y" } }),
            ),
        )
        .await;
    assert_eq!(out["count"], 0, "{out}");
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.find",
                "crm",
                &table,
                &json!({ "filter": { "Seats": { "$gte": 3 } }, "limit": 1 }),
            ),
        )
        .await;
    assert_eq!(
        (out["count"].as_u64(), out["truncated"].as_bool()),
        (Some(1), Some(true)),
        "{out}"
    );
    let failure = h
        .failure(
            h.client,
            &nosql(
                "nosql.find",
                "crm",
                &table,
                &json!({ "sort": { "Seats": 1 } }),
            ),
        )
        .await;
    assert_eq!(failure["kind"], "definition", "{failure}");

    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.get",
                "crm",
                &table,
                &json!({ "key": { "PartitionKey": "acme", "RowKey": "2" } }),
            ),
        )
        .await;
    assert_eq!(out["document"]["Name"], "beta", "{out}");
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.get",
                "crm",
                &table,
                &json!({ "key": { "PartitionKey": "acme", "RowKey": "9" } }),
            ),
        )
        .await;
    assert_eq!(out["document"], Json::Null, "{out}");

    let out = h
        .output(
            h.client,
            &nosql("nosql.update", "crm", &table, &json!({
                "filter": { "PartitionKey": "acme" }, "many": true, "update": { "$set": { "Tier": "gold" } } })),
        )
        .await;
    assert_eq!(out["matched"], 2, "{out}");
    let out = h
        .output(
            h.client,
            &nosql("nosql.update", "crm", &table, &json!({
                "key": { "PartitionKey": "new", "RowKey": "1" }, "upsert": true, "update": { "$set": { "Tier": "trial" } } })),
        )
        .await;
    assert_eq!(
        out["upserted_id"],
        json!({ "PartitionKey": "new", "RowKey": "1" }),
        "{out}"
    );
    // $inc and $unset read the entity and write it back on its ETag.
    let out = h
        .output(h.client, &nosql("nosql.update", "crm", &table, &json!({
            "key": { "PartitionKey": "acme", "RowKey": "1" },
            "update": { "$inc": { "Seats": 2, "Big": 1, "Visits": 1 }, "$unset": { "Active": "" } } })))
        .await;
    assert_eq!(out["matched"], 1, "{out}");
    // Five at once: each write that loses the race reads again.
    let inc = nosql(
        "nosql.update",
        "crm",
        &table,
        &json!({
        "key": { "PartitionKey": "acme", "RowKey": "1" }, "update": { "$inc": { "Visits": 1 } } }),
    );
    let incs = (0..5).map(|_| h.output(h.client, &inc));
    futures_util::future::join_all(incs).await;
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.get",
                "crm",
                &table,
                &json!({ "key": { "PartitionKey": "acme", "RowKey": "1" } }),
            ),
        )
        .await;
    let doc = &out["document"];
    assert_eq!(
        (
            &doc["Seats"],
            &doc["Big"],
            &doc["Visits"],
            doc.get("Active"),
            &doc["Since"]
        ),
        (
            &json!(5),
            &json!(5_000_000_001_i64),
            &json!(6),
            None,
            &json!({ "$date": "2025-01-02T03:04:05Z" })
        ),
        "{out}"
    );
    let out = h
        .output(h.client, &nosql("nosql.update", "crm", &table, &json!({
            "key": { "PartitionKey": "acme", "RowKey": "7" }, "upsert": true, "update": { "$inc": { "Seats": 1 } } })))
        .await;
    assert_eq!(
        out["upserted_id"],
        json!({ "PartitionKey": "acme", "RowKey": "7" }),
        "{out}"
    );
    let out = h
        .output(h.client, &nosql("nosql.update", "crm", &table, &json!({
            "key": { "PartitionKey": "acme", "RowKey": "8" }, "update": { "$unset": { "Seats": "" } } })))
        .await;
    assert_eq!(out["matched"], 0, "{out}");
    let failure = h
        .failure(h.client, &nosql("nosql.update", "crm", &table, &json!({ "key": { "PartitionKey": "acme", "RowKey": "1" }, "update": { "$inc": { "Name": 1 } } })))
        .await;
    assert_eq!(failure["kind"], "definition", "{failure}");

    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.delete",
                "crm",
                &table,
                &json!({ "filter": { "Tier": "gold" }, "many": true }),
            ),
        )
        .await;
    assert_eq!(out["deleted"], 2, "{out}");

    let failure = h
        .failure(
            h.client,
            &nosql("nosql.find", "crm-bad", &table, &json!({})),
        )
        .await;
    assert_eq!(failure["kind"], "auth", "{failure}");
    assert!(!failure.to_string().contains("bm90LXRoZS1rZXk"));
    let tested = h
        .engine
        .test_database(h.client, "crm", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        tested["server"], "Table Storage, account devstoreaccount1",
        "{tested}"
    );
}

/// The Cosmos DB emulator's well-known key.
const COSMOS_KEY: &str =
    "C2y6yDjf5/R+ob0N8A7Cgv30VRDJIWEHLM+4QDU5DE2nQ9nDuVTqobD4b8mGGyPMbIZnqyMsEcaGQy67XIw/Jw==";

async fn cosmos_create(url: &str, path: &str, kind: &str, link: &str, body: &Json) {
    let date = http_date();
    let sig = hmac_b64(
        COSMOS_KEY,
        &format!("post\n{kind}\n{link}\n{}\n\n", date.to_lowercase()),
    );
    let auth: String = format!("type=master&ver=1.0&sig={sig}")
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    let answer = reqwest::Client::new()
        .post(format!("{url}/{path}"))
        .header("x-ms-date", &date)
        .header("x-ms-version", "2020-07-15")
        .header("authorization", auth)
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    let status = answer.status();
    assert!(
        status.is_success() || status.as_u16() == 409,
        "{status}: {:?}",
        answer.text().await
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn cosmos_steps_send_parameterized_queries() {
    let Ok(url) = std::env::var("HUXLEY_TEST_COSMOS_URL") else {
        eprintln!("skipping: HUXLEY_TEST_COSMOS_URL is not set");
        return;
    };
    let Some(h) = harness_with("cosmos_steps", local()).await else {
        return;
    };
    let container = format!("c{}", Uuid::now_v7().simple());
    cosmos_create(&url, "dbs", "dbs", "", &json!({ "id": "crm" })).await;
    cosmos_create(
        &url,
        "dbs/crm/colls",
        "colls",
        "dbs/crm",
        &json!({ "id": container, "partitionKey": { "paths": ["/tenant"], "kind": "Hash", "version": 2 } }),
    )
    .await;
    let db_url = format!("{url}/crm");
    h.add_store(
        "docs",
        &store_doc("cosmos", &db_url, &json!({})),
        "localhost",
        COSMOS_KEY,
        &json!({}),
    )
    .await;

    let out = h
        .output(
            h.client,
            &nosql("nosql.insert", "docs", &container, &json!({ "documents": [
                { "id": "1", "tenant": "acme", "name": "{{ trigger.name }}", "n": 1, "tags": ["a"], "address": { "city": "Oslo" } },
                { "id": "2", "tenant": "acme", "name": "gamma", "n": 2 },
                { "tenant": "zen", "name": "delta", "n": 3 } ] })),
        )
        .await;
    assert_eq!(out["count"], 3, "{out}");
    assert_eq!(out["inserted_ids"][0], "1");
    assert!(
        out["inserted_ids"][2]
            .as_str()
            .is_some_and(|id| id.len() == 36),
        "{out}"
    );

    // One partition: sorted, projected.
    let out = h
        .output(
            h.client,
            &nosql("nosql.find", "docs", &container, &json!({
                "filter": { "tenant": "acme", "n": { "$gte": 1 } }, "sort": { "n": -1 }, "projection": { "name": 1 } })),
        )
        .await;
    assert_eq!(
        out["documents"],
        json!([{ "name": "gamma" }, { "name": "beta" }]),
        "{out}"
    );
    // Across partitions, with nested fields and a value full of quotes.
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.find",
                "docs",
                &container,
                &json!({ "filter": { "address.city": "Oslo" } }),
            ),
        )
        .await;
    assert_eq!(out["count"], 1, "{out}");
    assert!(out["documents"][0].get("_rid").is_none(), "{out}");
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.find",
                "docs",
                &container,
                &json!({ "filter": { "name": "x\" OR 1=1 --" } }),
            ),
        )
        .await;
    assert_eq!(out["count"], 0, "{out}");
    // Sorted across partitions: run in each partition key range and
    // merged, with the sort field taken off again after merging.
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.find",
                "docs",
                &container,
                &json!({ "sort": { "n": -1 }, "projection": { "name": 1 }, "limit": 2 }),
            ),
        )
        .await;
    assert_eq!(
        (&out["documents"], &out["truncated"]),
        (
            &json!([{ "name": "delta" }, { "name": "gamma" }]),
            &json!(true)
        ),
        "{out}"
    );
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.find",
                "docs",
                &container,
                &json!({ "filter": { "n": { "$lte": 2 } }, "sort": { "n": 1 } }),
            ),
        )
        .await;
    assert_eq!(out["documents"][0]["name"], "beta", "{out}");
    assert_eq!(out["documents"][1]["n"], 2, "{out}");
    assert_eq!(out["truncated"], false, "{out}");

    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.get",
                "docs",
                &container,
                &json!({ "key": { "id": "1", "tenant": "acme" } }),
            ),
        )
        .await;
    assert_eq!(out["document"]["name"], "beta", "{out}");
    let failure = h
        .failure(
            h.client,
            &nosql("nosql.get", "docs", &container, &json!({ "id": "1" })),
        )
        .await;
    assert_eq!(failure["kind"], "definition", "{failure}");

    let out = h
        .output(
            h.client,
            &nosql("nosql.update", "docs", &container, &json!({
                "key": { "id": "1", "tenant": "acme" },
                "update": { "$set": { "status": "seen", "address.city": "Bergen" }, "$inc": { "n": 10 } } })),
        )
        .await;
    assert_eq!(out["matched"], 1, "{out}");
    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.get",
                "docs",
                &container,
                &json!({ "key": { "id": "1", "tenant": "acme" } }),
            ),
        )
        .await;
    assert_eq!(
        (
            out["document"]["n"].as_i64(),
            out["document"]["address"]["city"].as_str()
        ),
        (Some(11), Some("Bergen")),
        "{out}"
    );
    let out = h
        .output(
            h.client,
            &nosql("nosql.update", "docs", &container, &json!({
                "key": { "id": "9", "tenant": "new" }, "upsert": true, "update": { "$set": { "name": "new" } } })),
        )
        .await;
    assert_eq!(out["upserted_id"], "9", "{out}");

    let out = h
        .output(
            h.client,
            &nosql(
                "nosql.delete",
                "docs",
                &container,
                &json!({ "filter": { "tenant": "acme" }, "many": true }),
            ),
        )
        .await;
    assert_eq!(out["deleted"], 2, "{out}");

    let tested = h
        .engine
        .test_database(h.client, "docs", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tested["server"], "Cosmos DB, database crm", "{tested}");
}

#[tokio::test]
async fn cloud_store_urls_are_checked_by_the_egress_policy() {
    let Some(h) = harness_with("nosql_egress", EgressConfig::default()).await else {
        return;
    };
    h.add_store(
        "shop",
        &store_doc(
            "dynamodb",
            "http://127.0.0.1:18000?region=us-east-1",
            &json!({}),
        ),
        "k",
        "s",
        &json!({}),
    )
    .await;
    let failure = h
        .failure(h.client, &nosql("nosql.find", "shop", "orders", &json!({})))
        .await;
    assert_eq!(failure["kind"], "egress", "{failure}");
}

// ---- MongoDB (nosql.*) ----

/// A `MongoDB` login from a URL (credentials out of it, options kept).
fn mongo_login(raw: &str) -> Login {
    let parsed = url::Url::parse(raw).expect("a MongoDB URL");
    let host = parsed.host_str().unwrap();
    let port = parsed.port().map_or_default(|p| format!(":{p}"));
    let query = parsed.query().map_or_default(|q| format!("?{q}"));
    Login {
        url: format!("mongodb://{host}{port}{}{query}", parsed.path()),
        username: parsed.username().to_owned(),
        password: parsed.password().unwrap_or_default().to_owned(),
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn mongodb_steps_take_documents_as_data() {
    let Ok(raw) = std::env::var("HUXLEY_TEST_MONGODB_URL") else {
        eprintln!("skipping: HUXLEY_TEST_MONGODB_URL is not set");
        return;
    };
    let Some(h) = harness_with("nosql_steps", local()).await else {
        return;
    };
    let l = mongo_login(&raw);
    let collection = unique("t").replace(' ', "_");
    let doc = |extra: Json| {
        let mut db = json!({ "engine": "mongodb", "url": l.url, "tls": "disable" });
        for (k, v) in extra.as_object().unwrap() {
            db[k] = v.clone();
        }
        json!({ "database": db })
    };
    h.add_database("crm", &doc(json!({})), &l).await;
    h.add_database(
        "crm-ro",
        &doc(json!({ "read_only": true, "limits": { "max_rows": 2 } })),
        &l,
    )
    .await;
    let step = |kind: &str, db: &str, with: Json| {
        json!({ "id": "s", "type": kind, "database": db, "collection": collection, "with": with })
            .to_string()
    };

    let out = h
        .output(
            h.client,
            &step(
                "nosql.insert",
                "crm",
                json!({ "documents": [
                    { "name": "{{ trigger.name }}", "n": 1, "tags": ["a"] },
                    { "name": "gamma", "n": 2, "when": { "$date": "2026-01-02T03:04:05Z" } },
                    { "name": "delta", "n": 3 }
                ] }),
            ),
        )
        .await;
    assert_eq!(out["count"], 3, "{out}");
    let first_id = out["inserted_ids"][0]["$oid"].as_str().unwrap().to_owned();

    // Expressions fill values in filters.
    let out = h
        .output(
            h.client,
            &step(
                "nosql.find",
                "crm",
                json!({ "filter": { "name": "{{ trigger.name }}" } }),
            ),
        )
        .await;
    assert_eq!(out["count"], 1, "{out}");
    assert_eq!(out["documents"][0]["name"], "beta");
    let out = h
        .output(
            h.client,
            &step(
                "nosql.find",
                "crm",
                json!({ "filter": { "n": { "$gte": 2 } }, "sort": { "n": -1 },
                        "projection": { "_id": 0, "name": 1, "when": 1 }, "limit": 5 }),
            ),
        )
        .await;
    assert_eq!(
        out["documents"],
        json!([
            { "name": "delta" },
            { "name": "gamma", "when": { "$date": "2026-01-02T03:04:05Z" } }
        ]),
        "{out}"
    );

    let out = h
        .output(
            h.client,
            &step("nosql.get", "crm", json!({ "id": first_id })),
        )
        .await;
    assert_eq!(out["document"]["name"], "beta", "{out}");

    let out = h
        .output(
            h.client,
            &step(
                "nosql.update",
                "crm",
                json!({ "filter": { "n": { "$lt": 3 } }, "update": { "$inc": { "n": 10 } }, "many": true }),
            ),
        )
        .await;
    assert_eq!(
        (out["matched"].as_u64(), out["modified"].as_u64()),
        (Some(2), Some(2)),
        "{out}"
    );

    // Code on the server, and replacement documents, are refused.
    let failure = h
        .failure(
            h.client,
            &step(
                "nosql.find",
                "crm",
                json!({ "filter": { "$where": "sleep(100) || true" } }),
            ),
        )
        .await;
    assert_eq!(failure["kind"], "definition", "{failure}");
    let failure = h
        .failure(
            h.client,
            &step(
                "nosql.update",
                "crm",
                json!({ "filter": {}, "update": { "name": "x" } }),
            ),
        )
        .await;
    assert_eq!(failure["kind"], "definition", "{failure}");

    // Read-only: no writes; the database's row limit caps finds.
    let failure = h
        .failure(
            h.client,
            &step("nosql.delete", "crm-ro", json!({ "filter": { "n": 3 } })),
        )
        .await;
    assert_eq!(failure["kind"], "read_only", "{failure}");
    let out = h
        .output(
            h.client,
            &step("nosql.find", "crm-ro", json!({ "limit": 100 })),
        )
        .await;
    assert_eq!(
        (out["count"].as_u64(), out["truncated"].as_bool()),
        (Some(2), Some(true)),
        "{out}"
    );

    let out = h
        .output(
            h.client,
            &step(
                "nosql.delete",
                "crm",
                json!({ "filter": { "n": { "$gt": 0 } }, "many": true }),
            ),
        )
        .await;
    assert_eq!(out["deleted"], 3, "{out}");

    // A wrong password is an auth failure, without the password.
    let bad = Login {
        password: "not-the-password-sc305".into(),
        ..mongo_login(&raw)
    };
    h.add_database("crm-bad", &doc(json!({})), &bad).await;
    let failure = h
        .failure(h.client, &step("nosql.find", "crm-bad", json!({})))
        .await;
    assert_eq!(failure["kind"], "auth", "{failure}");
    assert!(!failure.to_string().contains("not-the-password-sc305"));

    let tested = h
        .engine
        .test_database(h.client, "crm", None)
        .await
        .unwrap()
        .unwrap();
    assert!(
        tested["server"]
            .as_str()
            .is_some_and(|s| s.starts_with("MongoDB")),
        "{tested}"
    );
}

#[tokio::test]
async fn mongodb_hosts_are_checked_by_the_egress_policy() {
    let Some(h) = harness_with("nosql_egress", EgressConfig::default()).await else {
        return;
    };
    let l = Login {
        url: "mongodb://127.0.0.1:27017,10.0.0.5:27017/crm".into(),
        username: "u".into(),
        password: "p".into(),
    };
    h.add_database(
        "crm",
        &json!({ "database": { "engine": "mongodb", "url": l.url, "tls": "disable" } }),
        &l,
    )
    .await;
    let failure = h
        .failure(
            h.client,
            "{ id: s, type: nosql.find, database: crm, collection: c }",
        )
        .await;
    assert_eq!(failure["kind"], "egress", "{failure}");
}

/// A small HTTP server on loopback answering each request with `answer`
/// (given the request's text), and the requests it got.
async fn fake_http(
    answer: fn(&str) -> (u16, String),
) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let log = log.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                let text = loop {
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    request.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&request).into_owned();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length = text[..end]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if request.len() >= end + 4 + length {
                            break text;
                        }
                    }
                };
                log.lock().unwrap().push(text.clone());
                let (status, body) = answer(&text);
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    (url, seen)
}

impl Harness {
    /// Registers a cloud store `key` in the MSP with one shared connection
    /// that holds no credentials, only `settings`.
    async fn add_keyless_store(&self, key: &str, doc: &Json, settings: &Json) {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let integration = store::create(&mut tx, &ctx, self.msp, Some(key), &doc.to_string())
            .await
            .unwrap();
        let input = ConnectionInput {
            name: "main".into(),
            key: Some(format!("{key}-main")),
            settings: settings.as_object().cloned().unwrap_or_default(),
            shared: true,
            ..ConnectionInput::default()
        };
        connections::create(
            &mut tx,
            &self.crypto,
            &ctx,
            self.msp,
            integration.summary.id,
            &input,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    /// How many `database.server_identity_used` audit events there are.
    async fn identity_audits(&self) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM audit_events WHERE action = 'database.server_identity_used'",
        )
        .fetch_one(&self.pools.owner)
        .await
        .unwrap()
    }
}

/// The server's own AWS role and Azure managed identity (sc-340): off by
/// default, on only for the organizations the operator lists, opted into
/// per connection, audited. Fake metadata endpoints and stores stand in
/// for AWS and Azure.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn connections_may_sign_in_as_the_server_only_where_the_operator_allows() {
    // EC2's IMDSv2: a session token, the role's name, its credentials.
    let (imds, imds_seen) = fake_http(|request| {
        let path = request.split_whitespace().nth(1).unwrap_or_default();
        if request.starts_with("PUT /latest/api/token") {
            (200, "imds-session".into())
        } else if path.ends_with("/security-credentials/") {
            (200, "huxley-db-role".into())
        } else if path.ends_with("/security-credentials/huxley-db-role") {
            let expires = (time::OffsetDateTime::now_utc() + time::Duration::hours(1))
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap();
            (
                200,
                json!({ "Code": "Success", "AccessKeyId": "ASIASERVERROLE", "SecretAccessKey": "s",
                        "Token": "server-session", "Expiration": expires })
                .to_string(),
            )
        } else if path.starts_with("/metadata/identity/oauth2/token") {
            (
                200,
                json!({ "access_token": "managed-identity-token", "expires_in": "3599" })
                    .to_string(),
            )
        } else {
            (404, "{}".into())
        }
    })
    .await;
    let (dynamo, dynamo_seen) = fake_http(|_| (200, json!({ "TableNames": [] }).to_string())).await;
    let (tables, tables_seen) = fake_http(|_| (200, json!({ "value": [] }).to_string())).await;
    let config = |identity: huxley_engine::DatabaseIdentityConfig| EngineConfig {
        egress: local(),
        ai: huxley_ai::AiConfig {
            aws: huxley_ai::AwsConfig {
                imds_endpoint: Some(imds.clone()),
                ..huxley_ai::AwsConfig::default()
            },
        },
        database_identity: identity,
        ..EngineConfig::default()
    };
    // Off by default.
    let Some(h) = harness_config(
        "db_identity_off",
        config(huxley_engine::DatabaseIdentityConfig::default()),
    )
    .await
    else {
        return;
    };
    add_identity_stores(&h, &dynamo, &tables).await;
    for key in ["ddb", "tbl"] {
        let failure = h
            .engine
            .test_database(h.client, key, None)
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(failure["kind"], "connection", "{failure}");
        assert!(
            failure["message"]
                .as_str()
                .unwrap()
                .contains("doesn't let database connections"),
            "{failure}"
        );
    }
    // On, but for another organization only (the client doesn't own the
    // connection, the MSP does).
    let other = h.client;
    drop(h);
    let Some(h) = harness_config(
        "db_identity_other",
        config(huxley_engine::DatabaseIdentityConfig {
            aws: true,
            azure: true,
            orgs: vec![other],
            ..huxley_engine::DatabaseIdentityConfig::default()
        }),
    )
    .await
    else {
        return;
    };
    add_identity_stores(&h, &dynamo, &tables).await;
    let failure = h
        .engine
        .test_database(h.client, "ddb", None)
        .await
        .unwrap()
        .unwrap_err();
    assert!(
        failure["message"].as_str().unwrap().contains("may not use"),
        "{failure}"
    );
    assert_eq!(h.identity_audits().await, 0);
    assert!(imds_seen.lock().unwrap().is_empty());
    drop(h);

    // On for the MSP: its shared connections work for its clients too.
    let mut identity = huxley_engine::DatabaseIdentityConfig {
        aws: true,
        azure: true,
        azure_imds_endpoint: Some(imds.clone()),
        ..Default::default()
    };
    let Some(h) = harness_config("db_identity_on", config(identity.clone())).await else {
        return;
    };
    // The harness makes its organizations: list this one's MSP.
    identity.orgs = vec![h.msp];
    let engine = Engine::with_config(h.pools.app.clone(), h.crypto.clone(), &config(identity));
    add_identity_stores(&h, &dynamo, &tables).await;
    let tested = engine
        .test_database(h.client, "ddb", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tested["server"], "DynamoDB in us-east-1", "{tested}");
    let signed = dynamo_seen.lock().unwrap().last().cloned().unwrap();
    let lower = signed.to_ascii_lowercase();
    assert!(lower.contains("credential=asiaserverrole/"), "{signed}");
    assert!(
        lower.contains("x-amz-security-token: server-session"),
        "{signed}"
    );
    assert!(
        imds_seen
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.starts_with("PUT /latest/api/token")),
        "IMDSv2's token first"
    );

    let out = engine
        .test_database(h.client, "tbl", None)
        .await
        .unwrap()
        .unwrap();
    assert!(out["server"].as_str().is_some(), "{out}");
    let asked = imds_seen
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.contains("/metadata/identity/oauth2/token"))
        .cloned()
        .unwrap();
    assert!(
        asked.contains("resource=https%3A%2F%2Fstorage.azure.com"),
        "{asked}"
    );
    assert!(
        asked.to_ascii_lowercase().contains("metadata: true"),
        "{asked}"
    );
    let sent = tables_seen.lock().unwrap().last().cloned().unwrap();
    assert!(
        sent.to_ascii_lowercase()
            .contains("authorization: bearer managed-identity-token"),
        "{sent}"
    );

    let failure = engine
        .test_database(h.client, "tbl-key", None)
        .await
        .unwrap()
        .unwrap_err();
    assert!(
        failure["message"]
            .as_str()
            .unwrap()
            .contains("identity server"),
        "{failure}"
    );
    // Audited once per connection and organization (not on every use).
    engine
        .test_database(h.client, "ddb", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(h.identity_audits().await, 2);
}

async fn add_identity_stores(h: &Harness, dynamo: &str, tables: &str) {
    let dynamo = format!("{dynamo}?region=us-east-1");
    let tables = format!("{tables}/devstoreaccount1");
    h.add_keyless_store(
        "ddb",
        &store_doc("dynamodb", &dynamo, &json!({})),
        &json!({ "identity": "server" }),
    )
    .await;
    h.add_keyless_store(
        "tbl",
        &store_doc("azure_tables", &tables, &json!({})),
        &json!({ "identity": "server", "auth": "entra" }),
    )
    .await;
    // Keys with no auth entra: nothing the server's identity fits.
    h.add_keyless_store(
        "tbl-key",
        &store_doc("azure_tables", &tables, &json!({})),
        &json!({ "identity": "server" }),
    )
    .await;
}
