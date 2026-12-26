//! The runner CA rotates (ADR-120, PQ3): a new CA takes over issuing, the
//! old one stays trusted while runners learn the new one from their
//! renewals, and the gateway picks up each change without a restart.

use std::time::Duration;

use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_runners::ca;
use huxley_runners::gateway::{self, ClientTls, Gateway, TlsSource};
use huxley_runners::proto::{HeartbeatRequest, RenewRequest};
use huxley_runners::registry;
use tokio_util::sync::CancellationToken;

struct Harness {
    db: IsolatedDb,
    crypto: Crypto,
    endpoint: String,
    stop: CancellationToken,
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

/// How often the test gateway refreshes.
const CHECK: Duration = Duration::from_millis(200);

async fn harness() -> Option<Harness> {
    let db = isolated("runners_ca").await?;
    ensure_root(&db.pools).await;
    let crypto = Crypto::new(db.pools.app.clone(), huxley_crypto::testing::key_ring());
    let hosts = vec!["localhost".to_owned()];
    let tls = gateway::tls(&db.pools.app, &crypto, &hosts, None)
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = CancellationToken::new();
    let engine = huxley_engine::Engine::new(db.pools.app.clone(), crypto.clone());
    let server = Gateway::new(db.pools.app.clone(), crypto.clone(), engine);
    let source = TlsSource {
        db: db.pools.app.clone(),
        crypto: crypto.clone(),
        hosts,
        extra_ca_pem: None,
    };
    let token = stop.clone();
    tokio::spawn(async move {
        gateway::serve_refreshing(server, listener, tls, source, CHECK, token).await
    });
    Some(Harness {
        db,
        crypto,
        endpoint: format!("https://localhost:{port}"),
        stop,
    })
}

/// A runner's files: what it trusts, its certificate and key.
#[allow(clippy::struct_field_names)]
#[derive(Clone)]
struct Runner {
    ca_pem: String,
    cert_pem: String,
    key_pem: String,
}

impl Harness {
    async fn sql(&self, sql: &str) {
        let mut tx = begin_scoped(&self.db.pools.app, &OrgScope::System)
            .await
            .unwrap();
        sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    async fn rotate(&self, retire_previous: bool) {
        let mut tx = begin_scoped(&self.db.pools.app, &OrgScope::System)
            .await
            .unwrap();
        registry::rotate(
            &mut tx,
            &RequestContext::system(Via::System),
            &self.crypto,
            retire_previous,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    async fn cas(&self) -> usize {
        let mut tx = begin_scoped(&self.db.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let n = registry::list_cas(&mut tx).await.unwrap().len();
        tx.commit().await.unwrap();
        n
    }

    async fn enrol(&self, name: &str) -> Runner {
        let mut tx = begin_scoped(&self.db.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let ctx = RequestContext::system(Via::System);
        let (token, _) = registry::create_enrollment(&mut tx, &ctx, name)
            .await
            .unwrap();
        let (key_pem, csr) = ca::runner_key_and_csr().unwrap();
        let enrolled = registry::enroll(&mut tx, &self.crypto, &token, &csr)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        Runner {
            ca_pem: enrolled.ca_pem,
            cert_pem: enrolled.certificate_pem,
            key_pem,
        }
    }

    async fn heartbeat(&self, runner: &Runner) -> Result<(), String> {
        let tls = ClientTls {
            ca_pem: runner.ca_pem.clone(),
            cert_pem: runner.cert_pem.clone(),
            key_pem: runner.key_pem.clone(),
            domain: "localhost".into(),
        };
        let mut client = gateway::connect(&self.endpoint, &tls)
            .await
            .map_err(|e| format!("connect: {e:?}"))?;
        client
            .heartbeat(HeartbeatRequest {
                languages: vec![],
                version: "test".into(),
            })
            .await
            .map(|_| ())
            .map_err(|s| format!("{:?}: {}", s.code(), s.message()))
    }

    /// Renews as the runner does: new key, new certificate, new CA bundle.
    /// Tries again when the connection drops: switching to new TLS settings
    /// closes connections the old server had just taken (runners reconnect
    /// on their own), and the gateway switches up to [`CHECK`] after each
    /// change the test makes.
    async fn renew(&self, runner: &Runner) -> Runner {
        let mut last = String::new();
        for _ in 0..50 {
            match self.try_renew(runner).await {
                Ok(renewed) => return renewed,
                Err(e) => last = e,
            }
            tokio::time::sleep(CHECK).await;
        }
        panic!("renewal never worked: {last}");
    }

    async fn try_renew(&self, runner: &Runner) -> Result<Runner, String> {
        let tls = ClientTls {
            ca_pem: runner.ca_pem.clone(),
            cert_pem: runner.cert_pem.clone(),
            key_pem: runner.key_pem.clone(),
            domain: "localhost".into(),
        };
        let mut client = gateway::connect(&self.endpoint, &tls)
            .await
            .map_err(|e| format!("connect: {e:?}"))?;
        let (key_pem, csr_pem) = ca::runner_key_and_csr().unwrap();
        let renewed = client
            .renew(RenewRequest { csr_pem })
            .await
            .map_err(|s| format!("{:?}: {}", s.code(), s.message()))?
            .into_inner();
        Ok(Runner {
            ca_pem: renewed.ca_pem,
            cert_pem: renewed.certificate_pem,
            key_pem,
        })
    }

    /// Waits until `runner` gets the expected outcome (the gateway
    /// refreshes every [`CHECK`]).
    async fn until(&self, runner: &Runner, ok: bool) {
        for _ in 0..50 {
            if self.heartbeat(runner).await.is_ok() == ok {
                return;
            }
            tokio::time::sleep(CHECK).await;
        }
        panic!(
            "heartbeat never became {}: {:?}",
            if ok { "ok" } else { "refused" },
            self.heartbeat(runner).await
        );
    }
}

fn certs(bundle: &str) -> usize {
    bundle.matches("BEGIN CERTIFICATE").count()
}

#[tokio::test]
async fn a_rotated_ca_takes_over_without_stranding_runners() {
    let Some(h) = harness().await else { return };
    let first = h.enrol("runner-1").await;
    assert_eq!(certs(&first.ca_pem), 1);
    h.heartbeat(&first).await.unwrap();

    // A new CA: it issues from now on, and the gateway trusts both.
    h.rotate(false).await;
    let renewed = h.renew(&first).await;
    assert_eq!(certs(&renewed.ca_pem), 2, "runners learn the new CA");
    h.until(&renewed, true).await;
    // The gateway's own certificate still comes from the old CA, so a
    // runner that hasn't renewed yet still trusts it.
    let late = h.enrol("runner-2").await;
    let not_renewed = Runner {
        ca_pem: first.ca_pem.clone(),
        ..late
    };
    h.until(&not_renewed, true).await;

    // Close to the old CA's end, the gateway's certificate moves to the
    // new one: runners with the new bundle follow; one with only the old
    // CA can't verify the gateway any more.
    h.sql(
        "UPDATE runner_ca SET retire_at = now() + interval '30 days' \
          WHERE created_at = (SELECT min(created_at) FROM runner_ca)",
    )
    .await;
    h.until(&not_renewed, false).await;
    h.until(&renewed, true).await;

    // Once it's retired, the old CA isn't trusted or handed out.
    h.sql(
        "UPDATE runner_ca SET retire_at = now() \
          WHERE created_at = (SELECT min(created_at) FROM runner_ca)",
    )
    .await;
    let again = h.renew(&renewed).await;
    assert_eq!(certs(&again.ca_pem), 1);
    h.until(&again, true).await;
}

#[tokio::test]
async fn retiring_previous_cas_cuts_their_runners_off() {
    let Some(h) = harness().await else { return };
    let runner = h.enrol("runner-1").await;
    h.heartbeat(&runner).await.unwrap();
    h.rotate(true).await;
    // Its certificate came from a CA the gateway no longer trusts, and the
    // gateway's certificate from one it doesn't know.
    h.until(&runner, false).await;
    let fresh = h.enrol("runner-2").await;
    assert_eq!(certs(&fresh.ca_pem), 1);
    h.until(&fresh, true).await;
}

#[tokio::test]
async fn the_ca_rotates_by_itself_after_a_year() {
    let Some(h) = harness().await else { return };
    let runner = h.enrol("runner-1").await;
    assert_eq!(h.cas().await, 1);
    // Not due yet: nothing changes.
    let renewed = h.renew(&runner).await;
    assert_eq!(h.cas().await, 1);
    // A year on, the next renewal (or gateway check) makes a new one.
    h.sql("UPDATE runner_ca SET created_at = created_at - interval '366 days'")
        .await;
    let rotated = h.renew(&renewed).await;
    assert_eq!(h.cas().await, 2);
    assert_eq!(certs(&rotated.ca_pem), 2);
    h.until(&rotated, true).await;
    // CAs made before rotation existed, good for ten years, rotate too.
    let mut tx = begin_scoped(&h.db.pools.app, &OrgScope::System)
        .await
        .unwrap();
    let list = registry::list_cas(&mut tx).await.unwrap();
    tx.commit().await.unwrap();
    let old = &list[1];
    let until = old.retire_at.unwrap();
    let year = time::OffsetDateTime::now_utc() + time::Duration::days(registry::OVERLAP_DAYS);
    assert!((until - year).abs() < time::Duration::minutes(5));
}
