//! A world for tunnels through a Huxley Agent (ADR-151, ADR-162): a real
//! gateway with its tunnel broker, an enrolled agent (core and network
//! process) with `[tunnels]`, and an engine whose egress policy allows
//! public addresses only, so whatever it reaches on 127.0.0.1 can only
//! have gone through the agent. Shared by the database and GraphQL tunnel
//! tests.
#![allow(dead_code)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use huxley_agent::config::AgentConfig;
use huxley_agent::core::{self, Core};
use huxley_agent::net::{self, Timing};
use huxley_agent_crypto::{SignatureSuite, SigningKey};
use huxley_agent_gateway::registry::{self, NewToken};
use huxley_agent_gateway::{dispatch, policy, service, tls, tunnels};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig};
use sqlx::Executor as _;
use sqlx::postgres::PgPoolOptions;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub struct World {
    pub _db: IsolatedDb,
    pub pools: TestPools,
    pub engine: Engine,
    pub crypto: Crypto,
    pub provider: Uuid,
    pub client: Uuid,
    pub other_client: Uuid,
    pub device: Uuid,
    /// The agent's state folder (its local log is there).
    pub agent_state: std::path::PathBuf,
    pub stop: CancellationToken,
    pub net_stop: CancellationToken,
}

pub fn gateway_pool(url: &str) -> sqlx::PgPool {
    PgPoolOptions::new()
        .max_connections(6)
        .after_connect(|conn, _| {
            Box::pin(async move {
                conn.execute("SET ROLE huxley_agent_gateway").await?;
                Ok(())
            })
        })
        .connect_lazy(url)
        .unwrap()
}

pub fn config(
    dir: &Path,
    gateway: &str,
    ca: &str,
    token: &str,
    root: &str,
    allow: &[String],
) -> AgentConfig {
    let allow: Vec<String> = allow.iter().map(|a| format!("\"{a}\"")).collect();
    AgentConfig::parse(&format!(
        "gateway = \"{gateway}\"\nserver_name = \"localhost\"\nenrollment_token = \"{token}\"\n\
         root_key = \"{root}\"\nstate_dir = \"{}\"\nsocket = \"{}\"\nca_pem = \"\"\"\n{ca}\"\"\"\n\
         [tunnels]\nmax_tunnels = 32\nallow = [{}]\n",
        dir.join("state").display(),
        dir.join("run/core.sock").display(),
        allow.join(", "),
    ))
    .unwrap()
}

pub fn fast() -> Timing {
    Timing {
        poll: Duration::from_millis(150),
        heartbeat: Duration::from_millis(150),
        renew_before: Duration::ZERO,
        backoff_min: Duration::from_millis(100),
        backoff_max: Duration::from_millis(500),
        inventory_check: Duration::from_secs(3600),
        inventory_resend: Duration::from_secs(3600),
        policy_check: Duration::from_millis(150),
        update_check: Duration::from_secs(3600),
    }
}

pub fn facts() -> core::FactSource {
    let id = Uuid::now_v7().to_string();
    Box::new(move || huxley_agent::facts::Facts {
        hostname: format!("db-gw-{}", &id[24..]),
        os: "linux".into(),
        os_version: "Test Linux".into(),
        arch: "x86_64".into(),
        serial: String::new(),
        hardware: [("machine_id".to_owned(), id.clone())].into(),
    })
}

pub fn inventory() -> core::InventorySource {
    use huxley_agent_proto::inventory::{Hardware, Inventory, Os};
    let serial = Uuid::now_v7().to_string();
    Box::new(move |hostname| Inventory {
        version: 1,
        role: "server".into(),
        hostname: hostname.to_owned(),
        os: Os {
            family: "linux".into(),
            name: "Test Linux 1.0".into(),
            arch: "x86_64".into(),
            ..Os::default()
        },
        hardware: Hardware {
            serial: Some(serial.clone()),
            ..Hardware::default()
        },
        ..Inventory::default()
    })
}

pub async fn wait_for<F, Fut, T>(what: &str, mut check: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    for _ in 0..300 {
        if let Some(v) = check().await {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("timed out waiting for {what}");
}

#[allow(clippy::too_many_lines)] // the whole world a tunnel lives in
pub async fn world(prefix: &str, allow: &[String]) -> Option<World> {
    let db = isolated(prefix).await?;
    let pools = db.pools.clone();
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    let admin = std::env::var("HUXLEY_TEST_DATABASE_URL").unwrap();
    let (base, _) = admin.rsplit_once('/').unwrap();
    let db_url = format!("{base}/{name}");
    let root_org = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let provider = huxley_orgs::create(
        &mut tx,
        &ctx,
        root_org,
        huxley_orgs::OrgKind::Provider,
        &unique("MSP"),
    )
    .await
    .unwrap()
    .id;
    let client = huxley_orgs::create(
        &mut tx,
        &ctx,
        provider,
        huxley_orgs::OrgKind::Client,
        &unique("Client"),
    )
    .await
    .unwrap()
    .id;
    let other_client = huxley_orgs::create(
        &mut tx,
        &ctx,
        provider,
        huxley_orgs::OrgKind::Client,
        &unique("Other"),
    )
    .await
    .unwrap()
    .id;
    registry::ensure_ca(&mut tx, &crypto).await.unwrap();
    tx.commit().await.unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    policy::register_root(&mut tx, &ctx, provider, &root.public().to_text(), "offline")
        .await
        .unwrap();
    dispatch::ensure_key(&mut tx, &crypto, &ctx, provider)
        .await
        .unwrap();
    let draft = policy::draft(
        &mut tx,
        provider,
        "huxley.example.com",
        vec!["https://huxley.example.com".into()],
        None,
    )
    .await
    .unwrap();
    policy::upload_policy(&mut tx, &ctx, provider, &draft.sign(&[&root]).unwrap())
        .await
        .unwrap();
    let (token, secret) = registry::create_token(
        &mut tx,
        &ctx,
        client,
        &NewToken {
            name: "db gateway".into(),
            expires_in: time::Duration::hours(1),
            max_uses: 1,
            auto_approve_max: None,
            hostname_pattern: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // The gateway, with its broker.
    let stop = CancellationToken::new();
    let gw_db = gateway_pool(&db_url);
    let gw_crypto = Crypto::new(gw_db.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&gw_db, &OrgScope::System).await.unwrap();
    let cas = registry::cas(&mut tx, &gw_crypto).await.unwrap();
    tx.commit().await.unwrap();
    let material = tls::gateway_tls(&cas, &["localhost".to_owned()]).unwrap();
    let broker_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let broker = format!("localhost:{}", broker_listener.local_addr().unwrap().port());
    let hub = tunnels::Hub::new(gw_db.clone(), broker);
    let (broker_tx, broker_config) = tokio::sync::watch::channel(
        tunnels::broker_server_config(&cas, &["localhost".to_owned()]).unwrap(),
    );
    tokio::spawn(tunnels::serve_broker(
        hub.clone(),
        broker_listener,
        broker_config,
        stop.clone(),
    ));
    let (config_tx, server_config) =
        tokio::sync::watch::channel(tls::server_config(&material).unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(service::serve(
        service::Gateway::new(gw_db, cas).with_tunnels(hub),
        listener,
        server_config,
        stop.clone(),
    ));
    std::mem::forget((config_tx, broker_tx));

    // The agent.
    let dir = tempfile::tempdir().unwrap();
    let config = config(
        dir.path(),
        &address,
        &material.ca_bundle_pem,
        &secret,
        &root.public().to_text(),
        allow,
    );
    let socket = config.socket.clone();
    let agent_state = config.state_dir.clone();
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_facts(facts())
            .with_inventory(inventory()),
    );
    let listener = core::bind(&socket, core.net_uid(), core.net_gid()).unwrap();
    tokio::spawn(core::serve(core.clone(), listener, stop.clone()));
    let net_stop = stop.child_token();
    tokio::spawn(net::run(socket, fast(), net_stop.clone()));
    std::mem::forget(dir);
    let device: Uuid = wait_for("enrolment", || async {
        sqlx::query_scalar("SELECT id FROM agent_devices WHERE enrollment_token_id = $1")
            .bind(token.id)
            .fetch_optional(&pools.owner)
            .await
            .unwrap()
    })
    .await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::approve_device(&mut tx, &ctx, device)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    wait_for("the device's tunnels", || async {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT p.device_id FROM agent_tunnel_presence p \
               JOIN agent_tunnels t ON t.device_id = p.device_id \
              WHERE p.device_id = $1 AND t.allows_any",
        )
        .bind(device)
        .fetch_optional(&pools.owner)
        .await
        .unwrap()
    })
    .await;

    // Public addresses only: the local test databases are reachable only
    // through the agent.
    let engine = Engine::with_config(
        pools.app.clone(),
        crypto.clone(),
        &EngineConfig {
            egress: EgressConfig::default(),
            ..EngineConfig::default()
        },
    );
    Some(World {
        _db: db,
        pools,
        engine,
        crypto,
        provider,
        client,
        other_client,
        device,
        agent_state,
        stop,
        net_stop,
    })
}
