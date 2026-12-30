//! Tunnels through an agent (ADR-151), end to end: a real gateway with its
//! tunnel broker, an agent's core and network process with `[tunnels]` in
//! its config, and the server's broker client opening tunnels signed with
//! the provider's dispatch key to a TCP echo server standing in for a
//! database on the device's LAN.
//!
//! And the refusals: a target outside the allowlist, a replayed or expired
//! request, another organization's device, a request signed by a key the
//! policy doesn't list, tunnels switched off in Huxley, a device that's
//! gone offline, and a caller without the server's broker certificate.
//!
//! And more than one replica (sc-371): two gateways on one database behind
//! a load balancer, as the Helm chart runs them, with tunnels brokered by
//! whichever holds the device's control stream, from more than one server.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use huxley_agent::config::AgentConfig;
use huxley_agent::core::{self, Core};
use huxley_agent::ipc::{Request, Response};
use huxley_agent::net::{self, Timing};
use huxley_agent_crypto::{SignatureSuite, SigningKey};
use huxley_agent_gateway::registry::{self, NewToken};
use huxley_agent_gateway::tunnels::{self, BrokerClient};
use huxley_agent_gateway::{dispatch, policy, service, tls};
use huxley_agent_proto::tunnels::{Code, TunnelRequest};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools};
use huxley_db::{OrgScope, begin_scoped};
use sqlx::Executor as _;
use sqlx::postgres::PgPoolOptions;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn gateway_pool() -> sqlx::PgPool {
    let url = std::env::var("HUXLEY_TEST_DATABASE_URL").expect("checked by pools()");
    PgPoolOptions::new()
        .max_connections(6)
        .after_connect(|conn, _| {
            Box::pin(async move {
                conn.execute("SET ROLE huxley_agent_gateway").await?;
                Ok(())
            })
        })
        .connect_lazy(&url)
        .unwrap()
}

/// The agent CAs, as the server loads them.
async fn cas(pools: &TestPools) -> registry::Cas {
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::ensure_ca(&mut tx, &crypto).await.unwrap();
    let cas = registry::cas(&mut tx, &crypto).await.unwrap();
    tx.commit().await.unwrap();
    cas
}

/// Starts a gateway with a tunnel broker; returns the gateway's address,
/// its CA bundle, and the broker's address.
async fn gateway(pools: &TestPools, stop: &CancellationToken) -> (String, String, String) {
    let _ = cas(pools).await;
    let db = gateway_pool();
    let crypto = Crypto::new(db.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&db, &OrgScope::System).await.unwrap();
    let cas = registry::cas(&mut tx, &crypto).await.unwrap();
    tx.commit().await.unwrap();
    let material = tls::gateway_tls(&cas, &["localhost".to_owned()]).unwrap();
    let broker_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let broker = format!("localhost:{}", broker_listener.local_addr().unwrap().port());
    let hub = tunnels::Hub::new(db.clone(), broker.clone());
    let (broker_tx, broker_config) = tokio::sync::watch::channel(
        tunnels::broker_server_config(&cas, &["localhost".to_owned()]).unwrap(),
    );
    tokio::spawn(tunnels::serve_broker(
        hub.clone(),
        broker_listener,
        broker_config,
        stop.clone(),
    ));
    let (config_tx, config) = tokio::sync::watch::channel(tls::server_config(&material).unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(service::serve(
        service::Gateway::new(db, cas).with_tunnels(hub),
        listener,
        config,
        stop.clone(),
    ));
    std::mem::forget((config_tx, broker_tx));
    (address, material.ca_bundle_pem, broker)
}

async fn token(pools: &TestPools, org: Uuid) -> (Uuid, String) {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let (view, secret) = registry::create_token(
        &mut tx,
        &RequestContext::system(Via::System),
        org,
        &NewToken {
            name: "tunnel e2e".into(),
            expires_in: time::Duration::hours(1),
            max_uses: 2,
            auto_approve_max: None,
            hostname_pattern: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (view.id, secret)
}

fn config(
    dir: &Path,
    gateway: &str,
    ca_pem: &str,
    token: &str,
    root: &huxley_agent_crypto::PublicKey,
    tunnels: &str,
) -> AgentConfig {
    let text = format!(
        "gateway = \"{gateway}\"\nserver_name = \"localhost\"\nenrollment_token = \"{token}\"\n\
         root_key = \"{}\"\nstate_dir = \"{}\"\nsocket = \"{}\"\nca_pem = \"\"\"\n{ca_pem}\"\"\"\n{tunnels}\n",
        root.to_text(),
        dir.join("state").display(),
        dir.join("run/core.sock").display(),
    );
    AgentConfig::parse(&text).unwrap()
}

fn fast() -> Timing {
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

async fn wait_for<F, Fut, T>(what: &str, mut check: F) -> T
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

fn test_device() -> core::FactSource {
    let id = Uuid::now_v7().to_string();
    Box::new(move || huxley_agent::facts::Facts {
        hostname: format!("tun-{}", &id[24..]),
        os: "linux".into(),
        os_version: "Test Linux".into(),
        arch: "x86_64".into(),
        serial: String::new(),
        hardware: [("machine_id".to_owned(), id.clone())].into(),
    })
}

fn test_inventory() -> core::InventorySource {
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

/// A TCP echo server standing in for a database; returns its port.
async fn echo() -> u16 {
    echo_on("127.0.0.1").await
}

async fn echo_on(ip: &str) -> u16 {
    let listener = tokio::net::TcpListener::bind((ip, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

/// A TCP load balancer in front of the gateways: sends new connections to
/// one of them, and [`Front::switch`] drops the ones it's carrying (as a
/// replica going away does) and sends new ones elsewhere.
#[derive(Clone)]
struct Front {
    to: Arc<std::sync::Mutex<(String, CancellationToken)>>,
}

impl Front {
    async fn start(to: String, stop: CancellationToken) -> (String, Self) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let front = Self {
            to: Arc::new(std::sync::Mutex::new((to, CancellationToken::new()))),
        };
        let held = front.clone();
        tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    () = stop.cancelled() => return,
                    a = listener.accept() => a,
                };
                let Ok((mut inbound, _)) = accepted else {
                    continue;
                };
                let (to, cut) = held.to.lock().unwrap().clone();
                tokio::spawn(async move {
                    let Ok(mut outbound) = tokio::net::TcpStream::connect(&to).await else {
                        return;
                    };
                    tokio::select! {
                        () = cut.cancelled() => {}
                        _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound) => {}
                    }
                });
            }
        });
        (address, front)
    }

    fn switch(&self, to: String) {
        let mut held = self.to.lock().unwrap();
        held.1.cancel();
        *held = (to, CancellationToken::new());
    }
}

/// One gateway replica: its agent-facing address, its broker's, and what
/// stops it.
struct Replica {
    address: String,
    broker: String,
    stop: CancellationToken,
}

struct World {
    pools: TestPools,
    crypto: Crypto,
    provider: Uuid,
    client: Uuid,
    other_client: Uuid,
    device: Uuid,
    broker: String,
    echo_port: u16,
    stop: CancellationToken,
    net_stop: CancellationToken,
    root: SigningKey,
    /// With [`world_of`] and more than one replica: each replica, and the
    /// load balancer the agent connects through.
    replicas: Vec<Replica>,
    front: Option<Front>,
}

impl World {
    fn request(&self, target: &str) -> TunnelRequest {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        TunnelRequest {
            v: 1,
            tunnel_id: Uuid::now_v7(),
            nonce: Uuid::now_v7().simple().to_string(),
            org_id: self.client,
            device_id: self.device,
            for_org_id: self.client,
            run_id: None,
            step_id: None,
            connection_id: Uuid::now_v7(),
            target: target.into(),
            not_before: now,
            expires_at: now + 60,
        }
    }

    async fn sign(&self, request: &TunnelRequest) -> huxley_agent_crypto::Signed {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let signed = dispatch::sign_tunnel(&mut tx, &self.crypto, self.provider, request)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        signed
    }
}

async fn world(tunnels_section: impl FnOnce(u16) -> String) -> Option<World> {
    world_of(1, tunnels_section).await
}

/// The world with `replicas` gateways on the one database. With more than
/// one, the agent connects through a [`Front`] sending it to the first.
#[allow(clippy::too_many_lines)] // the whole world a tunnel lives in
async fn world_of(replicas: usize, tunnels_section: impl FnOnce(u16) -> String) -> Option<World> {
    let pools = pools().await?;
    let root_org = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let provider = huxley_orgs::create(
        &mut tx,
        &ctx,
        root_org,
        huxley_orgs::OrgKind::Provider,
        &huxley_db::testing::unique("Tunnel MSP"),
    )
    .await
    .unwrap()
    .id;
    let client = huxley_orgs::create(
        &mut tx,
        &ctx,
        provider,
        huxley_orgs::OrgKind::Client,
        &huxley_db::testing::unique("Tunnel client"),
    )
    .await
    .unwrap()
    .id;
    let other_client = huxley_orgs::create(
        &mut tx,
        &ctx,
        provider,
        huxley_orgs::OrgKind::Client,
        &huxley_db::testing::unique("Other client"),
    )
    .await
    .unwrap()
    .id;
    // Committed first: the dispatch key's data key is written in a
    // transaction of its own.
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
    tx.commit().await.unwrap();

    let stop = CancellationToken::new();
    let mut started = Vec::new();
    let mut ca_pem = String::new();
    for _ in 0..replicas.max(1) {
        let replica_stop = stop.child_token();
        let (address, ca, broker) = gateway(&pools, &replica_stop).await;
        ca_pem = ca;
        started.push(Replica {
            address,
            broker,
            stop: replica_stop,
        });
    }
    let broker = started[0].broker.clone();
    let (address, front) = if started.len() > 1 {
        let (address, front) = Front::start(started[0].address.clone(), stop.clone()).await;
        (address, Some(front))
    } else {
        (started[0].address.clone(), None)
    };
    let echo_port = echo().await;
    let (token_id, secret) = token(&pools, client).await;
    let dir = tempfile::tempdir().unwrap();
    let config = config(
        dir.path(),
        &address,
        &ca_pem,
        &secret,
        &root.public(),
        &tunnels_section(echo_port),
    );
    let socket = config.socket.clone();
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_facts(test_device())
            .with_inventory(test_inventory()),
    );
    let listener = core::bind(&socket, core.net_uid(), core.net_gid()).unwrap();
    tokio::spawn(core::serve(core.clone(), listener, stop.clone()));
    let net_stop = stop.child_token();
    tokio::spawn(net::run(socket, fast(), net_stop.clone()));
    std::mem::forget(dir);
    let device: Uuid = wait_for("enrolment", || async {
        sqlx::query_scalar("SELECT id FROM agent_devices WHERE enrollment_token_id = $1")
            .bind(token_id)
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
    Some(World {
        pools,
        crypto,
        provider,
        client,
        other_client,
        device,
        broker,
        echo_port,
        stop,
        net_stop,
        root,
        replicas: started,
        front,
    })
}

fn broker_client(cas: registry::Cas) -> BrokerClient {
    let cas = std::sync::Mutex::new(cas);
    BrokerClient::new(move || tunnels::broker_client_config(&cas.lock().unwrap()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // one device, every way a tunnel opens or doesn't
async fn tunnels_open_only_as_signed_and_allowed() {
    // Loopback needs an IP-literal entry: the echo server is on 127.0.0.1.
    let Some(w) = world(|port| format!("[tunnels]\nallow = [\"127.0.0.1:{port}\"]\n")).await else {
        return;
    };
    // The device reports [tunnels] and holds a control stream.
    wait_for("the device's tunnels and control stream", || async {
        let present: Option<String> =
            sqlx::query_scalar("SELECT replica FROM agent_tunnel_presence WHERE device_id = $1")
                .bind(w.device)
                .fetch_optional(&w.pools.owner)
                .await
                .unwrap();
        let reported: Option<bool> =
            sqlx::query_scalar("SELECT allows_any FROM agent_tunnels WHERE device_id = $1")
                .bind(w.device)
                .fetch_optional(&w.pools.owner)
                .await
                .unwrap();
        (present.is_some() && reported == Some(true)).then_some(())
    })
    .await;
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    assert_eq!(
        tunnels::presence(&mut tx, w.device)
            .await
            .unwrap()
            .as_deref(),
        Some(w.broker.as_str())
    );
    tx.commit().await.unwrap();
    let client = broker_client(cas(&w.pools).await);

    // An allowed target: bytes go there and back, and the close is counted.
    let allowed = format!("127.0.0.1:{}", w.echo_port);
    let opened = client
        .open(&w.broker, &w.sign(&w.request(&allowed)).await)
        .await
        .unwrap();
    assert_eq!(opened.peer, allowed);
    let mut stream = opened.stream;
    stream.write_all(b"SELECT 1").await.unwrap();
    let mut back = [0u8; 8];
    stream.read_exact(&mut back).await.unwrap();
    assert_eq!(&back, b"SELECT 1");
    // A large write comes back whole (frames of at most 32 KiB, with flow
    // control in between).
    let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let (mut r, mut wr) = tokio::io::split(stream);
    let sent = big.clone();
    let writer = tokio::spawn(async move {
        wr.write_all(&sent).await.unwrap();
        wr
    });
    let mut got = vec![0u8; big.len()];
    r.read_exact(&mut got).await.unwrap();
    assert_eq!(got, big);
    drop((r, writer.await.unwrap()));
    let closed = tokio::time::timeout(Duration::from_secs(10), opened.closed)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(closed.bytes_out, 8 + 300_000);
    assert_eq!(closed.bytes_in, 8 + 300_000);
    wait_for("the gateway records the closed tunnel", || async {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM agent_device_events WHERE device_id = $1 AND kind = 'agent.tunnel_closed'",
        )
        .bind(w.device)
        .fetch_one(&w.pools.owner)
        .await
        .unwrap();
        (n == 1).then_some(())
    })
    .await;

    let refused = |code: Code| {
        move |r: Result<tunnels::Opened, tunnels::OpenFailure>| match r {
            Ok(_) => panic!("opened, expected {code}"),
            Err(f) => assert_eq!(f.code, code, "{}", f.message),
        }
    };

    // Not in the allowlist: another port on the same host, or another
    // host. The agent refuses; nothing connects.
    let other = echo().await;
    refused(Code::NotAllowed)(
        client
            .open(
                &w.broker,
                &w.sign(&w.request(&format!("127.0.0.1:{other}"))).await,
            )
            .await,
    );
    refused(Code::NotAllowed)(
        client
            .open(&w.broker, &w.sign(&w.request("10.255.255.1:5432")).await)
            .await,
    );

    // A replayed request: refused, even though it was valid once.
    let once = w.sign(&w.request(&allowed)).await;
    drop(client.open(&w.broker, &once).await.unwrap());
    refused(Code::BadRequest)(client.open(&w.broker, &once).await);

    // Expired.
    let mut stale = w.request(&allowed);
    stale.not_before -= 120;
    stale.expires_at -= 120;
    refused(Code::BadRequest)(client.open(&w.broker, &w.sign(&stale).await).await);

    // Signed by a key the policy doesn't list.
    let stranger = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
    refused(Code::BadRequest)(
        client
            .open(&w.broker, &w.request(&allowed).sign(&stranger).unwrap())
            .await,
    );

    // For a step in another client: the device's organization isn't that
    // one or above it.
    let mut cross = w.request(&allowed);
    cross.for_org_id = w.other_client;
    refused(Code::Forbidden)(client.open(&w.broker, &w.sign(&cross).await).await);
    // Claiming the device is in another organization.
    let mut lying = w.request(&allowed);
    lying.org_id = w.other_client;
    lying.for_org_id = w.other_client;
    refused(Code::Forbidden)(client.open(&w.broker, &w.sign(&lying).await).await);
    // The provider's steps may use its clients' devices? No: the device
    // must be the step's organization or above it, and a client is below
    // its provider.
    let mut upward = w.request(&allowed);
    upward.for_org_id = w.provider;
    refused(Code::Forbidden)(client.open(&w.broker, &w.sign(&upward).await).await);

    // Switched off in Huxley: refused at the gateway; and the device
    // refuses too once its heartbeat says so.
    sqlx::query("UPDATE agent_tunnels SET enabled = false WHERE device_id = $1")
        .bind(w.device)
        .execute(&w.pools.owner)
        .await
        .unwrap();
    refused(Code::Disabled)(
        client
            .open(&w.broker, &w.sign(&w.request(&allowed)).await)
            .await,
    );
    sqlx::query("UPDATE agent_tunnels SET enabled = true WHERE device_id = $1")
        .bind(w.device)
        .execute(&w.pools.owner)
        .await
        .unwrap();

    // Without the server's broker certificate: a device's certificate from
    // the same CA isn't enough.
    let cas = cas(&w.pools).await;
    let (key, csr) = huxley_agent_gateway::ca::device_key_and_csr().unwrap();
    let issued = cas
        .issuer
        .issue_device(
            huxley_agent_gateway::ca::parse_csr(&csr).unwrap(),
            w.client,
            w.device,
        )
        .unwrap();
    let bundle = cas.bundle_pem.clone();
    let impostor = BrokerClient::new(move || {
        tls::client_config(&bundle, Some((&issued.cert_pem, &key))).map_err(|e| e.to_string())
    });
    let r = impostor
        .open(&w.broker, &w.sign(&w.request(&allowed)).await)
        .await;
    assert!(
        matches!(&r, Err(f) if f.code == Code::Offline && f.message.contains("only")),
        "{r:?}"
    );

    // The device goes away: its control stream closes, and opens fail
    // fast instead of hanging.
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
    let started = std::time::Instant::now();
    refused(Code::Offline)(
        client
            .open(&w.broker, &w.sign(&w.request(&allowed)).await)
            .await,
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    w.stop.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_tunnels_in_the_config_nothing_opens() {
    let Some(w) = world(|_| String::new()).await else {
        return;
    };
    // Checked in, but never reports tunnels or opens a control stream.
    wait_for("check-in", || async {
        let seen: Option<time::OffsetDateTime> = sqlx::query_scalar(
            "SELECT last_seen_at FROM agent_devices WHERE id = $1 AND status = 'active'",
        )
        .bind(w.device)
        .fetch_optional(&w.pools.owner)
        .await
        .unwrap()
        .flatten();
        seen.map(|_| ())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let n: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM agent_tunnels WHERE device_id = $1) \
              + (SELECT count(*) FROM agent_tunnel_presence WHERE device_id = $1)",
    )
    .bind(w.device)
    .fetch_one(&w.pools.owner)
    .await
    .unwrap();
    assert_eq!(n, 0);
    let client = broker_client(cas(&w.pools).await);
    let r = client
        .open(
            &w.broker,
            &w.sign(&w.request(&format!("127.0.0.1:{}", w.echo_port)))
                .await,
        )
        .await;
    assert!(matches!(&r, Err(f) if f.code == Code::Disabled), "{r:?}");
    w.stop.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // the pushed list, from draft to the device and back
async fn a_pushed_allowlist_signed_by_the_root_narrows_the_local_one() {
    use huxley_agent_gateway::tunnel_allowlists;
    let Some(w) = world(|port| format!("[tunnels]\nallow = [\"127.0.0.1:{port}\"]\n")).await else {
        return;
    };
    let first = format!("127.0.0.1:{}", w.echo_port);
    let ctx = RequestContext::system(Via::System);
    let draft = |allow: Option<Vec<String>>| {
        let (pools, ctx, org) = (w.pools.app.clone(), ctx.clone(), w.client);
        async move {
            let mut tx = begin_scoped(&pools, &OrgScope::System).await.unwrap();
            let d = tunnel_allowlists::set_draft(&mut tx, &ctx, org, allow).await;
            tx.commit().await.unwrap();
            d.map(|d| d.draft.unwrap())
        }
    };
    let upload = |signed: huxley_agent_crypto::Signed| {
        let (pools, ctx) = (w.pools.app.clone(), ctx.clone());
        async move {
            let mut tx = begin_scoped(&pools, &OrgScope::System).await.unwrap();
            let r = tunnel_allowlists::upload(&mut tx, &ctx, &signed).await;
            tx.commit().await.unwrap();
            r
        }
    };
    let pushed_version = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT pushed_version FROM agent_tunnels WHERE device_id = $1",
        )
        .bind(w.device)
        .fetch_optional(&w.pools.owner)
        .await
        .unwrap()
    };
    wait_for("the device's control stream and tunnels report", || async {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT p.device_id FROM agent_tunnel_presence p \
               JOIN agent_tunnels t ON t.device_id = p.device_id \
              WHERE p.device_id = $1 AND t.allows_any",
        )
        .bind(w.device)
        .fetch_optional(&w.pools.owner)
        .await
        .unwrap()
    })
    .await;
    let client = broker_client(cas(&w.pools).await);
    let open = |target: String| {
        let w = &w;
        let client = &client;
        async move {
            client
                .open(&w.broker, &w.sign(&w.request(&target)).await)
                .await
        }
    };
    // The local entry opens, before any pushed list.
    drop(open(first.clone()).await.unwrap());

    // A pushed list can't name loopback, link-local, metadata or the
    // device's own addresses: only the device's own config can.
    for special in [first.as_str(), "169.254.169.254:80", "[fd00:ec2::254]:80"] {
        assert!(
            draft(Some(vec![special.to_owned()])).await.is_err(),
            "{special}"
        );
    }

    // Only the provider's registered root can sign a pushed list.
    let d = draft(Some(vec!["10.99.0.0/16:5432".to_owned()]))
        .await
        .unwrap();
    assert_eq!(
        (d.version, d.provider_org_id, d.org_id),
        (1, w.provider, w.client)
    );
    let wrong = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    assert!(upload(d.sign(&[&wrong]).unwrap()).await.is_err());
    // (Root signatures are slow in debug builds: each is made once.)
    let signed = d.sign(&[&w.root]).unwrap();
    let state = upload(signed.clone()).await.unwrap();
    assert_eq!(
        (state.version, state.allow.clone()),
        (1, Some(vec!["10.99.0.0/16:5432".to_owned()]))
    );
    // The same version again isn't newer.
    assert!(upload(signed).await.is_err());

    // The device takes it, and from then a target must be in both lists:
    // the local loopback entry alone no longer opens (and a pushed list
    // never allows loopback).
    wait_for("the device to take the pushed list", || async {
        (pushed_version().await == Some(1)).then_some(())
    })
    .await;
    let r = open(first.clone()).await;
    assert!(matches!(&r, Err(f) if f.code == Code::NotAllowed), "{r:?}");
    // In the pushed list but not the local one: still refused.
    let r = open("10.99.1.1:5432".to_owned()).await;
    assert!(matches!(&r, Err(f) if f.code == Code::NotAllowed), "{r:?}");

    // Lifting the pushed list (signed too) leaves the local list alone.
    let d = draft(None).await.unwrap();
    upload(d.sign(&[&w.root]).unwrap()).await.unwrap();
    wait_for("version 2", || async {
        (pushed_version().await == Some(2)).then_some(())
    })
    .await;
    drop(open(first).await.unwrap());
    w.stop.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // sharing, at the gateway and then on the device
async fn a_device_serves_other_organizations_only_when_shared_and_signed() {
    use huxley_agent_gateway::tunnel_allowlists;
    let Some(w) = world(|port| format!("[tunnels]\nallow = [\"127.0.0.1:{port}\"]\n")).await else {
        return;
    };
    let allowed = format!("127.0.0.1:{}", w.echo_port);
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    let site = huxley_orgs::create(
        &mut tx,
        &ctx,
        w.client,
        huxley_orgs::OrgKind::Client,
        &huxley_db::testing::unique("Client site"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    wait_for("the device's control stream", || async {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT p.device_id FROM agent_tunnel_presence p \
               JOIN agent_tunnels t ON t.device_id = p.device_id \
              WHERE p.device_id = $1 AND t.allows_any",
        )
        .bind(w.device)
        .fetch_optional(&w.pools.owner)
        .await
        .unwrap()
    })
    .await;
    let client = broker_client(cas(&w.pools).await);
    let for_org = |org: Uuid| {
        let mut r = w.request(&allowed);
        r.for_org_id = org;
        r
    };
    let code = |r: Result<tunnels::Opened, tunnels::OpenFailure>| r.err().map(|f| f.code);

    // Not shared: a step of an organization below the device's is refused
    // at the gateway.
    assert_eq!(
        code(client.open(&w.broker, &w.sign(&for_org(site)).await).await),
        Some(Code::Forbidden)
    );
    // Only organizations below the device's can be shared with.
    let share = |orgs: Vec<Uuid>| {
        let (pools, ctx, device) = (w.pools.app.clone(), ctx.clone(), w.device);
        async move {
            let mut tx = begin_scoped(&pools, &OrgScope::System).await.unwrap();
            let r = tunnel_allowlists::set_shares(&mut tx, &ctx, device, orgs).await;
            tx.commit().await.unwrap();
            r
        }
    };
    assert!(share(vec![w.other_client]).await.is_err());
    assert!(share(vec![w.provider]).await.is_err());
    // Shared in Huxley: the gateway lets it through, but the device
    // refuses until the root signs the share.
    assert_eq!(share(vec![site]).await.unwrap(), vec![site]);
    assert_eq!(
        code(client.open(&w.broker, &w.sign(&for_org(site)).await).await),
        Some(Code::Forbidden)
    );
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    let state = tunnel_allowlists::get(&mut tx, w.client)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    let draft = state.draft.unwrap();
    assert_eq!(draft.shares.get(&w.device), Some(&vec![site]));
    assert_eq!(draft.allow, None, "sharing alone doesn't add a pushed list");
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    tunnel_allowlists::upload(&mut tx, &ctx, &draft.sign(&[&w.root]).unwrap())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    wait_for("the device to take the signed share", || async {
        let v: Option<i64> =
            sqlx::query_scalar("SELECT pushed_version FROM agent_tunnels WHERE device_id = $1")
                .bind(w.device)
                .fetch_optional(&w.pools.owner)
                .await
                .unwrap();
        (v == Some(1)).then_some(())
    })
    .await;
    drop(
        client
            .open(&w.broker, &w.sign(&for_org(site)).await)
            .await
            .unwrap(),
    );
    // Still not a sibling's, or the provider's.
    for org in [w.other_client, w.provider] {
        assert_eq!(
            code(client.open(&w.broker, &w.sign(&for_org(org)).await).await),
            Some(Code::Forbidden)
        );
    }
    // Unshared in Huxley: the gateway refuses again at once.
    share(vec![]).await.unwrap();
    assert_eq!(
        code(client.open(&w.broker, &w.sign(&for_org(site)).await).await),
        Some(Code::Forbidden)
    );
    w.stop.cancel();
}

/// A LAN target that accepts and then never reads.
async fn sink() -> u16 {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = listener.accept().await {
            held.push(s);
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn switching_tunnels_off_closes_open_ones_even_when_the_target_stops_reading() {
    let stalled = sink().await;
    let Some(w) = world(move |port| {
        format!("[tunnels]\nallow = [\"127.0.0.1:{port}\", \"127.0.0.1:{stalled}\"]\n")
    })
    .await
    else {
        return;
    };
    let open_tunnels = || async {
        sqlx::query_scalar::<_, i32>(
            "SELECT t.open_tunnels FROM agent_tunnels t \
               JOIN agent_tunnel_presence p ON p.device_id = t.device_id \
              WHERE t.device_id = $1 AND t.allows_any",
        )
        .bind(w.device)
        .fetch_optional(&w.pools.owner)
        .await
        .unwrap()
    };
    wait_for("the device's control stream", || async {
        open_tunnels().await
    })
    .await;
    let client = broker_client(cas(&w.pools).await);
    let echoing = client
        .open(
            &w.broker,
            &w.sign(&w.request(&format!("127.0.0.1:{}", w.echo_port)))
                .await,
        )
        .await
        .unwrap();
    let stuck = client
        .open(
            &w.broker,
            &w.sign(&w.request(&format!("127.0.0.1:{stalled}"))).await,
        )
        .await
        .unwrap();
    // Far more than the kernel buffers: the agent's write to the target
    // blocks.
    let (_, mut stuck_w) = tokio::io::split(stuck.stream);
    let flood = tokio::spawn(async move {
        let chunk = vec![7u8; 64 * 1024];
        for _ in 0..1024 {
            if stuck_w.write_all(&chunk).await.is_err() {
                return;
            }
        }
    });
    wait_for("both tunnels open on the device", || async {
        (open_tunnels().await == Some(2)).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;

    // Switched off: both close on the device (its permits come back even
    // with a write blocked), and at the gateway.
    sqlx::query("UPDATE agent_tunnels SET enabled = false WHERE device_id = $1")
        .bind(w.device)
        .execute(&w.pools.owner)
        .await
        .unwrap();
    let started = std::time::Instant::now();
    wait_for("the device to close its tunnels", || async {
        (open_tunnels().await == Some(0)).then_some(())
    })
    .await;
    assert!(started.elapsed() < Duration::from_secs(20));
    let mut echoing = echoing.stream;
    let mut buf = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(10), echoing.read(&mut buf)).await;
    assert!(
        matches!(read, Ok(Ok(0) | Err(_))),
        "the open tunnel was closed: {read:?}"
    );
    flood.abort();
    w.stop.cancel();
}

/// The core's own checks, without a gateway: a request opens once, for
/// this device, while its tunnels are on in the config.
/// A core with `[tunnels]` (`tunnels`, the config's section), enrolled
/// and active, holding a policy that lists `dispatch`; and its state.
struct HeldCore {
    core: Core,
    store: huxley_agent::state::Store,
    root: SigningKey,
    dispatch: SigningKey,
    device: Uuid,
    org: Uuid,
    _dir: tempfile::TempDir,
}

fn held_core(tunnels: &str) -> HeldCore {
    use huxley_agent::state::{State, Store};
    use huxley_agent_proto::policy::{
        AdHoc, ApprovalRules, Ceilings, DispatchKey, Policy, Quorum, Suites,
    };
    let dir = tempfile::tempdir().unwrap();
    let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    let dispatch = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
    let ca = rcgen::generate_simple_self_signed(vec!["localhost".into()])
        .unwrap()
        .cert
        .pem();
    let config = config(dir.path(), "127.0.0.1:1", &ca, "t", &root.public(), tunnels);
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let (device, org) = (Uuid::now_v7(), Uuid::now_v7());
    let policy = Policy {
        version: 1,
        org_id: Uuid::now_v7(),
        root: root.public(),
        next_root: None,
        issued_at: now,
        suites: Suites::default(),
        dispatch_keys: vec![DispatchKey {
            key: dispatch.public(),
            not_after: now + 3600,
        }],
        approvers: Vec::new(),
        approvals: ApprovalRules {
            require_post_quantum: true,
            origins: Vec::new(),
            rp_id: "x".into(),
            quorum: Quorum::default(),
            cli_only_scripts: Vec::new(),
            cli_only_adhoc: false,
            client_quorum: std::collections::BTreeMap::new(),
            client_rp: None,
        },
        revoked_approvals: Vec::new(),
        ceilings: Ceilings::default(),
        adhoc: AdHoc::default(),
        discovery: huxley_agent_proto::policy::Discovery::default(),
    };
    let store = Store::open(&config.state_dir).unwrap();
    store
        .save(&State {
            device_id: Some(device),
            org_id: Some(org),
            status: Some("active".into()),
            cert_pem: Some(ca.clone()),
            policy: Some(policy.sign(&[&root]).unwrap()),
            policy_version: Some(1),
            ..State::default()
        })
        .unwrap();
    let core = Core::open(config).unwrap();
    HeldCore {
        core,
        store,
        root,
        dispatch,
        device,
        org,
        _dir: dir,
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // a policy to check against, then each case
async fn the_core_takes_a_tunnel_request_once() {
    let held = held_core("[tunnels]\nallow = [\"10.1.2.0/24:5432\"]");
    let (core, store, dispatch) = (&held.core, &held.store, &held.dispatch);
    let (device, org) = (held.device, held.org);
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let request = |device_id: Uuid| TunnelRequest {
        v: 1,
        tunnel_id: Uuid::now_v7(),
        nonce: Uuid::now_v7().simple().to_string(),
        org_id: org,
        device_id,
        for_org_id: org,
        run_id: None,
        step_id: Some("query".into()),
        connection_id: Uuid::now_v7(),
        target: "10.1.2.3:5432".into(),
        not_before: now,
        expires_at: now + 60,
    };
    let json = |r: &TunnelRequest| serde_json::to_string(&r.sign(dispatch).unwrap()).unwrap();
    let good = json(&request(device));
    let first = core
        .handle(Request::TunnelOpen {
            request_json: good.clone(),
        })
        .await;
    assert!(
        matches!(&first, Response::TunnelVerified { target, .. } if target == "10.1.2.3:5432"),
        "{first:?}"
    );
    // The same request again: a replay.
    let again = core
        .handle(Request::TunnelOpen { request_json: good })
        .await;
    assert!(
        matches!(&again, Response::TunnelRefused { reason, .. } if reason.contains("replay")),
        "{again:?}"
    );
    // Another device's request.
    let theirs = core
        .handle(Request::TunnelOpen {
            request_json: json(&request(Uuid::now_v7())),
        })
        .await;
    assert!(
        matches!(&theirs, Response::TunnelRefused { reason, .. } if reason.contains("another device")),
        "{theirs:?}"
    );
    // Each verdict is in the local log.
    let log = std::fs::read_to_string(store.path("audit.log")).unwrap();
    assert_eq!(log.matches("tunnel.allowed").count(), 1);
    // With the step it's for, as signed.
    assert!(log.contains(r#""stepId":"query""#), "{log}");
    assert_eq!(log.matches("tunnel.refused").count(), 2);
    // Malformed requests, each with a different parser error: one line a
    // minute between them, however they're made up.
    for junk in ["{", "{\"v\":", "[1,2,", "{\"signed\": 7}", "nope"] {
        let r = core
            .handle(Request::TunnelOpen {
                request_json: junk.into(),
            })
            .await;
        assert!(matches!(r, Response::TunnelRefused { .. }), "{r:?}");
    }
    let log = std::fs::read_to_string(store.path("audit.log")).unwrap();
    assert_eq!(log.matches("tunnel.refused").count(), 3, "{log}");
}

/// sc-370: a device that lost its state (reinstalled, or wiped) holds no
/// pushed allowlist, so any version the root ever signed would do. The
/// gateway's newest version is a floor: older lists are refused, and no
/// tunnel opens until one that new is held.
#[tokio::test]
async fn a_wiped_device_takes_no_allowlist_older_than_huxley_serves() {
    use huxley_agent_proto::tunnels::{ALLOWLIST_KIND, PushedAllowlist};
    let h = held_core("[tunnels]\nallow = [\"10.1.2.0/24:5432\"]");
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let open = || {
        let request = TunnelRequest {
            v: 1,
            tunnel_id: Uuid::now_v7(),
            nonce: Uuid::now_v7().simple().to_string(),
            org_id: h.org,
            device_id: h.device,
            for_org_id: h.org,
            run_id: Some(Uuid::now_v7()),
            step_id: Some("query".into()),
            connection_id: Uuid::now_v7(),
            target: "10.1.2.3:5432".into(),
            not_before: now,
            expires_at: now + 60,
        };
        let request_json = serde_json::to_string(&request.sign(&h.dispatch).unwrap()).unwrap();
        h.core.handle(Request::TunnelOpen { request_json })
    };
    let list = |version: u64| {
        let signed = PushedAllowlist {
            kind: ALLOWLIST_KIND.into(),
            v: 1,
            provider_org_id: Uuid::now_v7(),
            org_id: h.org,
            version,
            issued_at: now,
            allow: Some(vec!["10.1.0.0/16:5432".into()]),
            shares: std::collections::BTreeMap::new(),
        }
        .sign(&[&h.root])
        .unwrap();
        Request::TunnelAllowlist {
            signed_json: serde_json::to_string(&signed).unwrap(),
        }
    };
    let floor = || h.store.load().unwrap().tunnel_allowlist_floor;
    // No pushed list anywhere: the local one decides.
    let r = open().await;
    assert!(matches!(r, Response::TunnelVerified { .. }), "{r:?}");

    // Huxley serves version 2: nothing opens until the device holds it.
    let r = h
        .core
        .handle(Request::TunnelAllowlistFloor { version: 2 })
        .await;
    assert!(matches!(r, Response::Ok), "{r:?}");
    assert_eq!(floor(), Some(2));
    let r = open().await;
    assert!(
        matches!(&r, Response::TunnelRefused { code, reason, .. }
            if code == "not_allowed" && reason.contains("version 2")),
        "{r:?}"
    );
    // An older list, though root-signed and newer than none: refused.
    let r = h.core.handle(list(1)).await;
    assert!(
        matches!(&r, Response::Error { message } if message.contains("older than version 2")),
        "{r:?}"
    );
    // The one Huxley serves: taken, and tunnels open again.
    let r = h.core.handle(list(2)).await;
    assert!(matches!(r, Response::Ok), "{r:?}");
    let r = open().await;
    assert!(matches!(r, Response::TunnelVerified { .. }), "{r:?}");
    // The floor never goes down.
    let r = h
        .core
        .handle(Request::TunnelAllowlistFloor { version: 1 })
        .await;
    assert!(matches!(r, Response::Ok), "{r:?}");
    assert_eq!(floor(), Some(2));
    let log = std::fs::read_to_string(h.store.path("audit.log")).unwrap();
    assert_eq!(log.matches("tunnels.allowlist_floor").count(), 1, "{log}");
    assert_eq!(log.matches("tunnels.allowlist_refused").count(), 1, "{log}");
}

/// Where the device's control stream is, as the server reads it.
async fn presence_of(w: &World) -> Option<String> {
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    let replica = tunnels::presence(&mut tx, w.device).await.unwrap();
    tx.commit().await.unwrap();
    replica
}

/// Opens a tunnel to the echo server through `replica` and sends a few
/// bytes there and back.
async fn echo_through(w: &World, client: &BrokerClient, replica: &str) {
    let target = format!("127.0.0.1:{}", w.echo_port);
    let opened = client
        .open(replica, &w.sign(&w.request(&target)).await)
        .await
        .unwrap();
    let mut stream = opened.stream;
    stream.write_all(b"ping").await.unwrap();
    let mut back = [0u8; 4];
    stream.read_exact(&mut back).await.unwrap();
    assert_eq!(&back, b"ping");
}

/// sc-371: the Helm chart runs several API replicas, each with its
/// gateway, behind one load balancer. A device's control stream lands on
/// one of them; a step on any server finds that replica in the presence
/// table and opens the tunnel on its broker. When the replica goes, the
/// device reconnects to another, and tunnels follow it there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tunnels_are_brokered_by_whichever_replica_holds_the_device() {
    let Some(w) = world_of(2, |port| {
        format!("[tunnels]\nallow = [\"127.0.0.1:{port}\"]\n")
    })
    .await
    else {
        return;
    };
    let (first, second) = (&w.replicas[0], &w.replicas[1]);
    assert_ne!(first.broker, second.broker);
    wait_for(
        "the device's tunnels, and its control stream on replica A",
        || async {
            let reported: Option<bool> =
                sqlx::query_scalar("SELECT allows_any FROM agent_tunnels WHERE device_id = $1")
                    .bind(w.device)
                    .fetch_optional(&w.pools.owner)
                    .await
                    .unwrap();
            (reported == Some(true)
                && presence_of(&w).await.as_deref() == Some(first.broker.as_str()))
            .then_some(())
        },
    )
    .await;

    // Two servers (two API replicas, each with its own broker client)
    // open tunnels at once, both brokered by replica A.
    let (one, two) = (
        broker_client(cas(&w.pools).await),
        broker_client(cas(&w.pools).await),
    );
    let replica = presence_of(&w).await.unwrap();
    tokio::join!(
        echo_through(&w, &one, &replica),
        echo_through(&w, &two, &replica)
    );
    // Replica B doesn't hold the stream: it refuses, it doesn't hang.
    let target = format!("127.0.0.1:{}", w.echo_port);
    let r = one
        .open(&second.broker, &w.sign(&w.request(&target)).await)
        .await;
    assert!(matches!(&r, Err(f) if f.code == Code::Offline), "{r:?}");

    // Replica A goes away: its connections drop and the load balancer
    // sends the device to B.
    w.front.as_ref().unwrap().switch(second.address.clone());
    first.stop.cancel();
    wait_for("the device's control stream on replica B", || async {
        (presence_of(&w).await.as_deref() == Some(second.broker.as_str())).then_some(())
    })
    .await;
    let replica = presence_of(&w).await.unwrap();
    tokio::join!(
        echo_through(&w, &one, &replica),
        echo_through(&w, &two, &replica)
    );
    // The old replica's broker is gone: a server that still dials it
    // (a stale presence row) gets offline quickly.
    let started = std::time::Instant::now();
    let r = one
        .open(&first.broker, &w.sign(&w.request(&target)).await)
        .await;
    assert!(matches!(&r, Err(f) if f.code == Code::Offline), "{r:?}");
    assert!(started.elapsed() < Duration::from_secs(15));
    w.stop.cancel();
}

/// A target that reads a request line, answers with `reply` and closes at
/// once, as an HTTP server answering with `Connection: close` does.
async fn answers_and_closes(replies: Vec<Vec<u8>>) -> u16 {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let replies = Arc::new(replies);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let replies = replies.clone();
            tokio::spawn(async move {
                // "GET <n>\n": answer with reply n.
                let mut line = Vec::new();
                let mut byte = [0u8; 1];
                while s.read_exact(&mut byte).await.is_ok() && byte[0] != b'\n' {
                    line.push(byte[0]);
                }
                let n: usize = String::from_utf8_lossy(&line[4..]).parse().unwrap();
                let _ = s.write_all(&replies[n]).await;
                // Closed straight after: no waiting for the client.
            });
        }
    });
    port
}

/// A target that reads until the client's EOF, then sends everything back
/// and closes.
async fn echoes_after_eof() -> u16 {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut got = Vec::new();
                if s.read_to_end(&mut got).await.is_ok() {
                    let _ = s.write_all(&got).await;
                }
            });
        }
    });
    port
}

/// The bytes of a reply or request `n` long, so a lost or reordered piece
/// shows.
fn pattern(n: usize, seed: u8) -> Vec<u8> {
    (0..n)
        .map(|i| u8::try_from(i % 251).unwrap().wrapping_add(seed))
        .collect()
}

/// sc-423: each direction of a tunnel closes on its own, as TCP's does,
/// and every byte sent before a close arrives. A target that answers and
/// closes at once (an HTTP server with `Connection: close`) used to lose
/// its last bytes: the agent dropped its call straight after queueing
/// them, which reset the stream, and h2 drops a reset stream's unsent
/// frames. And Huxley's half-close (a client's `shutdown`) used to close
/// the whole tunnel, so the target's answer after it never came back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_byte_before_a_close_arrives_and_half_closes_go_through() {
    // From a few bytes to many frames.
    let sizes = [1usize, 17, 1500, 32 * 1024, 32 * 1024 + 1, 100_000, 300_000];
    let replies: Vec<Vec<u8>> = sizes
        .iter()
        .enumerate()
        .map(|(i, n)| pattern(*n, u8::try_from(i).unwrap()))
        .collect();
    let closing = answers_and_closes(replies.clone()).await;
    let after_eof = echoes_after_eof().await;
    let Some(w) = world(move |_| {
        format!("[tunnels]\nallow = [\"127.0.0.1:{closing}\", \"127.0.0.1:{after_eof}\"]\n")
    })
    .await
    else {
        return;
    };
    wait_for("the device's tunnels and control stream", || async {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT p.device_id FROM agent_tunnel_presence p \
               JOIN agent_tunnels t ON t.device_id = p.device_id \
              WHERE p.device_id = $1 AND t.allows_any",
        )
        .bind(w.device)
        .fetch_optional(&w.pools.owner)
        .await
        .unwrap()
    })
    .await;
    let client = broker_client(cas(&w.pools).await);
    let rounds = std::env::var("SC423_ROUNDS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(3usize);
    for round in 0..rounds {
        for (n, reply) in replies.iter().enumerate() {
            // The target answers and closes at once: the whole answer
            // arrives, then EOF.
            let opened = client
                .open(
                    &w.broker,
                    &w.sign(&w.request(&format!("127.0.0.1:{closing}"))).await,
                )
                .await
                .unwrap();
            let mut stream = opened.stream;
            let request = format!("GET {n}\n");
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut got = Vec::new();
            tokio::time::timeout(Duration::from_secs(20), stream.read_to_end(&mut got))
                .await
                .expect("EOF after the answer")
                .unwrap();
            assert_eq!(got.len(), reply.len(), "round {round}, reply {n}");
            assert!(got == *reply, "round {round}, reply {n}: the bytes differ");
            drop(stream);
            let closed = tokio::time::timeout(Duration::from_secs(20), opened.closed)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                closed.bytes_in,
                reply.len() as u64,
                "round {round}, reply {n}"
            );
            assert_eq!(closed.bytes_out, request.len() as u64);

            // Huxley writes and half-closes: the target sees EOF after
            // every byte, and its answer still comes back.
            let opened = client
                .open(
                    &w.broker,
                    &w.sign(&w.request(&format!("127.0.0.1:{after_eof}"))).await,
                )
                .await
                .unwrap();
            let sent = pattern(reply.len(), 99);
            let (mut r, mut wr) = tokio::io::split(opened.stream);
            let writer = {
                let sent = sent.clone();
                tokio::spawn(async move {
                    wr.write_all(&sent).await.unwrap();
                    wr.shutdown().await.unwrap();
                    wr
                })
            };
            let mut got = Vec::new();
            tokio::time::timeout(Duration::from_secs(20), r.read_to_end(&mut got))
                .await
                .expect("the answer after the half-close, then EOF")
                .unwrap();
            assert_eq!(got.len(), sent.len(), "round {round}, request {n}");
            assert!(got == sent, "round {round}, request {n}: the bytes differ");
            drop((r, writer.await.unwrap()));
            let closed = tokio::time::timeout(Duration::from_secs(20), opened.closed)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(closed.bytes_out, sent.len() as u64);
            assert_eq!(closed.bytes_in, sent.len() as u64);
        }
    }
    w.stop.cancel();
}

/// A target that reads until the client's EOF, then holds its side open
/// until `release` fires: a server that never closes on EOF.
async fn holds_after_eof(release: tokio_util::sync::CancellationToken) -> u16 {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let release = release.clone();
            tokio::spawn(async move {
                let mut got = Vec::new();
                let _ = s.read_to_end(&mut got).await;
                release.cancelled().await;
            });
        }
    });
    port
}

/// sc-430: a target's close ends the tunnel at once, even while the
/// engine still holds its end (a pooled database connection, idle), and
/// the device counts a tunnel held half-closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_targets_close_ends_the_tunnel_while_huxley_holds_its_end() {
    let closing = answers_and_closes(vec![b"bye".to_vec()]).await;
    let release = tokio_util::sync::CancellationToken::new();
    let holding = holds_after_eof(release.clone()).await;
    let Some(w) = world(move |_| {
        format!("[tunnels]\nallow = [\"127.0.0.1:{closing}\", \"127.0.0.1:{holding}\"]\n")
    })
    .await
    else {
        return;
    };
    let counts = || async {
        sqlx::query_as::<_, (i32, i32)>(
            "SELECT t.open_tunnels, t.half_closed_tunnels FROM agent_tunnels t \
               JOIN agent_tunnel_presence p ON p.device_id = t.device_id \
              WHERE t.device_id = $1 AND t.allows_any",
        )
        .bind(w.device)
        .fetch_optional(&w.pools.owner)
        .await
        .unwrap()
    };
    wait_for("the device's control stream", || async { counts().await }).await;
    let client = broker_client(cas(&w.pools).await);

    // The target answers and closes; Huxley keeps its end, as a pool
    // does. The tunnel still ends now, not after the half-closed idle.
    let opened = client
        .open(
            &w.broker,
            &w.sign(&w.request(&format!("127.0.0.1:{closing}"))).await,
        )
        .await
        .unwrap();
    let mut stream = opened.stream;
    let ended = opened.ended;
    assert!(!ended.is_ended());
    stream.write_all(b"GET 0\n").await.unwrap();
    let started = std::time::Instant::now();
    let mut got = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut got))
        .await
        .expect("EOF after the answer")
        .unwrap();
    assert_eq!(got, b"bye");
    assert!(ended.is_ended(), "a pool can see the tunnel is gone");
    let closed = tokio::time::timeout(Duration::from_secs(10), opened.closed)
        .await
        .expect("the tunnel ended while its end was held")
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(5), "{closed:?}");
    assert_eq!(closed.bytes_in, 3);
    // Writing to it now fails, as to a socket its peer closed.
    let mut failed = false;
    for _ in 0..64 {
        if stream.write_all(&[0u8; 4096]).await.is_err() {
            failed = true;
            break;
        }
    }
    assert!(failed, "writes after the tunnel ended fail");
    wait_for("the device's tunnel to end", || async {
        (counts().await == Some((0, 0))).then_some(())
    })
    .await;

    // Huxley half-closes and the target holds its side: the device
    // counts the tunnel as half-closed until the target closes too.
    let opened = client
        .open(
            &w.broker,
            &w.sign(&w.request(&format!("127.0.0.1:{holding}"))).await,
        )
        .await
        .unwrap();
    let mut stream = opened.stream;
    stream.write_all(b"request").await.unwrap();
    stream.shutdown().await.unwrap();
    wait_for("a half-closed tunnel counted", || async {
        (counts().await == Some((1, 1))).then_some(())
    })
    .await;
    release.cancel();
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut rest))
        .await
        .expect("EOF once the target closed")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), opened.closed)
        .await
        .unwrap()
        .unwrap();
    wait_for("the half-closed count back to none", || async {
        (counts().await == Some((0, 0))).then_some(())
    })
    .await;
    w.stop.cancel();
}
