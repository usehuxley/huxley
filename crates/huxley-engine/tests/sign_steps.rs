//! Document signing steps (ADR-136): a workflow sends a template for
//! signature with its roles filled, reads the envelope back and voids it;
//! templates and envelopes outside the run's organization are out of
//! reach.

use std::time::{Duration, Instant};

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, RunStatus, StartRun};
use huxley_sign::envelopes::{Document, FieldKind};
use huxley_sign::pdf::PageSize;
use huxley_sign::templates::{self, TemplateField, TemplateInput, TemplateRole};
use serde_json::{Value as Json, json};
use uuid::Uuid;

struct Harness {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    outbox: std::sync::Arc<std::sync::Mutex<Vec<huxley_email::Email>>>,
    provider: Uuid,
    client: Uuid,
    other: Uuid,
}

async fn harness() -> Option<Harness> {
    let db = isolated("sign_steps").await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (mailer, outbox) = huxley_email::Mailer::memory();
    let engine = Engine::new(pools.app.clone(), crypto)
        .with_mailer(mailer)
        .with_portal_url(Some("https://portal.example.com".into()));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "portal", "signing"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let org = async |tx: &mut sqlx::PgConnection, parent, kind, name| {
        huxley_orgs::create(tx, &ctx, parent, kind, name)
            .await
            .unwrap()
            .id
    };
    let provider = org(&mut tx, root, huxley_orgs::OrgKind::Provider, "MSP").await;
    let client = org(&mut tx, provider, huxley_orgs::OrgKind::Client, "Acme").await;
    let other = org(&mut tx, root, huxley_orgs::OrgKind::Provider, "Elsewhere").await;
    tx.commit().await.unwrap();
    Some(Harness {
        _db: db,
        pools,
        engine,
        outbox,
        provider,
        client,
        other,
    })
}

impl Harness {
    /// A one-page template at `org` with a "client" role and its
    /// signature field.
    async fn template(&self, org: Uuid) -> Uuid {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let t = templates::create(
            &mut tx,
            &ctx,
            org,
            "Service agreement",
            &Document {
                name: "Service agreement.pdf".into(),
                key: format!("signing/documents/{}.pdf", Uuid::now_v7()),
                sha256: "0".repeat(64),
                pages: vec![PageSize {
                    width: 612.0,
                    height: 792.0,
                }],
                signed: false,
            },
        )
        .await
        .unwrap();
        templates::update(
            &mut tx,
            &ctx,
            t.id,
            TemplateInput {
                name: "Service agreement".into(),
                description: String::new(),
                roles: vec![TemplateRole {
                    key: "client".into(),
                    name: "Client".into(),
                    step: 1,
                    cc: false,
                }],
                fields: vec![TemplateField {
                    role: "client".into(),
                    kind: FieldKind::Signature,
                    page: 1,
                    x: 0.1,
                    y: 0.8,
                    width: 0.3,
                    height: 0.06,
                    required: true,
                    label: String::new(),
                }],
                title: String::new(),
                message: String::new(),
                require_code: false,
                reminder_days: None,
                expiry_days: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        t.id
    }

    async fn run(&self, org: Uuid, spec: &str) -> (RunStatus, Option<Json>, Option<Json>) {
        let yaml = format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n{spec}"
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
                    trigger: json!({}),
                    inputs: json!({}),
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.engine.drain("sign-steps", 50).await.unwrap();
            let (status, outputs, error): (RunStatus, Option<Json>, Option<Json>) =
                sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if status.is_finished() {
                return (status, outputs, error);
            }
            assert!(Instant::now() < deadline, "run didn't finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test]
async fn workflows_send_read_and_void_envelopes() {
    let Some(h) = harness().await else {
        return;
    };
    let template = h.template(h.provider).await;

    // Sent from the provider's workflow, for its client.
    let (status, outputs, error) = h
        .run(
            h.provider,
            &format!(
                r#"  steps:
    - id: send
      type: core.sign.send
      with:
        template_id: "{template}"
        org_id: "{client}"
        title: Welcome pack
        roles: {{ client: {{ name: Pat Client, email: pat@acme.example }} }}
    - id: get
      type: core.sign.get
      with: {{ envelope_id: "{{{{ steps.send.output.id }}}}" }}
    - id: void
      type: core.sign.void
      with: {{ envelope_id: "{{{{ steps.send.output.id }}}}", reason: Wrong pack }}
  outputs:
    sent: "{{{{ steps.send.output.status }}}}"
    read: "{{{{ steps.get.output.status }}}}"
    signer: "{{{{ steps.get.output.recipients[0].email }}}}"
    voided: "{{{{ steps.void.output.status }}}}"
"#,
                client = h.client
            ),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        outputs.unwrap(),
        json!({ "sent": "sent", "read": "sent", "signer": "pat@acme.example", "voided": "voided" })
    );
    // Pat was emailed a link, then told it was voided.
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    let to_pat = h
        .outbox
        .lock()
        .unwrap()
        .iter()
        .filter(|m| m.to == "pat@acme.example")
        .count();
    assert_eq!(to_pat, 2);

    // Not for an organization outside the run's; not another provider's template.
    let (status, _, error) = h
        .run(
            h.client,
            &format!(
                r#"  steps:
    - id: send
      type: core.sign.send
      with: {{ template_id: "{template}", org_id: "{other}", roles: {{ client: {{ name: A, email: a@b.example }} }} }}
"#,
                other = h.other
            ),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "input");
    let elsewhere = h.template(h.other).await;
    let (status, _, error) = h
        .run(
            h.client,
            &format!(
                r#"  steps:
    - id: send
      type: core.sign.send
      with: {{ template_id: "{elsewhere}", roles: {{ client: {{ name: A, email: a@b.example }} }} }}
"#
            ),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "not_found");

    // A missing role is the input's fault.
    let (status, _, error) = h
        .run(
            h.client,
            &format!(
                r#"  steps:
    - id: send
      type: core.sign.send
      with: {{ template_id: "{template}", roles: {{}}, send: false }}
"#
            ),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "input");
}
