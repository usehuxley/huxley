//! `core.announce` (ADR-135): an announcement to client contacts reaches
//! only the run's organization and those below it; staff only from the top.

use std::time::{Duration, Instant};

use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, EngineConfig, RunStatus, StartRun};
use huxley_orgs::OrgKind::{Client, Provider};
use serde_json::{Value as Json, json};
use uuid::Uuid;

struct World {
    pools: TestPools,
    engine: Engine,
    root: Uuid,
    north: Uuid,
    acme: Uuid,
    acme_site: Uuid,
    globex: Uuid,
}

/// Runs a workflow of one `core.announce` step with `with` at `org`.
async fn announce(w: &World, org: Uuid, with: &str) -> (Uuid, RunStatus, Json, Option<Json>) {
    let yaml = format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n  steps:\n    - id: tell\n      type: core.announce\n      with: {with}\n  outputs:\n    tell: \"{{{{ steps.tell.output }}}}\"\n"
    );
    let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    let id = w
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
        w.engine.drain("announce-steps", 50).await.unwrap();
        let row: (RunStatus, Option<Json>, Option<Json>) =
            sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                .bind(id)
                .fetch_one(&w.pools.owner)
                .await
                .unwrap();
        if row.0.is_finished() {
            return (id, row.0, row.1.unwrap_or_default()["tell"].clone(), row.2);
        }
        assert!(Instant::now() < deadline, "run didn't finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A contact at `org` with a portal account.
async fn contact(pools: &TestPools, org: Uuid, name: &str, role: &str) -> Uuid {
    let (contact, account) = (Uuid::now_v7(), Uuid::now_v7());
    let email = format!("{}@example.com", name.to_lowercase());
    sqlx::query("INSERT INTO crm_contacts (id, org_id, first_name, email) VALUES ($1, $2, $3, $4)")
        .bind(contact)
        .bind(org)
        .bind(name)
        .bind(&email)
        .execute(&pools.owner)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO portal_accounts (id, contact_id, org_id, email, role, status) \
         VALUES ($1, $2, $3, $4, $5, 'active')",
    )
    .bind(account)
    .bind(contact)
    .bind(org)
    .bind(&email)
    .bind(role)
    .execute(&pools.owner)
    .await
    .unwrap();
    account
}

/// Who got announcement `id`, by first name.
async fn reached(pools: &TestPools, id: &Json) -> Vec<String> {
    let id: Uuid = id.as_str().unwrap().parse().unwrap();
    sqlx::query_scalar(
        "SELECT c.first_name FROM portal_announcements p \
           JOIN portal_accounts a ON a.id = p.account_id \
           JOIN crm_contacts c ON c.id = a.contact_id \
          WHERE p.announcement_id = $1 ORDER BY c.first_name",
    )
    .bind(id)
    .fetch_all(&pools.owner)
    .await
    .unwrap()
}

/// Two providers, North (clients Acme, with a site, and Globex) and South
/// (client Initech), each client with portal contacts.
async fn world(pools: &TestPools) -> World {
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "portal"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let org = async |tx: &mut sqlx::PgConnection, parent: Uuid, kind, name: &str| {
        huxley_orgs::create(tx, &ctx, parent, kind, name)
            .await
            .unwrap()
            .id
    };
    let north = org(&mut tx, root, Provider, "North").await;
    let south = org(&mut tx, root, Provider, "South").await;
    let acme = org(&mut tx, north, Client, "Acme").await;
    let acme_site = org(&mut tx, acme, Client, "Acme Leeds").await;
    let globex = org(&mut tx, north, Client, "Globex").await;
    let initech = org(&mut tx, south, Client, "Initech").await;
    tx.commit().await.unwrap();
    contact(pools, acme, "Ada", "client_admin").await;
    contact(pools, acme, "Bo", "client_user").await;
    contact(pools, acme_site, "Lee", "client_user").await;
    contact(pools, globex, "Gil", "client_user").await;
    contact(pools, initech, "Ivy", "client_admin").await;
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    World {
        pools: pools.clone(),
        engine: Engine::with_config(pools.app.clone(), crypto, &EngineConfig::default()),
        root,
        north,
        acme,
        acme_site,
        globex,
    }
}

#[tokio::test]
async fn announcements_reach_only_the_runs_clients() {
    let Some(db) = isolated("announce_steps").await else {
        return;
    };
    let w = world(&db.pools).await;

    // At a client: that client and its sub-organizations.
    let (run, status, out, error) = announce(
        &w,
        w.acme,
        "{ title: \"Maintenance {{ run.workflow.key }}\", body: \"**Tonight**\", severity: warning, clients: all, expires_in: 2d, email: true, link: /tickets }",
    )
    .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(out["client_recipients"], 3);
    assert_eq!(out["staff_recipients"], 0);
    assert_eq!(
        reached(&w.pools, &out["announcement_id"]).await,
        ["Ada", "Bo", "Lee"]
    );
    let id: Uuid = out["announcement_id"].as_str().unwrap().parse().unwrap();
    let row: (
        String,
        String,
        bool,
        bool,
        Option<Uuid>,
        Option<Uuid>,
        Vec<Uuid>,
    ) = sqlx::query_as(
        "SELECT title, severity, email, expires_at > now() + interval '1 day', run_id, sent_by, \
                client_org_ids FROM announcements WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&w.pools.owner)
    .await
    .unwrap();
    assert_eq!(row.0, "Maintenance t");
    assert_eq!(row.1, "warning");
    assert!(row.2 && row.3);
    assert_eq!(row.4, Some(run));
    assert_eq!(row.5, None);
    let mut orgs = vec![w.acme, w.acme_site];
    orgs.sort_unstable();
    assert_eq!(row.6, orgs);
    let emailed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM portal_announcements WHERE announcement_id = $1 AND email_status = 'pending'",
    )
    .bind(id)
    .fetch_one(&w.pools.owner)
    .await
    .unwrap();
    assert_eq!(emailed, 3);

    // At a provider: its clients, never another provider's.
    let (_, status, out, error) = announce(&w, w.north, "{ title: Outage, clients: all }").await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(out["client_recipients"], 4);
    assert_eq!(
        reached(&w.pools, &out["announcement_id"]).await,
        ["Ada", "Bo", "Gil", "Lee"]
    );

    // Chosen clients, only their admins.
    let (_, status, out, error) = announce(
        &w,
        w.north,
        &format!(
            "{{ title: Policy, clients: [\"{}\"], admins_only: true }}",
            w.acme
        ),
    )
    .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(reached(&w.pools, &out["announcement_id"]).await, ["Ada"]);

    // A client outside the run's organization fails the step, sending nothing.
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM announcements")
        .fetch_one(&w.pools.owner)
        .await
        .unwrap();
    let (_, status, _, error) = announce(
        &w,
        w.acme,
        &format!("{{ title: Sideways, clients: [\"{}\"] }}", w.globex),
    )
    .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "scope");
    let after: i64 = sqlx::query_scalar("SELECT count(*) FROM announcements")
        .fetch_one(&w.pools.owner)
        .await
        .unwrap();
    assert_eq!(before, after);

    // Invalid input.
    let (_, status, _, error) =
        announce(&w, w.acme, "{ title: Hi, clients: all, severity: loud }").await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "input");
    let (_, status, _, error) = announce(&w, w.acme, "{ title: Hi }").await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "input");
}

#[tokio::test]
async fn only_the_top_organization_announces_to_staff() {
    let Some(db) = isolated("announce_staff").await else {
        return;
    };
    let w = world(&db.pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    let alice =
        huxley_auth::create_user(&mut tx, &ctx, "alice@example.com", "Alice", "pw-123456789!")
            .await
            .unwrap()
            .id;
    tx.commit().await.unwrap();

    let (_, status, _, error) = announce(
        &w,
        w.north,
        &format!("{{ title: Hi, staff: \"user:{alice}\" }}"),
    )
    .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "scope");

    let (_, status, out, error) = announce(
        &w,
        w.root,
        &format!("{{ title: Hi all, staff: [\"user:{alice}\"], clients: all }}"),
    )
    .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(out["staff_recipients"], 1);
    assert_eq!(out["client_recipients"], 5);
    let link: String = sqlx::query_scalar(
        "SELECT link FROM notifications WHERE user_id = $1 AND kind = 'announcement.message'",
    )
    .bind(alice)
    .fetch_one(&w.pools.owner)
    .await
    .unwrap();
    assert_eq!(
        link,
        format!(
            "/notifications/announcements/{}",
            out["announcement_id"].as_str().unwrap()
        )
    );
}

/// Who announcement `out` is queued to email, by first name.
async fn email_statuses(pools: &TestPools, out: &Json) -> Vec<(String, String)> {
    let id: Uuid = out["announcement_id"].as_str().unwrap().parse().unwrap();
    sqlx::query_as(
        "SELECT c.first_name, p.email_status::text FROM portal_announcements p \
           JOIN portal_accounts a ON a.id = p.account_id \
           JOIN crm_contacts c ON c.id = a.contact_id \
          WHERE p.announcement_id = $1 ORDER BY c.first_name",
    )
    .bind(id)
    .fetch_all(&pools.owner)
    .await
    .unwrap()
}

#[tokio::test]
async fn announcement_emails_from_runs_honour_opt_outs() {
    let Some(db) = isolated("announce_steps_optout").await else {
        return;
    };
    let w = world(&db.pools).await;
    // Bo turned announcement emails off in the portal (sc-166).
    sqlx::query(
        "INSERT INTO portal_email_preferences (account_id, kind, email) \
         SELECT id, 'announcement', false FROM portal_accounts WHERE email = 'bo@example.com'",
    )
    .execute(&w.pools.owner)
    .await
    .unwrap();
    let pair = |name: &str, status: &str| (name.to_owned(), status.to_owned());

    // Bo still gets it in the portal, but isn't emailed.
    let (_, status, out, error) =
        announce(&w, w.acme, "{ title: Patching, clients: all, email: true }").await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        email_statuses(&w.pools, &out).await,
        [
            pair("Ada", "pending"),
            pair("Bo", "skipped"),
            pair("Lee", "pending")
        ]
    );

    // Critical ones are emailed regardless.
    let (_, status, out, error) = announce(
        &w,
        w.acme,
        "{ title: Outage, severity: critical, clients: all, email: true }",
    )
    .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        email_statuses(&w.pools, &out).await,
        [
            pair("Ada", "pending"),
            pair("Bo", "pending"),
            pair("Lee", "pending")
        ]
    );
}
