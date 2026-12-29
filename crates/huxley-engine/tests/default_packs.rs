//! The built-in packs that react to module events by default (ADR-011):
//! certification and warranty reminders, agreement renewals, project
//! budget alerts, credit holds, low stock, knowledge reviews and failed
//! control tests, run as shipped against a real PostgreSQL. Also
//! `core.notify`'s `permission:<key>` recipients and the
//! `core.contract.*` steps.

use std::time::{Duration, Instant};

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, RunStatus, StartRun};
use serde_json::{Value as Json, json};
use uuid::Uuid;

/// Every built-in workflow parses and is valid.
#[test]
fn built_in_workflows_are_valid() {
    let mut checked = 0;
    for pack in huxley_packs::builtin::list() {
        for key in &pack.manifest.contents.workflows {
            let text = pack
                .text(&format!("workflows/{key}.yaml"))
                .unwrap_or_else(|| panic!("{}: workflows/{key}.yaml", pack.manifest.key));
            let workflow = huxley_hwf::parse_yaml(text)
                .unwrap_or_else(|e| panic!("{}/{key}: {e}", pack.manifest.key));
            let problems = huxley_hwf::validate(&workflow);
            assert!(
                problems.is_empty(),
                "{}/{key}: {problems:?}",
                pack.manifest.key
            );
            checked += 1;
        }
    }
    assert!(checked >= 50, "{checked}");
}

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

/// An inline workflow of `steps`.
fn inline(steps: &str) -> Json {
    let yaml = format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n  steps:\n{steps}"
    );
    serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap()
}

struct H {
    pools: TestPools,
    engine: Engine,
    root: Uuid,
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
                    trigger_type: if trigger.is_null() { "manual" } else { "event" }.into(),
                    trigger: if trigger.is_null() {
                        json!({})
                    } else {
                        trigger
                    },
                    inputs,
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            // Boxed: a drain's future is large.
            Box::pin(self.engine.drain("default-packs", 50))
                .await
                .unwrap();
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

    /// Runs `document` and expects it to succeed.
    async fn ok(&self, org: Uuid, document: Json, trigger: Json, inputs: Json) -> Json {
        let (status, outputs, error) = self.run(org, document, trigger, inputs).await;
        assert_eq!(status, RunStatus::Succeeded, "{error:?}");
        outputs
    }

    /// Runs a shipped event workflow on the latest `event` about `subject`,
    /// as the event dispatcher would: at the event's organization (or the
    /// root's, for org-less events), the payload as inputs.
    async fn on_event(&self, pack: &str, workflow: &str, event: &str, subject: Uuid) -> Json {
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
        Box::pin(self.ok(
            org.unwrap_or(self.root),
            shipped(pack, workflow),
            trigger,
            payload,
        ))
        .await
    }

    async fn org(&self, parent: Uuid, kind: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, $3::org_kind, $4, '')",
        )
        .bind(id)
        .bind(parent)
        .bind(kind)
        .bind(unique(kind))
        .execute(&self.pools.owner)
        .await
        .unwrap();
        id
    }

    async fn user(&self, name: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(format!("{name}-{}@example.com", id.simple()))
            .bind(name)
            .execute(&self.pools.owner)
            .await
            .unwrap();
        id
    }

    /// A role of this test's own holding `permissions`, given to `user` at
    /// `org` (inherited below it).
    async fn grant(&self, user: Uuid, org: Uuid, permissions: &[&str]) {
        let role = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO roles (id, key, name, description, is_system, permissions) \
             VALUES ($1, $2, $2, '', false, $3)",
        )
        .bind(role)
        .bind(format!("t_{}", &role.simple().to_string()[20..]))
        .bind(
            permissions
                .iter()
                .map(|p| (*p).to_owned())
                .collect::<Vec<_>>(),
        )
        .execute(&self.pools.owner)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO role_assignments (id, user_id, role_id, org_id, inherit) VALUES ($1, $2, $3, $4, true)",
        )
        .bind(Uuid::now_v7())
        .bind(user)
        .bind(role)
        .bind(org)
        .execute(&self.pools.owner)
        .await
        .unwrap();
    }

    /// `user` is `org`'s account manager.
    async fn account_manager(&self, org: Uuid, user: Uuid) {
        sqlx::query(
            "INSERT INTO crm_account_team (id, org_id, user_id, role_id) \
             SELECT $1, $2, $3, id FROM crm_team_roles WHERE name = 'Account Manager'",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(user)
        .execute(&self.pools.owner)
        .await
        .unwrap();
    }

    /// The titles of the workflow notifications `user` has, oldest first.
    async fn told(&self, user: Uuid) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT title FROM notifications WHERE user_id = $1 AND kind = 'workflow.notification' \
              ORDER BY created_at, id",
        )
        .bind(user)
        .fetch_all(&self.pools.owner)
        .await
        .unwrap()
    }
}

async fn harness(name: &str) -> Option<(huxley_db::testing::IsolatedDb, H)> {
    let db = isolated(name).await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in [
        "crm",
        "servicedesk",
        "workforce",
        "cmdb",
        "contracts",
        "grc",
    ] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, true)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let engine = Engine::new(
        pools.app.clone(),
        huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring()),
    );
    Some((
        db,
        H {
            pools,
            engine,
            root,
        },
    ))
}

#[tokio::test]
async fn permission_recipients_are_the_holders_there() {
    let Some((_db, h)) = harness("default_packs_permission").await else {
        return;
    };
    let provider = h.org(h.root, "provider").await;
    let client = h.org(provider, "client").await;
    let other = h.org(provider, "client").await;
    let (above, elsewhere, without, gone) = (
        h.user("above").await,
        h.user("elsewhere").await,
        h.user("without").await,
        h.user("gone").await,
    );
    // Held at the provider (inherited to its clients), at another client
    // only, a role without it, and by someone disabled.
    h.grant(above, provider, &["kb:publish"]).await;
    h.grant(elsewhere, other, &["kb:publish"]).await;
    h.grant(without, provider, &["kb:read"]).await;
    h.grant(gone, provider, &["kb:publish"]).await;
    sqlx::query("UPDATE users SET status = 'disabled' WHERE id = $1")
        .bind(gone)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    h.ok(
        client,
        inline(
            "    - { id: tell, type: core.notify, with: { to: \"permission:kb:publish\", title: Waiting } }\n",
        ),
        Json::Null,
        json!({}),
    )
    .await;
    assert_eq!(h.told(above).await, ["Waiting"]);
    for nobody in [elsewhere, without, gone] {
        assert_eq!(h.told(nobody).await, Vec::<String>::new());
    }
    // An unknown permission is a mistake in the workflow.
    let (status, _, error) = h
        .run(
            client,
            inline("    - { id: tell, type: core.notify, with: { to: \"permission:kb:fly\", title: x } }\n"),
            Json::Null,
            json!({}),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "definition");
}

#[tokio::test]
async fn certification_reminders_reach_the_person_and_their_leads() {
    let Some((_db, h)) = harness("default_packs_certifications").await else {
        return;
    };
    let (tech, lead) = (h.user("Tess").await, h.user("Lee").await);
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let team = huxley_authz::teams::create(&mut tx, &ctx, &unique("Desk"), "")
        .await
        .unwrap();
    huxley_authz::teams::add_member(&mut tx, &ctx, team.id, lead, Some(true))
        .await
        .unwrap();
    huxley_authz::teams::add_member(&mut tx, &ctx, team.id, tech, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let cert = Uuid::now_v7();
    sqlx::query("INSERT INTO wf_certifications (id, vendor, name) VALUES ($1, 'CompTIA', $2)")
        .bind(cert)
        .bind(unique("Security+"))
        .execute(&h.pools.owner)
        .await
        .unwrap();
    let held = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO wf_user_certifications (id, user_id, certification_id, earned_on, expires_on) \
         VALUES ($1, $2, $3, current_date - 700, current_date + 20)",
    )
    .bind(held)
    .bind(tech)
    .bind(cert)
    .execute(&h.pools.owner)
    .await
    .unwrap();

    // Too far ahead for 10 days; within the default 30, once.
    let expiring = shipped("certification-reminders", "certification-expiring");
    let out = h
        .ok(
            h.root,
            inline("    - { id: find, type: core.workforce.expiring_certifications, with: { days: 10 } }\n  outputs:\n    n: \"{{ steps.find.output.certifications | length }}\"\n"),
            Json::Null,
            json!({}),
        )
        .await;
    assert_eq!(out["n"], 0, "{out}");
    let out = h.ok(h.root, expiring.clone(), Json::Null, json!({})).await;
    assert_eq!(out["reminded"], 1, "{out}");
    let mine = h.told(tech).await;
    assert!(mine[0].starts_with("Your CompTIA Security+"), "{mine:?}");
    assert!(h.told(lead).await[0].starts_with("Tess's CompTIA"));
    let out = h.ok(h.root, expiring, Json::Null, json!({})).await;
    assert_eq!(out["reminded"], 0, "{out}");

    // Expired: the sweep announces it, and the workflow tells both.
    sqlx::query("UPDATE wf_user_certifications SET expires_on = current_date - 1 WHERE id = $1")
        .bind(held)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    assert_eq!(
        huxley_workforce::requirements::sweep(&mut tx)
            .await
            .unwrap(),
        1
    );
    tx.commit().await.unwrap();
    h.on_event(
        "certification-reminders",
        "certification-expired",
        "certification.expired",
        tech,
    )
    .await;
    assert!(h.told(tech).await[1].contains("expired on"));
    assert!(h.told(lead).await[1].starts_with("Tess's CompTIA"));
}

#[tokio::test]
async fn warranty_reminders_reach_the_account_manager() {
    let Some((_db, h)) = harness("default_packs_warranties").await else {
        return;
    };
    let provider = h.org(h.root, "provider").await;
    let client = h.org(provider, "client").await;
    let (manager, admin) = (h.user("Ann").await, h.user("Adm").await);
    h.account_manager(client, manager).await;
    let asset = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO assets (id, org_id, type_id, name) \
         SELECT $1, $2, id, 'Laptop' FROM cmdb_asset_types ORDER BY created_at LIMIT 1",
    )
    .bind(asset)
    .bind(client)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO cmdb_warranties (id, asset_id, org_id, provider, reference, ends_on) \
         VALUES ($1, $2, $3, 'Dell', 'SVC-1', current_date + 45)",
    )
    .bind(Uuid::now_v7())
    .bind(asset)
    .bind(client)
    .execute(&h.pools.owner)
    .await
    .unwrap();

    let find = shipped("asset-warranties", "find-expiring-warranties");
    let out = h
        .ok(
            provider,
            inline("    - { id: find, type: core.asset.expiring_warranties, with: { days: 30 } }\n  outputs:\n    n: \"{{ steps.find.output.warranties | length }}\"\n"),
            Json::Null,
            json!({}),
        )
        .await;
    assert_eq!(out["n"], 0, "{out}");
    let out = h.ok(provider, find.clone(), Json::Null, json!({})).await;
    assert_eq!(out["announced"], 1, "{out}");
    let out = h.ok(provider, find, Json::Null, json!({})).await;
    assert_eq!(out["announced"], 0, "{out}");
    h.on_event(
        "asset-warranties",
        "warranty-expiring",
        "asset.warranty_expiring",
        asset,
    )
    .await;
    assert_eq!(
        h.told(manager).await,
        ["Laptop's warranty ends ".to_owned()
            + &(time::OffsetDateTime::now_utc().date() + time::Duration::days(45)).to_string()]
    );

    // Ended, without an account manager: the client's administrators.
    sqlx::query("DELETE FROM crm_account_team WHERE org_id = $1")
        .bind(client)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id, inherit) \
         SELECT $1, $2, id, $3, true FROM roles WHERE key = 'admin'",
    )
    .bind(Uuid::now_v7())
    .bind(admin)
    .bind(provider)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    sqlx::query("UPDATE cmdb_warranties SET ends_on = current_date - 1 WHERE asset_id = $1")
        .bind(asset)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    assert_eq!(huxley_cmdb::warranties::sweep(&mut tx).await.unwrap(), 1);
    tx.commit().await.unwrap();
    h.on_event(
        "asset-warranties",
        "warranty-expired",
        "asset.warranty_expired",
        asset,
    )
    .await;
    assert_eq!(h.told(admin).await, ["Laptop is out of warranty"]);
}

#[tokio::test]
async fn agreements_renew_and_change_from_workflows() {
    let Some((_db, h)) = harness("default_packs_agreements").await else {
        return;
    };
    let provider = h.org(h.root, "provider").await;
    let client = h.org(provider, "client").await;
    let (manager, contracts) = (h.user("Ann").await, h.user("Carl").await);
    h.grant(contracts, provider, &["agreement:manage"]).await;
    let today = time::OffsetDateTime::now_utc().date();
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let input: huxley_contracts::agreements::AgreementInput = serde_json::from_value(json!({
        "name": "Managed services", "kind": "time_materials", "status": "active",
        "startsOn": (today - time::Duration::days(365)).to_string(),
        "endsOn": (today + time::Duration::days(10)).to_string(), "renewalNoticeDays": 30,
    }))
    .unwrap();
    let agreement = huxley_contracts::agreements::create(&mut tx, &ctx, client, &input)
        .await
        .unwrap();
    // Due for renewal: no account manager yet, so whoever manages
    // agreements there is told.
    huxley_contracts::renewals::sweep(&mut tx, today)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    h.on_event(
        "contract-renewals",
        "renewal-due",
        "contract.renewal_due",
        agreement.id,
    )
    .await;
    let carl = h.told(contracts).await;
    assert!(carl[0].starts_with("Managed services ends"), "{carl:?}");

    // A term still running can't be rolled early.
    let renew = |extra: &str| {
        inline(&format!(
            "    - id: renew\n      type: core.contract.renew\n      with: {{ agreement_id: \"{}\"{extra} }}\n  outputs:\n    out: \"{{{{ steps.renew.output }}}}\"\n",
            agreement.id
        ))
    };
    let (status, _, error) = h.run(client, renew(""), Json::Null, json!({})).await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "conflict");

    // Its end date moved back (the term has ended), then renewed: the next
    // term runs from the day after, as long, and the account manager hears.
    h.account_manager(client, manager).await;
    let ended = (today - time::Duration::days(2)).to_string();
    let out = h
        .ok(
            client,
            inline(&format!(
                "    - id: change\n      type: core.contract.update\n      with: {{ agreement_id: \"{}\", ends_on: \"{ended}\", auto_renew: false, notes: Renewing }}\n  outputs:\n    out: \"{{{{ steps.change.output }}}}\"\n",
                agreement.id
            )),
            Json::Null,
            json!({}),
        )
        .await;
    assert_eq!(
        (out["out"]["endsOn"].clone(), out["out"]["notes"].clone()),
        (json!(ended), json!("Renewing"))
    );
    let out = h.ok(client, renew(""), Json::Null, json!({})).await;
    let starts = today - time::Duration::days(1);
    assert_eq!(out["out"]["startsOn"], json!(starts.to_string()));
    assert_eq!(
        out["out"]["endsOn"],
        json!((starts + time::Duration::days(363)).to_string()),
        "{out}"
    );
    h.on_event(
        "contract-renewals",
        "agreement-renewed",
        "contract.renewed",
        agreement.id,
    )
    .await;
    assert!(h.told(manager).await[0].starts_with("Managed services renewed"));

    // A bad status, and an agreement elsewhere, are refused.
    let (status, _, error) = h
        .run(
            client,
            inline(&format!(
                "    - {{ id: change, type: core.contract.update, with: {{ agreement_id: \"{}\", status: paused }} }}\n",
                agreement.id
            )),
            Json::Null,
            json!({}),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "input");
    let other = h.org(provider, "client").await;
    let (status, _, error) = h.run(other, renew(""), Json::Null, json!({})).await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "not_found");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn event_notices_reach_the_right_people() {
    let Some((_db, h)) = harness("default_packs_notices").await else {
        return;
    };
    let provider = h.org(h.root, "provider").await;
    let client = h.org(provider, "client").await;
    let (pm, pmo, am, biller, buyer, reviewer, author, owner) = (
        h.user("Pam").await,
        h.user("Pmo").await,
        h.user("Ann").await,
        h.user("Bill").await,
        h.user("Bea").await,
        h.user("Rev").await,
        h.user("Auth").await,
        h.user("Owen").await,
    );
    h.grant(pmo, provider, &["project:manage"]).await;
    h.grant(biller, provider, &["billing:write"]).await;
    h.grant(buyer, provider, &["procurement:write"]).await;
    h.grant(reviewer, provider, &["kb:publish"]).await;
    h.grant(author, provider, &["kb:publish"]).await;
    h.account_manager(client, am).await;
    let event = |kind: &str, subject: Uuid, payload: Json| json!({ "type": kind, "org_id": client, "subject_id": subject, "payload": payload });

    // Budget burn: the project's manager, or without one whoever manages
    // projects there.
    let project = Uuid::now_v7();
    let burn = |manager: Json| {
        json!({ "name": "Rollout", "threshold": 75, "percent": 76.4, "usedHours": 7.64,
                "budgetHours": 10, "projectId": project, "managerUserId": manager })
    };
    for manager in [json!(pm), Json::Null] {
        h.ok(
            client,
            shipped("project-budget-alerts", "budget-threshold"),
            event("project.budget_threshold", project, burn(manager.clone())),
            burn(manager),
        )
        .await;
    }
    assert_eq!(h.told(pm).await, ["Rollout has used 75% of its budget"]);
    assert_eq!(h.told(pmo).await, ["Rollout has used 75% of its budget"]);

    // A milestone, marked by the manager: not told about their own change.
    let reached =
        json!({ "name": "Rollout", "milestone": "Go-live", "managerUserId": pm, "actorId": pm });
    let out = h
        .ok(
            client,
            shipped("project-budget-alerts", "milestone-reached"),
            event("project.milestone_reached", project, reached.clone()),
            reached,
        )
        .await;
    assert_eq!(out["sent"], 0, "{out}");

    // Credit hold: the account manager and billing.
    let hold = json!({ "name": "Acme", "orgId": client, "balance": "1500", "overdue": "1200",
                       "reason": "an invoice is 45 days overdue" });
    h.ok(
        client,
        shipped("billing-credit-hold", "credit-hold"),
        event("company.credit_hold", client, hold.clone()),
        hold,
    )
    .await;
    assert_eq!(h.told(am).await, ["Acme is on credit hold"]);
    assert_eq!(h.told(biller).await, ["Acme is on credit hold"]);

    // Low stock: the buyers.
    let item = Uuid::now_v7();
    let low = json!({ "name": "SSD 1TB", "location": "Main", "available": "2", "reorderPoint": "3",
                      "reorderQty": "10", "link": format!("/inventory/items/{item}") });
    h.ok(
        provider,
        shipped("inventory-stock-alerts", "notify-low-stock"),
        event("stock.low", item, low.clone()),
        low,
    )
    .await;
    assert_eq!(h.told(buyer).await, ["SSD 1TB is low at Main"]);

    // Knowledge reviews: publishers but not the author; then the author
    // hears it was sent back.
    let article = Uuid::now_v7();
    let asked = json!({ "title": "VPN setup", "actorId": author, "requestedById": author,
                        "link": format!("/knowledge/{article}") });
    h.ok(
        client,
        shipped("knowledge-reviews", "review-requested"),
        event("kb.review_requested", article, asked.clone()),
        asked,
    )
    .await;
    assert_eq!(h.told(reviewer).await, ["Review requested: VPN setup"]);
    assert_eq!(h.told(author).await, Vec::<String>::new());
    let back = json!({ "title": "VPN setup", "actorId": reviewer, "requestedById": author,
                       "link": format!("/knowledge/{article}"), "change": { "comment": "Add screenshots" } });
    h.ok(
        client,
        shipped("knowledge-reviews", "review-rejected"),
        event("kb.review_rejected", article, back.clone()),
        back,
    )
    .await;
    assert_eq!(h.told(author).await, ["Changes requested: VPN setup"]);

    // Newly discovered devices: whoever may review them there.
    let found = Uuid::now_v7();
    let waiting = json!({ "scanId": found, "siteId": null, "new": 3, "deviceIds": [] });
    h.grant(reviewer, provider, &["discovery:review"]).await;
    h.ok(
        client,
        shipped("network-discovery", "notify-review"),
        event("discovery.review_needed", found, waiting.clone()),
        waiting,
    )
    .await;
    assert_eq!(
        h.told(reviewer).await,
        [
            "Review requested: VPN setup",
            "3 new devices found on the network"
        ]
    );

    // A failed control test (once its trigger is turned on): a ticket for
    // the client, and the program's owner told.
    let failed = json!({ "programId": Uuid::now_v7(), "programName": "Essential Eight", "controlRef": "E8-1",
                         "ownerId": owner, "test": "MFA on admins", "summary": "2 admins without MFA",
                         "link": "/compliance" });
    let out = h
        .ok(
            client,
            shipped("compliance-evidence", "control-failed"),
            event("control.failed", Uuid::now_v7(), failed.clone()),
            failed,
        )
        .await;
    let ticket: (Uuid, String) =
        sqlx::query_as("SELECT org_id, title FROM sd_tickets WHERE id = $1::text::uuid")
            .bind(out["ticket"].as_str().unwrap())
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    assert_eq!(
        ticket,
        (client, "Control E8-1 failed: MFA on admins".to_owned())
    );
    assert_eq!(
        h.told(owner).await,
        ["Essential Eight: E8-1 failed its test"]
    );
}

#[tokio::test]
async fn network_discovery_scans_nightly_and_tells_reviewers_about_missing_devices() {
    let Some((_db, h)) = harness("default_packs_discovery").await else {
        return;
    };
    let provider = h.org(h.root, "provider").await;
    let client = h.org(provider, "client").await;
    let reviewer = h.user("Rev").await;
    h.grant(reviewer, provider, &["discovery:review"]).await;

    // The nightly scan: nothing to do while no client is opted in, and a
    // profile with no ready collector doesn't stop the rest.
    sqlx::query(
        "INSERT INTO discovery_profiles (id, org_id, name, ranges) VALUES ($1, $2, 'Office', '{192.168.10.0/24}')",
    )
    .bind(Uuid::now_v7())
    .bind(client)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let scan = shipped("network-discovery", "scan-sites");
    let out = h.ok(provider, scan.clone(), Json::Null, json!({})).await;
    assert_eq!(out["profiles"], 0, "{out}");
    sqlx::query("INSERT INTO discovery_settings (org_id, enabled) VALUES ($1, true)")
        .bind(client)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    let out = h.ok(provider, scan, Json::Null, json!({})).await;
    assert_eq!(out["profiles"], 1, "{out}");

    // Missing devices: told once.
    sqlx::query(
        "INSERT INTO discovered_devices (id, org_id, status, display_name, last_seen) \
         VALUES ($1, $2, 'approved', 'Old printer', now() - interval '30 days')",
    )
    .bind(Uuid::now_v7())
    .bind(client)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let missing = shipped("network-discovery", "missing-devices");
    let out = h.ok(provider, missing.clone(), Json::Null, json!({})).await;
    assert_eq!(out["missing"], 1, "{out}");
    let out = h.ok(provider, missing, Json::Null, json!({})).await;
    assert_eq!(out["missing"], 0, "{out}");
    assert_eq!(
        h.told(reviewer).await,
        ["1 device hasn’t been seen on the network for 14 days"]
    );
}

#[tokio::test]
async fn access_maps_refresh_nightly_where_they_were_started() {
    let Some((_db, h)) = harness("default_packs_access_map").await else {
        return;
    };
    let provider = h.org(h.root, "provider").await;
    let started = h.org(provider, "client").await;
    let untouched = h.org(provider, "client").await;
    for org in [started, untouched] {
        sqlx::query(
            "INSERT INTO agent_devices (id, org_id, status, hostname, os, kem_public, kem_fingerprint, \
                identity_key_hash, ceiling) VALUES ($1, $2, 'active', 'desk', 'windows', '\\x00', 'kem', '\\x00', 'scripts')",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    }
    // Someone started the first client's map by hand.
    sqlx::query(
        "INSERT INTO grc_access_nodes (id, org_id, kind, name) VALUES ($1, $2, 'identity', 'Global admin')",
    )
    .bind(Uuid::now_v7())
    .bind(started)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let nodes = async |org: Uuid| -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM grc_access_nodes WHERE org_id = $1")
            .bind(org)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap()
    };

    let out = h
        .ok(
            provider,
            shipped("compliance-evidence", "access-map-sync"),
            Json::Null,
            json!({}),
        )
        .await;
    assert_eq!(out["synced"].to_string().trim_matches('"'), "1", "{out}");
    // The identity, Huxley, the agent and its device.
    assert_eq!(nodes(started).await, 4);
    assert_eq!(nodes(untouched).await, 0);

    // One organization, by id; one outside the run's isn't.
    let one = |org: Uuid| {
        inline(&format!(
            "    - {{ id: sync, type: core.grc.access_map_sync, with: {{ org_id: \"{org}\" }} }}\n"
        ))
    };
    h.ok(provider, one(untouched), Json::Null, json!({})).await;
    assert_eq!(nodes(untouched).await, 3);
    let (status, _, error) = h.run(started, one(untouched), Json::Null, json!({})).await;
    assert_eq!(status, RunStatus::Failed);
    assert!(error.unwrap().to_string().contains("org_id"));
}
