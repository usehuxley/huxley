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

mod support;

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
        .with_storage(huxley_storage::Storage::memory())
        .with_mailer(mailer)
        .with_portal_url(Some("https://portal.example.com".into()));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "portal", "signing", "contracts", "sales"] {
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
        self.run_of(org, None, spec).await
    }

    /// A test run of `spec`, as `workflow`'s draft when given.
    async fn run_of(
        &self,
        org: Uuid,
        workflow: Option<Uuid>,
        spec: &str,
    ) -> (RunStatus, Option<Json>, Option<Json>) {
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
                    workflow_id: workflow,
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

impl Harness {
    /// A sent quote at `org`, with no contact.
    async fn sent_quote(&self, org: Uuid) -> Uuid {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let input = serde_json::from_value(json!({
            "title": "Laptops",
            "lines": [{ "name": "Laptop", "quantity": 2, "unitCost": "800", "unitPrice": "1000" }]
        }))
        .unwrap();
        let q = huxley_sales::quotes::create(&mut tx, &ctx, org, &input)
            .await
            .unwrap();
        huxley_sales::quotes::send(&mut tx, &ctx, q.id, q.version, true)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        q.id
    }

    async fn agreement(&self, org: Uuid) -> Uuid {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let input = serde_json::from_value(json!({
            "name": "Managed services 2027", "kind": "managed", "status": "draft",
            "startsOn": "2027-01-01", "monthlyMinutes": 600
        }))
        .unwrap();
        let a = huxley_contracts::agreements::create(&mut tx, &ctx, org, &input)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        a.id
    }
}

/// `core.sign.send` with a `source`: a quote or agreement at the run's
/// organization or below, sent as its PDF with a signature block for each
/// signer; one elsewhere isn't found.
#[tokio::test]
async fn workflows_send_quotes_and_agreements() {
    let Some(h) = harness().await else {
        return;
    };
    let quote = h.sent_quote(h.client).await;
    let agreement = h.agreement(h.client).await;
    let (status, outputs, error) = h
        .run(
            h.provider,
            &format!(
                r#"  steps:
    - id: quote
      type: core.sign.send
      with:
        source: {{ quote: "{quote}" }}
        recipients: [{{ name: Pat Client, email: pat@acme.example }}]
        message: Please sign to go ahead.
    - id: agreement
      type: core.sign.send
      with:
        source: {{ agreement: "{agreement}" }}
        recipients:
          - {{ name: Pat Client, email: pat@acme.example }}
          - {{ name: Sam Provider, email: sam@msp.example, step: 2 }}
          - {{ name: Finance, email: finance@acme.example, cc: true }}
        send: false
  outputs:
    quote: "{{{{ steps.quote.output.status }}}}"
    quote_kind: "{{{{ steps.quote.output.sourceKind }}}}"
    quote_fields: "{{{{ steps.quote.output.fields | length }}}}"
    quote_message: "{{{{ steps.quote.output.message }}}}"
    agreement: "{{{{ steps.agreement.output.status }}}}"
    agreement_org: "{{{{ steps.agreement.output.orgId }}}}"
    agreement_fields: "{{{{ steps.agreement.output.fields | length }}}}"
    agreement_people: "{{{{ steps.agreement.output.recipients | length }}}}"
"#
            ),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let out = outputs.unwrap();
    assert_eq!(out["quote"], "sent", "{out}");
    assert_eq!(out["quote_kind"], "quote");
    assert_eq!(out["quote_fields"].to_string().trim_matches('"'), "3");
    assert_eq!(out["quote_message"], "Please sign to go ahead.");
    assert_eq!(out["agreement"], "draft");
    assert_eq!(out["agreement_org"], h.client.to_string());
    // Two signers, a block each; the copy signs nothing.
    assert_eq!(out["agreement_fields"].to_string().trim_matches('"'), "6");
    assert_eq!(out["agreement_people"].to_string().trim_matches('"'), "3");

    // A quote with no contact and no one named can't be sent; another
    // provider's quote isn't there; a source and a template don't mix.
    let elsewhere = h.sent_quote(h.other).await;
    for (with, kind) in [
        (format!(r#"{{ source: {{ quote: "{quote}" }} }}"#), "input"),
        (
            format!(
                r#"{{ source: {{ quote: "{elsewhere}" }}, recipients: [{{ name: A, email: a@b.example }}] }}"#
            ),
            "not_found",
        ),
        (
            format!(r#"{{ source: {{ quote: "{quote}" }}, template_id: "{quote}", roles: {{}} }}"#),
            "input",
        ),
        (
            format!(r#"{{ source: {{ invoice: "{quote}" }} }}"#),
            "input",
        ),
    ] {
        let (status, _, error) = h
            .run(
                h.client,
                &format!(
                    "  steps:\n    - id: send\n      type: core.sign.send\n      with: {with}\n"
                ),
            )
            .await;
        assert_eq!(status, RunStatus::Failed, "{with}");
        assert_eq!(error.unwrap()["kind"], kind, "{with}");
    }
}

/// A person, active, by email.
async fn person(h: &Harness, email: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, $2)")
        .bind(id)
        .bind(email)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    id
}

const FINISHED: &str =
    include_str!("../../huxley-packs/builtin/signing/workflows/notify-envelope-finished.yaml");

/// An envelope a workflow sends has no person behind it: how it ends goes
/// to the workflow's owner (whoever created it), else the client's account
/// manager (at the nearest organization up with one), else its
/// administrators. The Signing pack's workflow tells them, on the event
/// the sweep raises when it expires.
#[tokio::test]
#[allow(clippy::too_many_lines)] // one envelope per fallback, in turn
async fn workflow_envelopes_tell_the_workflow_owner_or_account_team() {
    let Some(h) = harness().await else {
        return;
    };
    let wendy = person(&h, "wendy@msp.example").await;
    let manager = person(&h, "manager@msp.example").await;
    let admin = person(&h, "admin@msp.example").await;
    let workflow = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO workflows (id, org_id, key, name, draft, created_by) \
         VALUES ($1, $2, 'send-agreement', 'Send agreement', '{}', $3)",
    )
    .bind(workflow)
    .bind(h.provider)
    .bind(wendy)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let sweeper = huxley_sign::sweep::Sweeper {
        db: h.pools.app.clone(),
        storage: huxley_storage::Storage::memory(),
        crypto: huxley_crypto::Crypto::new(h.pools.app.clone(), huxley_crypto::testing::key_ring()),
        mailer: huxley_email::Mailer::disabled(),
        portal_url: None,
    };
    // Sends an agreement from the workflow and lets it expire: who's told.
    let expire = async || {
        let agreement = h.agreement(h.client).await;
        let (status, outputs, error) = h
            .run_of(
                h.provider,
                Some(workflow),
                &format!(
                    r#"  steps:
    - id: send
      type: core.sign.send
      with:
        source: {{ agreement: "{agreement}" }}
        recipients: [{{ name: Pat Client, email: pat@acme.example }}]
  outputs:
    id: "{{{{ steps.send.output.id }}}}"
"#
                ),
            )
            .await;
        assert_eq!(status, RunStatus::Succeeded, "{error:?}");
        let envelope: Uuid = outputs.unwrap()["id"].as_str().unwrap().parse().unwrap();
        sqlx::query(
            "UPDATE sign_envelopes SET expires_at = now() - interval '1 minute' WHERE id = $1",
        )
        .bind(envelope)
        .execute(&h.pools.owner)
        .await
        .unwrap();
        huxley_sign::sweep::once(&sweeper).await.unwrap();
        assert!(
            support::on_latest_event(&h.engine, &h.pools.owner, h.client, FINISHED, envelope).await,
            "it expired"
        );
        let told: Vec<(Uuid, String, String)> = sqlx::query_as(
            "DELETE FROM notifications WHERE kind = 'envelope.finished' RETURNING user_id, title, body",
        )
        .fetch_all(&h.pools.owner)
        .await
        .unwrap();
        told
    };
    let told = expire().await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].0, wendy);
    assert!(told[0].1.starts_with("Expired: "), "{told:?}");
    assert_eq!(
        told[0].2,
        "It expired before everyone signed it. Make a copy to send it again."
    );

    // The owner gone: the account manager on the provider's team (above
    // the client).
    sqlx::query("UPDATE users SET status = 'disabled' WHERE id = $1")
        .bind(wendy)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO crm_account_team (id, org_id, user_id, role_id) \
         SELECT $1, $2, $3, id FROM crm_team_roles WHERE name = 'Account Manager'",
    )
    .bind(Uuid::now_v7())
    .bind(h.provider)
    .bind(manager)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let told: Vec<Uuid> = expire().await.into_iter().map(|t| t.0).collect();
    assert_eq!(told, vec![manager]);

    // The only account manager disabled: the provider's administrators
    // (sc-348; a disabled manager used to stop the fallback, so nobody was
    // told). Then no account manager at all: the administrators too.
    sqlx::query("UPDATE users SET status = 'disabled' WHERE id = $1")
        .bind(manager)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id, inherit) \
         SELECT $1, $2, id, $3, true FROM roles WHERE key = 'admin'",
    )
    .bind(Uuid::now_v7())
    .bind(admin)
    .bind(h.provider)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let told: Vec<Uuid> = expire().await.into_iter().map(|t| t.0).collect();
    assert_eq!(told, vec![admin]);
    sqlx::query("DELETE FROM crm_account_team")
        .execute(&h.pools.owner)
        .await
        .unwrap();
    let told: Vec<Uuid> = expire().await.into_iter().map(|t| t.0).collect();
    assert_eq!(told, vec![admin]);
}
