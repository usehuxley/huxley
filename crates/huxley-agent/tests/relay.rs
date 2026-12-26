//! Relays end to end (ADR-138): a real gateway, a relay device (an agent
//! with `[relay]`) and an agent that can reach the gateway only through it.
//! mTLS runs end to end through the relay; a relay that records or changes
//! the traffic learns nothing and breaks only the connection.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use huxley_agent::config::AgentConfig;
use huxley_agent::core::{self, Core};
use huxley_agent::net::{self, Timing};
use huxley_agent_gateway::registry::{self, NewToken};
use huxley_agent_gateway::{service, tls};
use huxley_agent_proto::client::{self, Route};
use huxley_agent_proto::proto::EnrollRequest;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools};
use huxley_db::{OrgScope, begin_scoped};
use sqlx::Executor as _;
use sqlx::postgres::PgPoolOptions;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn gateway_pool() -> sqlx::PgPool {
    let url = std::env::var("HUXLEY_TEST_DATABASE_URL").expect("checked by pools()");
    PgPoolOptions::new()
        .max_connections(4)
        .after_connect(|conn, _| {
            Box::pin(async move {
                conn.execute("SET ROLE huxley_agent_gateway").await?;
                Ok(())
            })
        })
        .connect_lazy(&url)
        .unwrap()
}

/// Starts a gateway; returns its address and CA bundle.
async fn gateway(pools: &TestPools, stop: &CancellationToken) -> (String, String) {
    let app_crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::ensure_ca(&mut tx, &app_crypto).await.unwrap();
    tx.commit().await.unwrap();
    let db = gateway_pool();
    let crypto = Crypto::new(db.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&db, &OrgScope::System).await.unwrap();
    let cas = registry::cas(&mut tx, &crypto).await.unwrap();
    tx.commit().await.unwrap();
    let material = tls::gateway_tls(&cas, &["localhost".to_owned()]).unwrap();
    let (config_tx, config) = tokio::sync::watch::channel(tls::server_config(&material).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(service::serve(
        service::Gateway::new(db, cas),
        listener,
        config,
        stop.clone(),
    ));
    std::mem::forget(config_tx);
    (address, material.ca_bundle_pem)
}

async fn token(pools: &TestPools, org: Uuid, uses: i32) -> (Uuid, String) {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let (view, secret) = registry::create_token(
        &mut tx,
        &RequestContext::system(Via::System),
        org,
        &NewToken {
            name: "relay e2e".into(),
            expires_in: time::Duration::hours(1),
            max_uses: uses,
            auto_approve_max: None,
            hostname_pattern: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (view.id, secret)
}

/// An agent config; `top` goes among the top-level keys, `tables` last.
fn config(
    dir: &Path,
    gateway: &str,
    ca_pem: &str,
    token: &str,
    top: &str,
    tables: &str,
) -> AgentConfig {
    let text = format!(
        "gateway = \"{gateway}\"\nserver_name = \"localhost\"\nenrollment_token = \"{token}\"\n\
         {top}\nstate_dir = \"{}\"\nsocket = \"{}\"\nrelay_socket = \"{}\"\n\
         ca_pem = \"\"\"\n{ca_pem}\"\"\"\n{tables}\n",
        dir.join("state").display(),
        dir.join("run/core.sock").display(),
        dir.join("relay/relay.sock").display(),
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
        policy_check: Duration::from_secs(3600),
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

/// A device of its own, so test runs on one host don't look like clones.
fn test_device() -> core::FactSource {
    let id = Uuid::now_v7().to_string();
    Box::new(move || huxley_agent::facts::Facts {
        hostname: format!("relay-test-{}", &id[24..]),
        os: "linux".into(),
        os_version: "Test Linux".into(),
        arch: "x86_64".into(),
        serial: String::new(),
        hardware: [("machine_id".to_owned(), id.clone())].into(),
    })
}

fn test_inventory() -> core::InventorySource {
    use huxley_agent_proto::inventory::{Hardware, Inventory, Os};
    let serial = format!("SN-{}", &Uuid::now_v7().simple().to_string()[20..]);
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

/// Runs a device's core and network process (and its relay process, as a
/// relay) until `stop`.
fn start(config: AgentConfig, stop: &CancellationToken) {
    let socket = config.socket.clone();
    if config.relay.is_some() {
        tokio::spawn(huxley_agent::relay::run(
            config.relay_socket.clone(),
            None,
            stop.clone(),
        ));
    }
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_facts(test_device())
            .with_inventory(test_inventory()),
    );
    let listener = core::bind(&socket, core.net_uid(), core.net_gid()).unwrap();
    tokio::spawn(core::serve(core, listener, stop.clone()));
    tokio::spawn(net::run(socket, fast(), stop.clone()));
}

async fn device_by_host(pools: &TestPools, token_id: Uuid, exclude: Option<Uuid>) -> Option<Uuid> {
    sqlx::query_scalar(
        "SELECT id FROM agent_devices WHERE enrollment_token_id = $1 \
            AND ($2::uuid IS NULL OR id <> $2) ORDER BY created_at LIMIT 1",
    )
    .bind(token_id)
    .bind(exclude)
    .fetch_optional(&pools.owner)
    .await
    .unwrap()
}

async fn approve(pools: &TestPools, device: Uuid) {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::approve_device(&mut tx, &RequestContext::system(Via::System), device)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn free_port() -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().to_string()
}

async fn last_seen(pools: &TestPools, device: Uuid) -> Option<time::OffsetDateTime> {
    sqlx::query_scalar("SELECT last_seen_at FROM agent_devices WHERE id = $1")
        .bind(device)
        .fetch_one(&pools.owner)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // the relay's whole life, in order
async fn an_agent_enrols_and_checks_in_through_a_relay() {
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let stop = CancellationToken::new();
    let (gateway_address, ca_pem) = gateway(&pools, &stop).await;
    let (token_id, secret) = token(&pools, org, 2).await;

    // The relay: an ordinary agent with [relay] in its config.
    let relay_listen = free_port().await;
    let relay_dir = tempfile::tempdir().unwrap();
    start(
        config(
            relay_dir.path(),
            &gateway_address,
            &ca_pem,
            &secret,
            "",
            &format!("[relay]\nlisten = \"{relay_listen}\"\nidle_timeout_secs = 30"),
        ),
        &stop,
    );
    let relay = wait_for("the relay to enrol", || {
        device_by_host(&pools, token_id, None)
    })
    .await;
    // Until it's approved and the gateway says so, it forwards nothing. The
    // relay process listens once the network process has told it where.
    let mut early = wait_for("the relay process to listen", || async {
        TcpStream::connect(&relay_listen).await.ok()
    })
    .await;
    early
        .write_all(format!("CONNECT {gateway_address} HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut answer = String::new();
    early.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 503"), "{answer}");

    approve(&pools, relay).await;
    let (enabled, listen): (bool, String) = wait_for("the relay to report itself", || async {
        sqlx::query_as(
            "SELECT enabled, listen FROM agent_relays WHERE device_id = $1 AND listening",
        )
        .bind(relay)
        .fetch_optional(&pools.owner)
        .await
        .unwrap()
    })
    .await;
    assert!(enabled, "a new relay is enabled");
    assert_eq!(listen, relay_listen);
    let added: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = 'agent.relay_added' AND subject_id = $1",
    )
    .bind(relay)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(added, 1);

    // The agent can reach the gateway only through the relay: enrolment,
    // approval and check-ins all go through it.
    let agent_dir = tempfile::tempdir().unwrap();
    start(
        config(
            agent_dir.path(),
            &gateway_address,
            &ca_pem,
            &secret,
            &format!("relays = [\"{relay_listen}\"]\ndirect = false"),
            "",
        ),
        &stop,
    );
    let agent = wait_for("the agent to enrol through the relay", || {
        device_by_host(&pools, token_id, Some(relay))
    })
    .await;
    approve(&pools, agent).await;
    let via: Uuid = wait_for("the agent to check in through the relay", || async {
        sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT via_relay_id FROM agent_devices WHERE id = $1",
        )
        .bind(agent)
        .fetch_one(&pools.owner)
        .await
        .unwrap()
    })
    .await;
    assert_eq!(via, relay, "the agent names the relay it came through");
    let relay_via: Option<Uuid> =
        sqlx::query_scalar("SELECT via_relay_id FROM agent_devices WHERE id = $1")
            .bind(relay)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert!(relay_via.is_none(), "the relay itself connects directly");
    wait_for("the relay to count the tunnels", || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT accepted_connections FROM agent_relays WHERE device_id = $1",
        )
        .bind(relay)
        .fetch_one(&pools.owner)
        .await
        .ok()
        .filter(|n| *n >= 2) // the enrolment's, and the device's
    })
    .await;

    // Switched off in Huxley: the relay stops forwarding at its next
    // heartbeat, and refuses the agent.
    sqlx::query("UPDATE agent_relays SET enabled = false WHERE device_id = $1")
        .bind(relay)
        .execute(&pools.owner)
        .await
        .unwrap();
    wait_for("the relay to refuse the agent", || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT refused_connections FROM agent_relays WHERE device_id = $1",
        )
        .bind(relay)
        .fetch_one(&pools.owner)
        .await
        .ok()
        .filter(|n| *n >= 2) // the early one, and the agent's
    })
    .await;
    let stalled = last_seen(&pools, agent).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        last_seen(&pools, agent).await,
        stalled,
        "no check-ins while it's off"
    );

    // Back on: the agent checks in again.
    sqlx::query("UPDATE agent_relays SET enabled = true WHERE device_id = $1")
        .bind(relay)
        .execute(&pools.owner)
        .await
        .unwrap();
    wait_for("the agent to check in again", || async {
        (last_seen(&pools, agent).await > stalled).then_some(())
    })
    .await;

    // A relay list for the client (sc-249): the agent's core keeps it for
    // its next connections; the relay, which connects on its own, gets none.
    let pushed = vec!["10.9.9.9:8445".to_owned(), relay_listen.clone()];
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::set_relay_list(&mut tx, &RequestContext::system(Via::System), org, &pushed)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let kept = |dir: &Path| {
        huxley_agent::state::Store::open(&dir.join("state"))
            .ok()
            .and_then(|s| s.load().ok())
            .map_or_default(|s| s.pushed_relays)
    };
    wait_for("the agent to keep the pushed relays", || async {
        (kept(agent_dir.path()) == pushed).then_some(())
    })
    .await;
    assert!(kept(relay_dir.path()).is_empty(), "relays get no list");

    // Revoking the relay device stops the relay too.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::revoke_device(
        &mut tx,
        &RequestContext::system(Via::System),
        relay,
        Some("test"),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    wait_for("the relay to stop forwarding", || async {
        let mut s = TcpStream::connect(&relay_listen).await.ok()?;
        s.write_all(format!("CONNECT {gateway_address} HTTP/1.1\r\n\r\n").as_bytes())
            .await
            .ok()?;
        let mut head = [0u8; 12];
        s.read_exact(&mut head).await.ok()?;
        (&head == b"HTTP/1.1 503").then_some(())
    })
    .await;
    stop.cancel();
}

/// What a malicious relay does with the tunnel's bytes.
#[derive(Clone, Copy)]
enum Mischief {
    /// Forwards them faithfully, keeping a copy.
    Record,
    /// Flips one bit in what the gateway sends.
    Flip,
}

/// A hostile relay: answers any `CONNECT` and forwards to `gateway`.
async fn evil_relay(
    gateway: String,
    mischief: Mischief,
) -> (String, Arc<std::sync::Mutex<Vec<u8>>>, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let recorded = Arc::new(std::sync::Mutex::new(Vec::new()));
    let used = Arc::new(AtomicBool::new(false));
    let (keep, seen) = (recorded.clone(), used.clone());
    tokio::spawn(async move {
        while let Ok((mut agent, _)) = listener.accept().await {
            seen.store(true, Ordering::Relaxed);
            let gateway = gateway.clone();
            let keep = keep.clone();
            tokio::spawn(async move {
                let (_head, _) = huxley_agent_proto::tunnel::read_head(&mut agent)
                    .await
                    .unwrap();
                let upstream = TcpStream::connect(&gateway).await.unwrap();
                agent
                    .write_all(b"HTTP/1.1 200 OK\r\nHuxley-Relay: evil\r\n\r\n")
                    .await
                    .unwrap();
                let (mut ar, mut aw) = agent.into_split();
                let (mut gr, mut gw) = upstream.into_split();
                let up_keep = keep.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    while let Ok(n) = ar.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        up_keep.lock().unwrap().extend_from_slice(&buf[..n]);
                        if gw.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                });
                let mut buf = [0u8; 8192];
                let mut flipped = false;
                while let Ok(n) = gr.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    keep.lock().unwrap().extend_from_slice(&buf[..n]);
                    if matches!(mischief, Mischief::Flip) && !flipped {
                        // Past the record header: inside the handshake.
                        let at = n.min(64) - 1;
                        buf[at] ^= 0x01;
                        flipped = true;
                    }
                    if aw.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    (address, recorded, used)
}

fn enroll_request(token: &str, marker: &str) -> EnrollRequest {
    let key = rcgen::KeyPair::generate().unwrap();
    let csr = rcgen::CertificateParams::new(vec![marker.to_owned()])
        .unwrap()
        .serialize_request(&key)
        .unwrap()
        .pem()
        .unwrap();
    EnrollRequest {
        token: token.to_owned(),
        csr_pem: csr,
        kem_public: huxley_agent_crypto::DeviceKemKey::generate()
            .unwrap()
            .public()
            .unwrap()
            .to_bytes(),
        hostname: marker.to_owned(),
        os: "linux".into(),
        os_version: "Test".into(),
        arch: "x86_64".into(),
        serial: String::new(),
        hardware: [("machine_id".to_owned(), Uuid::now_v7().to_string())].into(),
        tpm_ek: Vec::new(),
        agent_version: "0.0.0".into(),
        ceiling: "inventory".into(),
        suites: Vec::new(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hostile_relay_can_neither_read_nor_change_the_traffic() {
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let stop = CancellationToken::new();
    let (gateway_address, ca_pem) = gateway(&pools, &stop).await;
    let (_, secret) = token(&pools, org, 5).await;
    let tls = huxley_agent_proto::tls::client_config(&ca_pem, None).unwrap();

    // A recording relay passes the traffic but sees none of it: not the
    // token, not the hostname.
    let (recorder, copy, _) = evil_relay(gateway_address.clone(), Mischief::Record).await;
    let marker = format!("marker-{}", Uuid::now_v7().simple());
    let mut connection = client::connect_via(
        &gateway_address,
        "localhost",
        tls.clone(),
        &[Route::Relay(recorder)],
    )
    .await
    .unwrap();
    assert_eq!(connection.relay().as_deref(), Some("evil"));
    connection
        .client
        .enroll(enroll_request(&secret, &marker))
        .await
        .unwrap();
    let bytes = copy.lock().unwrap().clone();
    assert!(bytes.len() > 1000, "the traffic went through it");
    let contains = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(!contains(secret.as_bytes()), "the token stays encrypted");
    assert!(!contains(marker.as_bytes()), "the hostname stays encrypted");

    // A relay that changes a byte breaks the handshake...
    let (flipper, _, used) = evil_relay(gateway_address.clone(), Mischief::Flip).await;
    let broken = client::connect_via(
        &gateway_address,
        "localhost",
        tls.clone(),
        &[Route::Relay(flipper.clone())],
    )
    .await;
    assert!(broken.is_err(), "a changed byte fails TLS");
    assert!(used.load(Ordering::Relaxed));

    // ...so the agent moves on to its next route.
    let fallback = client::connect_via(
        &gateway_address,
        "localhost",
        tls,
        &[Route::Relay(flipper), Route::Direct],
    )
    .await
    .unwrap();
    let via = fallback.via.lock().unwrap().clone();
    assert_eq!(via.route, Some(Route::Direct));
    assert!(via.relay.is_none());
    stop.cancel();
}

/// A `CONNECT` proxy that wants `Proxy-Authorization: <expected>` (sc-248).
/// Counts the tunnels it opened and the requests it refused with 407.
async fn auth_proxy(expected: String) -> (String, Arc<AtomicU32>, Arc<AtomicU32>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (opened, refused) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let (o, r) = (opened.clone(), refused.clone());
    tokio::spawn(async move {
        while let Ok((mut agent, _)) = listener.accept().await {
            let (expected, o, r) = (expected.clone(), o.clone(), r.clone());
            tokio::spawn(async move {
                let Ok((head, _)) = huxley_agent_proto::tunnel::read_head(&mut agent).await else {
                    return;
                };
                let target = head.split(' ').nth(1).unwrap_or_default().to_owned();
                let authorized = head.lines().any(|l| {
                    l.split_once(':').is_some_and(|(k, v)| {
                        k.eq_ignore_ascii_case("proxy-authorization") && v.trim() == expected
                    })
                });
                if !authorized {
                    r.fetch_add(1, Ordering::Relaxed);
                    let _ = agent
                        .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"corp\"\r\n\r\n")
                        .await;
                    return;
                }
                let Ok(mut gateway) = TcpStream::connect(&target).await else {
                    return;
                };
                o.fetch_add(1, Ordering::Relaxed);
                let _ = agent
                    .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                    .await;
                let _ = tokio::io::copy_bidirectional(&mut agent, &mut gateway).await;
            });
        }
    });
    (address, opened, refused)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agent_enrols_through_a_proxy_that_wants_a_password() {
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let stop = CancellationToken::new();
    let (gateway_address, ca_pem) = gateway(&pools, &stop).await;
    let (token_id, secret) = token(&pools, org, 1).await;
    let expected = huxley_agent::proxy::basic("huxley agent", "s3cret:pw");
    let (proxy, opened, refused) = auth_proxy(expected).await;

    // Wrong credentials: refused, and the agent moves on.
    let tls = huxley_agent_proto::tls::client_config(&ca_pem, None).unwrap();
    let wrong = client::Proxy {
        address: proxy.clone(),
        authorization: Some(huxley_agent::proxy::basic("huxley agent", "nope")),
        system: false,
    };
    assert!(
        client::connect_via(&gateway_address, "localhost", tls, &[Route::Proxy(wrong)])
            .await
            .is_err()
    );
    assert_eq!(refused.load(Ordering::Relaxed), 1);

    // The right ones from agent.toml, with no other way to the gateway.
    let dir = tempfile::tempdir().unwrap();
    start(
        config(
            dir.path(),
            &gateway_address,
            &ca_pem,
            &secret,
            &format!(
                "proxy = \"{proxy}\"\nproxy_username = \"huxley agent\"\nproxy_password = \"s3cret:pw\"\n\
                 direct = false\nsystem_proxy = false"
            ),
            "",
        ),
        &stop,
    );
    wait_for("the agent to enrol through the proxy", || {
        device_by_host(&pools, token_id, None)
    })
    .await;
    assert!(opened.load(Ordering::Relaxed) >= 1);
    assert_eq!(refused.load(Ordering::Relaxed), 1, "it sent the password");
    stop.cancel();
}

/// Through a real proxy (sc-300): Squid with Basic authentication
/// (`tests/proxies/squid.sh`). A wrong password gets Squid's `407`; a relay
/// that can reach the gateway only through Squid enrols through it, and
/// forwards an agent's tunnel through it too, so both the network
/// process's and the relay process's `CONNECT`s go through a real proxy.
/// Opt-in: `HUXLEY_TEST_SQUID=host:port`; with
/// `HUXLEY_REQUIRE_SQUID_TESTS=1` (CI) a missing Squid fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn through_a_real_squid_proxy() {
    let Ok(squid) = std::env::var("HUXLEY_TEST_SQUID") else {
        assert!(
            std::env::var_os("HUXLEY_REQUIRE_SQUID_TESTS").is_none(),
            "HUXLEY_TEST_SQUID isn't set (start Squid with tests/proxies/squid.sh)"
        );
        eprintln!("HUXLEY_TEST_SQUID not set: skipped");
        return;
    };
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let stop = CancellationToken::new();
    let (gateway_address, ca_pem) = gateway(&pools, &stop).await;
    let (token_id, secret) = token(&pools, org, 2).await;

    let tls = huxley_agent_proto::tls::client_config(&ca_pem, None).unwrap();
    let wrong = client::Proxy {
        address: squid.clone(),
        authorization: Some(huxley_agent::proxy::basic("huxley", "nope")),
        system: false,
    };
    let refused = client::connect_via(&gateway_address, "localhost", tls, &[Route::Proxy(wrong)])
        .await
        .map(drop)
        .expect_err("Squid refuses a wrong password");
    assert!(format!("{refused:?}").contains("407"), "{refused:?}");

    let through_squid = format!(
        "proxy = \"{squid}\"\nproxy_username = \"huxley\"\nproxy_password = \"squid-test-pw\"\n\
         direct = false\nsystem_proxy = false"
    );
    let relay_listen = free_port().await;
    let relay_dir = tempfile::tempdir().unwrap();
    start(
        config(
            relay_dir.path(),
            &gateway_address,
            &ca_pem,
            &secret,
            &through_squid,
            &format!("[relay]\nlisten = \"{relay_listen}\"\nidle_timeout_secs = 30"),
        ),
        &stop,
    );
    let relay = wait_for("the relay to enrol through Squid", || {
        device_by_host(&pools, token_id, None)
    })
    .await;
    approve(&pools, relay).await;
    wait_for("the relay to check in through Squid", || async {
        sqlx::query_scalar::<_, bool>(
            "SELECT enabled FROM agent_relays WHERE device_id = $1 AND listening",
        )
        .bind(relay)
        .fetch_optional(&pools.owner)
        .await
        .unwrap()
        .filter(|on| *on)
    })
    .await;

    let agent_dir = tempfile::tempdir().unwrap();
    start(
        config(
            agent_dir.path(),
            &gateway_address,
            &ca_pem,
            &secret,
            &format!("relays = [\"{relay_listen}\"]\ndirect = false\nsystem_proxy = false"),
            "",
        ),
        &stop,
    );
    let agent = wait_for("the agent to enrol through the relay and Squid", || {
        device_by_host(&pools, token_id, Some(relay))
    })
    .await;
    approve(&pools, agent).await;
    let via: Uuid = wait_for("the agent to check in through the relay", || async {
        sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT via_relay_id FROM agent_devices WHERE id = $1",
        )
        .bind(agent)
        .fetch_one(&pools.owner)
        .await
        .unwrap()
    })
    .await;
    assert_eq!(via, relay);
    stop.cancel();
}

/// Through Squid with Kerberos (sc-300): `negotiate_kerberos_auth` and a
/// throwaway MIT KDC (`tests/proxies/squid-kerberos.sh`, which prints the
/// environment: the client keytab and `HUXLEY_TEST_SQUID_KERBEROS`). A
/// relay's only route is the proxy, which its network and relay processes
/// authenticate to with their default Kerberos credentials; an agent
/// behind the relay gets through too. A configured username and password
/// get a ticket of their own (sc-320). Opt-in: it needs MIT Kerberos on the
/// host; CI runs it in the "Agent proxy interop" workflow.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // one story: direct, as a relay, behind it
async fn through_squid_with_kerberos() {
    let Ok(squid) = std::env::var("HUXLEY_TEST_SQUID_KERBEROS") else {
        eprintln!("HUXLEY_TEST_SQUID_KERBEROS not set: skipped");
        return;
    };
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let stop = CancellationToken::new();
    let (gateway_address, ca_pem) = gateway(&pools, &stop).await;
    let (token_id, secret) = token(&pools, org, 2).await;

    // Without Kerberos, Squid says what it wants.
    let tls = huxley_agent_proto::tls::client_config(&ca_pem, None).unwrap();
    let plain = Route::Proxy(client::Proxy::configured(squid.as_str()));
    let refused = client::connect_via(
        &gateway_address,
        "localhost",
        tls.clone(),
        std::slice::from_ref(&plain),
    )
    .await
    .map(drop)
    .expect_err("Squid wants Kerberos");
    assert!(format!("{refused:?}").contains("Negotiate"), "{refused:?}");
    // With the platform's Kerberos (GSSAPI's default credentials), a TLS
    // connection to the gateway through it.
    let auth: Arc<dyn huxley_agent_proto::proxy_auth::ProxyAuth> =
        Arc::new(huxley_agent::proxy_auth::SystemAuth::new(None));
    if let Err(e) = client::connect_via_with(
        &gateway_address,
        "localhost",
        tls,
        std::slice::from_ref(&plain),
        Some(auth),
    )
    .await
    {
        panic!("through Squid with Kerberos: {e:?}");
    }
    with_a_kerberos_password(&gateway_address, &ca_pem, &plain).await;

    // A relay whose only route is Squid: its network process and its
    // relay process both authenticate with Kerberos.
    let relay_listen = free_port().await;
    let dir = tempfile::tempdir().unwrap();
    start(
        config(
            dir.path(),
            &gateway_address,
            &ca_pem,
            &secret,
            &format!("proxy = \"{squid}\"\ndirect = false\nsystem_proxy = false"),
            &format!("[relay]\nlisten = \"{relay_listen}\"\nidle_timeout_secs = 30"),
        ),
        &stop,
    );
    let agent = wait_for("the agent to enrol through Squid with Kerberos", || {
        device_by_host(&pools, token_id, None)
    })
    .await;
    approve(&pools, agent).await;
    wait_for(
        "the agent to check in through Squid with Kerberos",
        || async {
            sqlx::query_scalar::<_, Option<time::OffsetDateTime>>(
                "SELECT last_seen_at FROM agent_devices WHERE id = $1 AND status::text = 'active'",
            )
            .bind(agent)
            .fetch_optional(&pools.owner)
            .await
            .unwrap()
            .flatten()
        },
    )
    .await;
    wait_for("the relay to switch on", || async {
        sqlx::query_scalar::<_, bool>(
            "SELECT enabled FROM agent_relays WHERE device_id = $1 AND listening",
        )
        .bind(agent)
        .fetch_optional(&pools.owner)
        .await
        .unwrap()
        .filter(|on| *on)
    })
    .await;

    // An agent whose only route is the relay: the relay process's tunnel
    // to the gateway goes through Squid with Kerberos.
    let behind_dir = tempfile::tempdir().unwrap();
    start(
        config(
            behind_dir.path(),
            &gateway_address,
            &ca_pem,
            &secret,
            &format!("relays = [\"{relay_listen}\"]\ndirect = false\nsystem_proxy = false"),
            "",
        ),
        &stop,
    );
    let behind = wait_for("the agent to enrol through the relay", || {
        device_by_host(&pools, token_id, Some(agent))
    })
    .await;
    approve(&pools, behind).await;
    let via: Uuid = wait_for("the agent to check in through the relay", || async {
        sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT via_relay_id FROM agent_devices WHERE id = $1",
        )
        .bind(behind)
        .fetch_one(&pools.owner)
        .await
        .unwrap()
    })
    .await;
    assert_eq!(via, agent);
    stop.cancel();
}

/// Through Squid with Kerberos as the configured account (sc-320): a
/// ticket from its password, where GSSAPI takes one. A wrong password is
/// refused, though the default credentials (the keytab) would do. CI sets
/// `HUXLEY_REQUIRE_KERBEROS_PASSWORD`, where MIT Kerberos can.
async fn with_a_kerberos_password(gateway_address: &str, ca_pem: &str, plain: &Route) {
    let tls = || huxley_agent_proto::tls::client_config(ca_pem, None).unwrap();
    assert!(
        huxley_agent_gss::password_supported()
            || std::env::var_os("HUXLEY_REQUIRE_KERBEROS_PASSWORD").is_none(),
        "this GSSAPI library can't take a password"
    );
    if huxley_agent_gss::password_supported() {
        let as_alice = |password: &str| {
            Arc::new(huxley_agent::proxy_auth::SystemAuth::new(Some(
                huxley_agent::config::ProxyCredentials {
                    username: "alice@test.local".into(),
                    password: password.into(),
                },
            ))) as Arc<dyn huxley_agent_proto::proxy_auth::ProxyAuth>
        };
        let wrong = client::connect_via_with(
            gateway_address,
            "localhost",
            tls(),
            std::slice::from_ref(plain),
            Some(as_alice("nope")),
        )
        .await
        .map(drop)
        .expect_err("a wrong password gets no ticket");
        assert!(
            format!("{wrong:?}").contains("Kerberos as alice@TEST.LOCAL"),
            "{wrong:?}"
        );
        if let Err(e) = client::connect_via_with(
            gateway_address,
            "localhost",
            tls(),
            std::slice::from_ref(plain),
            Some(as_alice("alice-s3cret")),
        )
        .await
        {
            panic!("through Squid with Kerberos and a password: {e:?}");
        }
    }
}
