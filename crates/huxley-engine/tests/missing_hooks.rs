//! sc-333 slice 6: the hooks workflows were missing, against a real
//! PostgreSQL. Module steps run at a client organization (module
//! settings live on the top one, outside a client run's scope), and the
//! built-in packs that use them run as shipped.
#![allow(clippy::too_many_lines, clippy::needless_pass_by_value)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, RunStatus, StartRun};
use serde_json::{Value as Json, json};
use uuid::Uuid;

/// A built-in pack's workflow, as shipped.
fn shipped(pack: &str, workflow: &str) -> Json {
    let bytes = huxley_packs::builtin::bytes(&format!("huxley/{pack}"))
        .unwrap_or_else(|| panic!("no pack {pack}"));
    let pack = huxley_packs::Pack::read(bytes).unwrap();
    let text = pack
        .text(&format!("workflows/{workflow}.yaml"))
        .unwrap_or_else(|| panic!("no workflow {workflow}"));
    serde_json::to_value(huxley_hwf::parse_yaml(text).unwrap()).unwrap()
}

/// A workflow of one step, `kind` with `with`, whose outputs are the
/// step's output.
fn one_step(kind: &str, with: Json) -> Json {
    json!({
        "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
        "metadata": { "key": "t", "name": "T" },
        "spec": { "steps": [{ "id": "s", "type": kind, "with": with }],
                  "outputs": { "out": "{{ steps.s.output }}" } },
    })
}

struct H {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    outbox: Arc<Mutex<Vec<huxley_email::Email>>>,
    root: Uuid,
    /// A client below the top organization.
    client: Uuid,
    /// A client elsewhere: not below `client`.
    other: Uuid,
}

impl H {
    /// Runs `document` at `org` to the end: its status, outputs and error.
    async fn run(
        &self,
        org: Uuid,
        document: Json,
        trigger: Json,
        inputs: Json,
    ) -> (RunStatus, Json, Option<Json>) {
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
                    trigger_type: "event".into(),
                    trigger,
                    inputs,
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            self.engine.drain("missing-hooks", 50).await.unwrap();
            let (status, outputs, error): (RunStatus, Option<Json>, Option<Json>) =
                sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if status.is_finished() {
                return (status, outputs.unwrap_or_default(), error);
            }
            assert!(Instant::now() < deadline, "run didn't finish");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Runs one step at `org`: its output, or the run's error.
    async fn step(&self, org: Uuid, kind: &str, with: Json) -> Result<Json, Json> {
        // Boxed: a run's future is big, and the test's own holds it.
        let (status, out, error) =
            Box::pin(self.run(org, one_step(kind, with), json!({}), json!({}))).await;
        if status == RunStatus::Succeeded {
            Ok(out["out"].clone())
        } else {
            Err(error.unwrap_or_default())
        }
    }

    /// The latest `event` about `subject`: its trigger (as the event
    /// dispatcher gives it) and payload.
    async fn event(&self, event: &str, subject: Uuid) -> (Uuid, Json, Json) {
        let (org, payload): (Option<Uuid>, Json) = sqlx::query_as(
            "SELECT org_id, payload FROM events_outbox WHERE event_type = $1 AND subject_id = $2 \
              ORDER BY occurred_at DESC, id DESC LIMIT 1",
        )
        .bind(event)
        .bind(subject)
        .fetch_one(&self.pools.owner)
        .await
        .unwrap_or_else(|e| panic!("no {event} about {subject}: {e}"));
        let trigger =
            json!({ "type": event, "org_id": org, "subject_id": subject, "payload": payload });
        (org.unwrap_or(self.root), trigger, payload)
    }

    /// Who's been emailed so far (and forgets them).
    fn emailed(&self) -> Vec<(String, String)> {
        let mut sent = self.outbox.lock().unwrap();
        sent.drain(..).map(|e| (e.to, e.subject)).collect()
    }

    /// A contact at `org`, with a portal account in `role` if given.
    async fn contact(&self, org: Uuid, name: &str, role: Option<&str>) -> Uuid {
        let contact = Uuid::now_v7();
        let email = format!("{}@example.com", name.to_lowercase());
        sqlx::query(
            "INSERT INTO crm_contacts (id, org_id, first_name, last_name, email) VALUES ($1, $2, $3, 'Test', $4)",
        )
        .bind(contact)
        .bind(org)
        .bind(name)
        .bind(&email)
        .execute(&self.pools.owner)
        .await
        .unwrap();
        if let Some(role) = role {
            sqlx::query(
                "INSERT INTO portal_accounts (id, contact_id, org_id, email, role, status) \
                 VALUES ($1, $2, $3, $4, $5, 'active')",
            )
            .bind(Uuid::now_v7())
            .bind(contact)
            .bind(org)
            .bind(&email)
            .bind(role)
            .execute(&self.pools.owner)
            .await
            .unwrap();
        }
        contact
    }

    /// Turns `module` on or off.
    async fn module(&self, module: &str, on: bool) {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        huxley_modules::set_enabled(&mut tx, &ctx, module, on, true)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
}

async fn harness(name: &str, modules: &[&str]) -> Option<H> {
    let db = isolated(name).await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in modules {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, true)
            .await
            .unwrap();
    }
    let org = async |tx: &mut sqlx::PgConnection, parent, kind, name: &str| {
        huxley_orgs::create(tx, &ctx, parent, kind, &unique(name))
            .await
            .unwrap()
            .id
    };
    let provider = org(&mut tx, root, huxley_orgs::OrgKind::Provider, "MSP").await;
    let client = org(&mut tx, provider, huxley_orgs::OrgKind::Client, "Acme").await;
    let other = org(&mut tx, provider, huxley_orgs::OrgKind::Client, "Elsewhere").await;
    tx.commit().await.unwrap();
    let (mailer, outbox) = huxley_email::Mailer::memory();
    let engine = Engine::new(
        pools.app.clone(),
        huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring()),
    )
    .with_storage(huxley_storage::Storage::memory())
    .with_mailer(mailer)
    .with_portal_url(Some("https://portal.example.com".into()));
    Some(H {
        _db: db,
        pools,
        engine,
        outbox,
        root,
        client,
        other,
    })
}

// ---- 6a: client compliance requests ----

#[tokio::test]
async fn compliance_requests_reach_the_client() {
    let Some(h) = harness("hooks_grc", &["crm", "portal", "grc"]).await else {
        return;
    };
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let control = huxley_grc::controls::create(
        &mut tx,
        &ctx,
        &serde_json::from_value(json!({ "ref": unique("BK"), "name": "Backups" })).unwrap(),
    )
    .await
    .unwrap();
    let program = huxley_grc::programs::create(
        &mut tx,
        &ctx,
        &serde_json::from_value(json!({ "orgId": h.client, "name": "Cyber Essentials" })).unwrap(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let pat = h.contact(h.client, "Pat", Some("client_user")).await;
    h.contact(h.client, "Ann", Some("client_approver")).await;
    h.contact(h.client, "Cy", Some("client_admin")).await;
    let elsewhere = h.contact(h.other, "Ola", None).await;

    // core.contact.get, at the client; not for a contact elsewhere.
    let got = h
        .step(h.client, "core.contact.get", json!({ "contact_id": pat }))
        .await
        .unwrap();
    assert_eq!(got["email"], "pat@example.com", "{got}");
    assert_eq!(got["name"], "Pat Test");
    let err = h
        .step(
            h.client,
            "core.contact.get",
            json!({ "contact_id": elsewhere }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "not_found", "{err}");

    // Asking for evidence from a client run: anyone can answer, so the
    // pack emails the client approvers and admins.
    let request = h
        .step(
            h.client,
            "core.grc.request_evidence",
            json!({ "program_id": program.id, "control_id": control.control.id, "title": "Backup report",
                    "instructions": "Last month's.", "due_on": "2099-01-31" }),
        )
        .await
        .unwrap();
    assert_eq!(request["title"], "Backup report", "{request}");
    let (org, trigger, payload) = h.event("evidence.requested", program.id).await;
    assert_eq!(org, h.client);
    assert_eq!(payload["programName"], "Cyber Essentials");
    assert_eq!(payload["instructions"], "Last month's.");
    let email = shipped("compliance-requests", "email-evidence-request");
    let (status, _, error) = h.run(org, email.clone(), trigger, payload).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let sent = h.emailed();
    let to: Vec<&str> = sent.iter().map(|(to, _)| to.as_str()).collect();
    assert_eq!(to, ["ann@example.com", "cy@example.com"]);
    assert_eq!(sent[0].1, "Evidence requested: Backup report");

    // For a named contact, only them.
    h.step(
        h.client,
        "core.grc.request_evidence",
        json!({ "program_id": program.id, "control_id": control.control.id, "title": "Training",
                "contact_id": pat }),
    )
    .await
    .unwrap();
    let (org, trigger, payload) = h.event("evidence.requested", program.id).await;
    let (status, _, error) = h.run(org, email, trigger, payload).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        h.emailed(),
        [(
            "pat@example.com".to_owned(),
            "Evidence requested: Training".to_owned()
        )]
    );

    // core.email can't write to a contact outside the run's organization.
    let err = h
        .step(
            h.client,
            "core.email",
            json!({ "to": format!("contact:{elsewhere}"), "subject": "Hi", "text": "Hello" }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "not_found", "{err}");

    // A program elsewhere isn't there for this client's run.
    let err = h
        .step(
            h.other,
            "core.grc.request_evidence",
            json!({ "program_id": program.id, "control_id": control.control.id, "title": "X" }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "not_found", "{err}");

    // Every shipped workflow of the pack reads.
    for workflow in [
        "notify-evidence-submitted",
        "email-signoff-request",
        "email-risk-acceptance",
        "notify-risk-declined",
        "email-attestation-request",
    ] {
        shipped("compliance-requests", workflow);
    }

    // With Compliance off, the request steps say so.
    h.module("grc", false).await;
    let err = h
        .step(
            h.client,
            "core.grc.request_signoff",
            json!({ "program_id": program.id }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "module_disabled", "{err}");
}

// ---- 6b: sales and storefront ----

#[tokio::test]
async fn workflows_make_and_change_sales_records() {
    let Some(h) = harness("hooks_sales", &["crm", "sales"]).await else {
        return;
    };
    // Leads: what's given changes, the rest stays.
    let lead = h
        .step(
            h.client,
            "core.lead.create",
            json!({ "company_name": "Globex", "email": "hank@globex.example", "source": "" }),
        )
        .await
        .unwrap();
    assert_eq!(lead["status"], "new", "{lead}");
    assert_eq!(lead["orgId"], json!(h.client));
    let lead = h
        .step(
            h.client,
            "core.lead.update",
            json!({ "lead_id": lead["id"], "phone": "555-0100", "status": "working" }),
        )
        .await
        .unwrap();
    assert_eq!(lead["companyName"], "Globex", "{lead}");
    assert_eq!(lead["email"], "hank@globex.example");
    assert_eq!(lead["phone"], "555-0100");
    assert_eq!(lead["status"], "working");

    // Opportunities: made, changed and moved by stage name.
    let opportunity = h
        .step(
            h.client,
            "core.opportunity.create",
            json!({ "name": "Managed backup", "amount": 1200, "close_date": "2099-06-30" }),
        )
        .await
        .unwrap();
    let id = opportunity["id"].clone();
    let opportunity = h
        .step(
            h.client,
            "core.opportunity.update",
            json!({ "opportunity_id": id, "recurring": "250", "probability": 40 }),
        )
        .await
        .unwrap();
    assert_eq!(opportunity["name"], "Managed backup", "{opportunity}");
    assert_eq!(opportunity["amount"], "1200");
    assert_eq!(opportunity["recurring"], "250");
    assert_eq!(opportunity["probability"], 40);
    let won: String = sqlx::query_scalar(
        "SELECT name FROM sales_stages WHERE kind = 'won' ORDER BY position LIMIT 1",
    )
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    let opportunity = h
        .step(
            h.client,
            "core.opportunity.move",
            json!({ "opportunity_id": id, "stage": won.to_uppercase() }),
        )
        .await
        .unwrap();
    assert_eq!(opportunity["status"], "won", "{opportunity}");

    // An activity on it, and a quote for it with a line.
    let task = h
        .step(
            h.client,
            "core.sales.activity.create",
            json!({ "kind": "task", "subject": "Send the contract", "opportunity_id": id,
                    "due_at": "2099-01-01T09:00:00Z" }),
        )
        .await
        .unwrap();
    assert_eq!(task["kind"], "task", "{task}");
    let quote = h
        .step(
            h.client,
            "core.quote.create_draft",
            json!({ "title": "Backup", "opportunity_id": id,
                    "lines": [{ "name": "Backup seat", "quantity": 10, "unit_price": "5", "billing": "monthly" }] }),
        )
        .await
        .unwrap();
    assert_eq!(quote["status"], "draft", "{quote}");
    assert_eq!(quote["orgId"], json!(h.client));
    let read = h
        .step(
            h.client,
            "core.quote.get",
            json!({ "quote_id": quote["id"] }),
        )
        .await
        .unwrap();
    assert_eq!(read["lines"].as_array().unwrap().len(), 1, "{read}");

    // Follow-ups: a sent quote expiring in a week comes up.
    sqlx::query(
        "UPDATE sales_quotes SET status = 'sent', valid_until = current_date + 7 WHERE id = $1",
    )
    .bind(quote["id"].as_str().unwrap().parse::<Uuid>().unwrap())
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let found = h
        .step(h.client, "core.sales.follow_ups", json!({}))
        .await
        .unwrap();
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["follow_ups"][0]["kind"], "quote_expiring");
    let (status, _, error) = h
        .run(
            h.root,
            shipped("sales-notifications", "follow-ups-daily"),
            json!({}),
            json!({ "days": 7 }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");

    // Another client's opportunity isn't there for this client's run.
    let err = h
        .step(
            h.other,
            "core.opportunity.update",
            json!({ "opportunity_id": id, "name": "Mine now" }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "not_found", "{err}");

    h.module("sales", false).await;
    let err = h
        .step(h.client, "core.lead.create", json!({ "company_name": "X" }))
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "module_disabled", "{err}");
}

// ---- 6c: billing, expenses and agreements ----

#[tokio::test]
async fn finance_steps_work_from_a_client_run() {
    let Some(h) = harness(
        "hooks_finance",
        &["crm", "servicedesk", "contracts", "billing", "expenses"],
    )
    .await
    else {
        return;
    };
    // An agreement at the client: announced, read, and its usage.
    let today = time::OffsetDateTime::now_utc().date();
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let input: huxley_contracts::agreements::AgreementInput = serde_json::from_value(json!({
        "name": "Managed services", "kind": "time_materials", "status": "active",
        "startsOn": (today - time::Duration::days(30)).to_string(),
    }))
    .unwrap();
    let agreement = huxley_contracts::agreements::create(&mut tx, &ctx, h.client, &input)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_, _, payload) = h.event("contract.created", agreement.id).await;
    assert_eq!(payload["name"], "Managed services");
    let got = h
        .step(
            h.client,
            "core.contract.get",
            json!({ "agreement_id": agreement.id }),
        )
        .await
        .unwrap();
    assert_eq!(got["name"], "Managed services", "{got}");
    let usage = h
        .step(
            h.client,
            "core.contract.usage",
            json!({ "agreement_id": agreement.id }),
        )
        .await
        .unwrap();
    assert_eq!(usage["coveredMinutes"], 0, "{usage}");
    let err = h
        .step(
            h.other,
            "core.contract.get",
            json!({ "agreement_id": agreement.id }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "not_found", "{err}");

    // A draft invoice at the client: it can go for review, but not to
    // accounting until it's approved.
    let invoice = Uuid::now_v7();
    sqlx::query("INSERT INTO billing_invoices (id, org_id) VALUES ($1, $2)")
        .bind(invoice)
        .bind(h.client)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO billing_invoice_lines (id, invoice_id, org_id, position, kind, description, quantity, unit_price) \
         VALUES ($1, $2, $3, 0, 'time', 'Support', 2, 100)",
    )
    .bind(Uuid::now_v7())
    .bind(invoice)
    .bind(h.client)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    h.step(
        h.client,
        "core.invoice.submit_for_review",
        json!({ "invoice_id": invoice }),
    )
    .await
    .unwrap();
    let err = h
        .step(
            h.client,
            "core.invoice.request_sync",
            json!({ "invoice_id": invoice }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "conflict", "{err}");

    // A billing run with nothing to bill: announced all the same.
    let run = h
        .step(h.client, "core.billing.run", json!({}))
        .await
        .unwrap();
    assert_eq!(run["invoices"], 0, "{run}");
    let run_id: Uuid = run["id"].as_str().unwrap().parse().unwrap();
    let (_, _, payload) = h.event("billing_run.completed", run_id).await;
    assert_eq!(payload["invoices"], 0);

    // Card charges, imported for the client's MSP… once.
    let rows = json!({ "rows": [{ "posted_on": "2099-01-02", "description": "Taxi", "amount": "12.50",
                                   "currency": "USD", "external_id": "bank-1" }] });
    let imported = h
        .step(
            h.client,
            "core.expense.import_card_transactions",
            rows.clone(),
        )
        .await
        .unwrap();
    assert_eq!(imported["imported"], 1, "{imported}");
    let again = h
        .step(h.client, "core.expense.import_card_transactions", rows)
        .await
        .unwrap();
    assert_eq!(again["skipped"], 1, "{again}");

    // Team leads, not the person.
    let (ann, lead) = (Uuid::now_v7(), Uuid::now_v7());
    for (id, name) in [(ann, "Ann"), (lead, "Lee")] {
        sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(format!("{}@example.com", id.simple()))
            .bind(name)
            .execute(&h.pools.owner)
            .await
            .unwrap();
    }
    let team = Uuid::now_v7();
    sqlx::query("INSERT INTO teams (id, name) VALUES ($1, $2)")
        .bind(team)
        .bind(unique("Field"))
        .execute(&h.pools.owner)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO team_members (team_id, user_id, lead) VALUES ($1, $2, true), ($1, $3, true)",
    )
    .bind(team)
    .bind(ann)
    .bind(lead)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let leads = h
        .step(h.client, "core.team.leads", json!({ "user_id": ann }))
        .await
        .unwrap();
    assert_eq!(
        leads["recipients"],
        json!([format!("user:{lead}")]),
        "{leads}"
    );

    h.module("billing", false).await;
    let err = h
        .step(h.client, "core.billing.run", json!({}))
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "module_disabled", "{err}");
}

// ---- 6d: marketing ----

#[tokio::test]
async fn marketing_steps_only_ever_opt_out() {
    let Some(h) = harness("hooks_marketing", &["crm", "marketing"]).await else {
        return;
    };
    let ada = h.contact(h.client, "Ada", None).await;
    sqlx::query("UPDATE crm_contacts SET email = $2 WHERE id = $1")
        .bind(ada)
        .bind(format!("{}@example.com", ada.simple()))
        .execute(&h.pools.owner)
        .await
        .unwrap();

    // A campaign at the MSP; a client run can't add one there.
    let campaign = h
        .step(
            h.root,
            "core.campaign.create",
            json!({ "name": "Spring webinar", "kind": "webinar" }),
        )
        .await
        .unwrap();
    assert_eq!(campaign["status"], "planned", "{campaign}");
    let campaign_id: Uuid = campaign["id"].as_str().unwrap().parse().unwrap();
    let err = h
        .step(h.client, "core.campaign.create", json!({ "name": "Nope" }))
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "input", "{err}");
    let active = h
        .step(
            h.root,
            "core.campaign.update_status",
            json!({ "campaign_id": campaign_id, "status": "active" }),
        )
        .await
        .unwrap();
    assert_eq!(active["status"], "active", "{active}");
    let err = h
        .step(
            h.client,
            "core.campaign.update_status",
            json!({ "campaign_id": campaign_id, "status": "completed" }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "not_found", "{err}");

    // A static list at the MSP: Ada on and off it.
    let list = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO marketing_lists (id, org_id, name, kind) VALUES ($1, $2, $3, 'static')",
    )
    .bind(list)
    .bind(h.root)
    .bind(unique("Newsletter"))
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let added = h
        .step(
            h.root,
            "core.marketing.add_to_list",
            json!({ "list_id": list, "contact_ids": [ada] }),
        )
        .await
        .unwrap();
    assert_eq!(added["added"], 1, "{added}");
    let removed = h
        .step(
            h.root,
            "core.marketing.remove_from_list",
            json!({ "list_id": list, "contact_ids": ada }),
        )
        .await
        .unwrap();
    assert_eq!(removed["removed"], 1, "{removed}");

    // An email scheduled for later, and who it went to (no one yet).
    h.step(
        h.root,
        "core.marketing.add_to_campaign",
        json!({ "campaign_id": campaign_id, "contact_ids": ada }),
    )
    .await
    .unwrap();
    let email = h
        .step(
            h.root,
            "core.marketing.schedule_email",
            json!({ "campaign_id": campaign_id, "subject": "Joining link", "body": "Hi there",
                    "at": (time::OffsetDateTime::now_utc() + time::Duration::days(30))
                        .format(&time::format_description::well_known::Rfc3339).unwrap() }),
        )
        .await
        .unwrap();
    assert_eq!(email["status"], "scheduled", "{email}");
    let recipients = h
        .step(
            h.root,
            "core.marketing.email_recipients",
            json!({ "email_id": email["id"], "opened": false }),
        )
        .await
        .unwrap();
    assert_eq!(recipients["total"], 0, "{recipients}");

    // Opting out, from a client run: recorded as the workflow's, and
    // announced. There's no way to opt back in from a workflow.
    let out = h
        .step(
            h.client,
            "core.marketing.opt_out",
            json!({ "contact_ids": [ada], "note": "Asked on a ticket" }),
        )
        .await
        .unwrap();
    assert_eq!(out["opted_out"], 1, "{out}");
    let (_, _, payload) = h.event("marketing.consent.changed", ada).await;
    assert_eq!(payload["status"], "opted_out");
    assert_eq!(payload["source"], "workflow");
    let again = h
        .step(
            h.client,
            "core.marketing.opt_out",
            json!({ "contact_ids": ada }),
        )
        .await
        .unwrap();
    assert_eq!(again["already"], 1, "{again}");
    let err = h
        .step(
            h.other,
            "core.marketing.opt_out",
            json!({ "contact_ids": ada }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "not_found", "{err}");
    // The step has no status to give: a document that tries is invalid.
    assert!(
        serde_json::from_value::<huxley_hwf::Step>(json!({
            "id": "in", "type": "core.marketing.opt_out",
            "with": { "contact_ids": ada, "status": "opted_in" },
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<huxley_hwf::Step>(json!({
            "id": "out", "type": "core.marketing.opt_out", "with": { "contact_ids": ada },
        }))
        .is_ok()
    );

    h.module("marketing", false).await;
    let err = h
        .step(
            h.client,
            "core.marketing.opt_out",
            json!({ "contact_ids": ada }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "module_disabled", "{err}");
}

// ---- 6e: vendors, secret requests, devices, signing, health ----

#[tokio::test]
async fn platform_steps_keep_their_limits() {
    let Some(h) = harness(
        "hooks_platform",
        &["crm", "inventory", "secret_links", "cx"],
    )
    .await
    else {
        return;
    };
    let provider: Uuid = sqlx::query_scalar("SELECT parent_id FROM organizations WHERE id = $1")
        .bind(h.client)
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();

    // Vendors: added and updated at the provider, never from a client run.
    let added = h
        .step(
            provider,
            "core.vendor.upsert",
            json!({ "name": "Contoso Supplies", "email": "orders@contoso.example", "client_id": h.client }),
        )
        .await
        .unwrap();
    assert_eq!(added["created"], true, "{added}");
    let vendor: Uuid = added["vendor"]["id"].as_str().unwrap().parse().unwrap();
    let changed = h
        .step(
            provider,
            "core.vendor.upsert",
            json!({ "name": "contoso supplies", "phone": "555-0100" }),
        )
        .await
        .unwrap();
    assert_eq!(changed["created"], false, "{changed}");
    assert_eq!(changed["vendor"]["id"], vendor.to_string());
    assert_eq!(
        changed["vendor"]["email"], "orders@contoso.example",
        "{changed}"
    );
    assert_eq!(changed["vendor"]["phone"], "555-0100", "{changed}");
    let err = h
        .step(h.client, "core.vendor.upsert", json!({ "name": "Nope" }))
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "input", "{err}");
    let (_, _, created) = h.event("vendor.created", vendor).await;
    assert_eq!(created["name"], "Contoso Supplies", "{created}");
    let (_, _, used) = h.event("vendor.client_added", vendor).await;
    assert_eq!(used["clientId"], h.client.to_string(), "{used}");
    // The client sees the vendor it uses; the other client doesn't.
    let found = h
        .step(
            h.client,
            "core.vendor.find",
            json!({ "name": "CONTOSO SUPPLIES" }),
        )
        .await
        .unwrap();
    assert_eq!(found["vendor"]["id"], vendor.to_string(), "{found}");
    let found = h
        .step(h.other, "core.vendor.find", json!({ "q": "contoso" }))
        .await
        .unwrap();
    assert_eq!(found["vendors"], json!([]), "{found}");

    // A secret request from a client run: made, its link sealed (a
    // workflow's outputs can't carry it), and never tied to a vault item.
    let mut ask = one_step(
        "core.secret_request.create",
        json!({ "message": "The Wi-Fi password", "label": "Wi-Fi", "expires_in": "72h" }),
    );
    ask["spec"].as_object_mut().unwrap().remove("outputs");
    let (status, _, error) = h.run(h.client, ask, json!({}), json!({})).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let (request, org, vault): (Uuid, Uuid, Option<Uuid>) = sqlx::query_as(
        "SELECT id, org_id, vault_item_id FROM secret_requests ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!((org, vault), (h.client, None));
    let (output, tainted): (Option<Json>, bool) = sqlx::query_as(
        "SELECT output, output_tainted FROM step_runs WHERE step_key = 's' \
          AND step_type = 'core.secret_request.create' ORDER BY started_at DESC LIMIT 1",
    )
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(output, Some(Json::String(huxley_expr::REDACTED.into())));
    assert!(tainted);
    let (_, _, asked) = h.event("secret_request.created", request).await;
    assert_eq!(asked["label"], "Wi-Fi", "{asked}");
    assert!(
        asked.get("token").is_none() && !asked.to_string().contains("/r/"),
        "{asked}"
    );
    // Not for an organization outside the run's.
    let err = h
        .step(
            h.client,
            "core.secret_request.create",
            json!({ "message": "x", "org_id": h.other }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "input", "{err}");
    // There's no step that approves a device or saves an answer.
    for kind in [
        "core.agent.approve_device",
        "core.secret_request.save",
        "core.secret_request.reveal",
    ] {
        let step = json!({ "id": "s", "type": kind, "with": {} });
        assert!(
            serde_json::from_value::<huxley_hwf::Step>(step).is_err(),
            "{kind}"
        );
    }

    // Devices: quarantined, then revoked, from the client's run; never one
    // elsewhere.
    let device = Uuid::now_v7();
    let elsewhere = Uuid::now_v7();
    for (id, org) in [(device, h.client), (elsewhere, h.other)] {
        sqlx::query(
            "INSERT INTO agent_devices (id, org_id, status, hostname, os, kem_public, kem_fingerprint, identity_key_hash, last_seen_at) \
             VALUES ($1, $2, 'active', 'pc-01', 'windows', '\\x00', 'kem', '\\x00', now() - interval '2 hours')",
        )
        .bind(id)
        .bind(org)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    }
    let unseen = h
        .step(
            h.client,
            "core.agent.list_devices",
            json!({ "offline_minutes": 60 }),
        )
        .await
        .unwrap();
    assert_eq!(unseen["devices"].as_array().unwrap().len(), 1, "{unseen}");
    let recent = h
        .step(
            h.client,
            "core.agent.list_devices",
            json!({ "offline_minutes": 240 }),
        )
        .await
        .unwrap();
    assert_eq!(recent["devices"], json!([]), "{recent}");
    let held = h
        .step(
            h.client,
            "core.agent.quarantine_device",
            json!({ "device_id": device, "reason": "EDR alert" }),
        )
        .await
        .unwrap();
    assert_eq!(held["status"], "quarantined", "{held}");
    assert_eq!(held["statusReason"], "EDR alert", "{held}");
    let gone = h
        .step(
            h.client,
            "core.agent.revoke_device",
            json!({ "device_id": device }),
        )
        .await
        .unwrap();
    assert_eq!(gone["status"], "revoked", "{gone}");
    let err = h
        .step(
            h.client,
            "core.agent.revoke_device",
            json!({ "device_id": elsewhere }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "not_found", "{err}");

    // Signing is off: the reminder says so (after finding no envelope).
    let err = h
        .step(
            h.client,
            "core.sign.remind",
            json!({ "envelope_id": Uuid::now_v7() }),
        )
        .await
        .unwrap_err();
    assert!(
        err["kind"] == "not_found" || err["kind"] == "module_disabled",
        "{err}"
    );

    // Health with its own idea of declining.
    let scored = h
        .step(
            h.client,
            "core.health.compute",
            json!({ "decline_points": 5, "window_days": 14 }),
        )
        .await
        .unwrap();
    assert!(scored["companies"].is_number(), "{scored}");
    let err = h
        .step(
            h.client,
            "core.health.compute",
            json!({ "decline_points": 0 }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "input", "{err}");
}

// ---- 6f: stories, advisory, projects ----

#[tokio::test]
async fn work_steps_run_from_a_client_run() {
    let Some(h) = harness(
        "hooks_work",
        &["crm", "servicedesk", "projects", "development", "advisory"],
    )
    .await
    else {
        return;
    };

    // Stories: made at the client, found, read by number, commented on.
    let story = h
        .step(
            h.client,
            "core.story.create",
            json!({ "title": "Printer drops jobs", "story_type": "bug", "estimate": 3 }),
        )
        .await
        .unwrap();
    assert_eq!(story["storyType"], "bug", "{story}");
    let story_id: Uuid = story["id"].as_str().unwrap().parse().unwrap();
    let found = h
        .step(h.client, "core.story.find", json!({ "search": "printer" }))
        .await
        .unwrap();
    assert_eq!(found["stories"][0]["id"], story_id.to_string(), "{found}");
    let got = h
        .step(
            h.client,
            "core.story.get",
            json!({ "number": story["reference"] }),
        )
        .await
        .unwrap();
    assert_eq!(got["id"], story_id.to_string(), "{got}");
    let comment = h
        .step(
            h.client,
            "core.story.comment",
            json!({ "story_id": story_id, "body": "Seen on the 3rd floor too." }),
        )
        .await
        .unwrap();
    assert_eq!(comment["body"], "Seen on the 3rd floor too.", "{comment}");
    // Not a story elsewhere, nor one made there.
    let err = h
        .step(h.other, "core.story.get", json!({ "story_id": story_id }))
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "not_found", "{err}");
    let err = h
        .step(
            h.client,
            "core.story.create",
            json!({ "title": "x", "org_id": h.other }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "input", "{err}");

    // Projects: made, changed, a milestone reached.
    let project = h
        .step(
            h.client,
            "core.project.create",
            json!({ "name": "Office move", "start_on": "2027-01-04" }),
        )
        .await
        .unwrap();
    let project_id: Uuid = project["id"].as_str().unwrap().parse().unwrap();
    let milestone = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO prj_milestones (id, project_id, org_id, name, position) VALUES ($1, $2, $3, 'Cabling done', 0)",
    )
    .bind(milestone)
    .bind(project_id)
    .bind(h.client)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let changed = h
        .step(
            h.client,
            "core.project.update",
            json!({ "project_id": project_id, "status": "active", "budget_hours": 40 }),
        )
        .await
        .unwrap();
    assert_eq!(changed["status"], "active", "{changed}");
    assert_eq!(changed["name"], "Office move", "{changed}");
    let reached = h
        .step(
            h.client,
            "core.project.milestone",
            json!({ "project_id": project_id, "milestone": "cabling done" }),
        )
        .await
        .unwrap();
    assert!(
        reached["milestones"][0]["reachedAt"].is_string(),
        "{reached}"
    );
    let (_, _, event) = h.event("project.milestone_reached", project_id).await;
    assert_eq!(event["milestone"], "Cabling done", "{event}");
    let err = h
        .step(
            h.other,
            "core.project.get",
            json!({ "project_id": project_id }),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "not_found", "{err}");

    // Advisory: a review's owner changed, a recommendation made a ticket
    // (only once, and only when approved).
    let review = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO adv_business_reviews (id, org_id, template_id, title, period_start, period_end) \
         SELECT $1, $2, id, 'Q1 review', '2027-01-01', '2027-03-31' FROM adv_review_templates LIMIT 1",
    )
    .bind(review)
    .bind(h.client)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let updated = h
        .step(
            h.client,
            "core.advisory.review.update",
            json!({ "review_id": review, "summary": "A good quarter.", "due_on": "2027-04-10" }),
        )
        .await
        .unwrap();
    assert_eq!(updated["summary"], "A good quarter.", "{updated}");
    assert_eq!(updated["title"], "Q1 review", "{updated}");
    let rec = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO adv_recommendations (id, org_id, title, status) VALUES ($1, $2, 'Replace the firewall', 'proposed')",
    )
    .bind(rec)
    .bind(h.client)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let convert = json!({ "recommendation_id": rec, "into": "ticket" });
    let err = h
        .step(
            h.client,
            "core.advisory.recommendation.convert",
            convert.clone(),
        )
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "conflict", "{err}");
    sqlx::query("UPDATE adv_recommendations SET status = 'approved' WHERE id = $1")
        .bind(rec)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    let made = h
        .step(
            h.client,
            "core.advisory.recommendation.convert",
            convert.clone(),
        )
        .await
        .unwrap();
    assert_eq!(made["into"], "ticket", "{made}");
    let ticket: Option<Uuid> =
        sqlx::query_scalar("SELECT ticket_id FROM adv_recommendations WHERE id = $1")
            .bind(rec)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    assert_eq!(
        ticket.map(|t| t.to_string()),
        made["id"].as_str().map(str::to_owned)
    );
    let err = h
        .step(h.client, "core.advisory.recommendation.convert", convert)
        .await
        .unwrap_err();
    assert_eq!(err["kind"], "conflict", "{err}");
}
