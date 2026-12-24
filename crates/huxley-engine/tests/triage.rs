//! The built-in AI triage workflow in a real run (ADR-047, ADR-048): with
//! a stand-in AI provider, a client's untouched ticket gets the queue,
//! priority and needed skills the model picked from the real options.

use std::time::{Duration, Instant};

use axum::Json as AxumJson;
use axum::routing::post;
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, RunStatus, StartRun};
use serde_json::{Value as Json, json};
use uuid::Uuid;

const TRIAGE: &str =
    include_str!("../../huxley-packs/builtin/ai-triage/workflows/triage-ticket.yaml");
const DOCUMENT: &str = include_str!(
    "../../huxley-packs/builtin/ai-auto-documentation/workflows/document-resolution.yaml"
);
const STATUS: &str = include_str!(
    "../../huxley-packs/builtin/project-status-reports/workflows/weekly-status-reports.yaml"
);
const SUMMARIZE: &str =
    include_str!("../../huxley-packs/builtin/ai-ticket-insights/workflows/summarize-ticket.yaml");

/// Answers like Anthropic's Messages API: for triage, the Network queue, p2,
/// and the Networking skill, picked from the schema's enums; for insights,
/// a summary with entities.
async fn mock_anthropic() -> u16 {
    let app = axum::Router::new().route(
        "/v1/messages",
        post(|AxumJson(body): AxumJson<Json>| async move {
            let props = &body["output_config"]["format"]["schema"]["properties"];
            let pick = |list: &Json, prefix: &str| {
                list.as_array()
                    .and_then(|l| {
                        l.iter()
                            .find(|v| v.as_str().is_some_and(|s| s.starts_with(prefix)))
                    })
                    .cloned()
                    .unwrap_or(Json::Null)
            };
            // Each workflow's instructions are its pack's snippet, rendered:
            // check they arrived (a failed check fails the run).
            let asked = body.to_string();
            let expect = |phrase: &str| assert!(asked.contains(phrase), "{phrase:?} reached the model");
            let answer = if props["resolution_note"].is_object() {
                expect("A service desk ticket was just resolved");
                // Written to a knowledge template when the instructions
                // carry one (its heading is "Known issue marker").
                let templated = body.to_string().contains("Known issue marker");
                json!({
                    "resolution_note": "The VPN client's certificate had expired; renewed it.",
                    "article_worthwhile": true,
                    "article_title": if templated { "" } else { "VPN fails after the client certificate expires" },
                    "article_body": if templated {
                        "## Known issue marker\nThe VPN certificate expired."
                    } else {
                        "## Symptoms\nThe VPN won't connect.\n\n## Fix\nRenew the certificate."
                    },
                    "minutes": 45,
                })
            } else if props["highlights"].is_object() {
                expect("weekly status report for a client's IT project");
                json!({
                    "summary": "The firewall was swapped on schedule.",
                    "highlights": ["Firewall swapped"], "risks": [], "next_steps": ["Cut over the VPN"],
                })
            } else if props["summary"].is_object() {
                expect("catch up on a service desk ticket");
                json!({
                    "summary": "One person's VPN won't connect since this morning.",
                    "people": ["Ada", "ada"], "devices": ["LAPTOP-42"], "applications": ["GlobalProtect"],
                    "errors": ["Gateway unreachable"], "next_step": "Check the VPN gateway's certificate.",
                })
            } else {
                expect("You triage tickets for an IT service desk");
                // The guide (queue descriptions) was rendered into them.
                expect("Network problems");
                json!({
                    "queue": pick(&props["queue"]["enum"], "Network"),
                    "priority": "p2",
                    "skills": [pick(&props["skills"]["items"]["enum"], "Networking")],
                    "reason": "The VPN is down for one person",
                })
            };
            AxumJson(json!({ "model": body["model"], "stop_reason": "end_turn",
                             "content": [{ "type": "text", "text": answer.to_string() }],
                             "usage": { "input_tokens": 40, "output_tokens": 10 } }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    port
}

async fn org(tx: &mut sqlx::PgConnection, parent: Uuid, kind: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, $3::org_kind, $4, '')")
        .bind(id)
        .bind(parent)
        .bind(kind)
        .bind(unique("triage"))
        .execute(&mut *tx)
        .await
        .unwrap();
    id
}

#[tokio::test]
async fn a_new_ticket_gets_its_queue_priority_and_skills() {
    let Some(db) = isolated("triage").await else {
        return;
    };
    let pools = db.pools.clone();
    let (provider, queues, skill, ticket) = world(&pools).await;
    let engine = engine_with_ai(&pools, provider).await;
    let (status, error) = run_triage(&engine, &pools, provider, ticket).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let (queue, priority): (Option<Uuid>, String) =
        sqlx::query_as("SELECT queue_id, priority FROM sd_tickets WHERE id = $1")
            .bind(ticket)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!((queue, priority.as_str()), (Some(queues[1]), "p2"));
    let needs: Vec<(Uuid, i16)> = sqlx::query_as(
        "SELECT skill_id, min_level FROM wf_requirements WHERE target_type = 'ticket' AND target_id = $1",
    )
    .bind(ticket)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(needs, [(skill, 2)]);
    let applied: bool = sqlx::query_scalar("SELECT applied FROM sd_triage WHERE ticket_id = $1")
        .bind(ticket)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert!(applied);
}

/// Installs a built-in pack's snippets (its AI prompts) at `org`, as
/// installing the pack would, so its workflows can run here.
async fn install_snippets(tx: &mut sqlx::PgConnection, org: Uuid, pack_key: &str) {
    let ctx = RequestContext::system(Via::System);
    let pack = huxley_packs::Pack::read(huxley_packs::builtin::bytes(pack_key).unwrap()).unwrap();
    for key in &pack.manifest.contents.snippets {
        let mut file: Json = huxley_hwf::item::parse(
            huxley_hwf::item::ItemKind::Snippet,
            Some(key),
            pack.text(&format!("snippets/{key}.yaml")).unwrap(),
        )
        .unwrap();
        file["key"] = json!(key);
        let input: huxley_snippets::NewSnippet = serde_json::from_value(file).unwrap();
        let made = huxley_snippets::create(&mut *tx, &ctx, org, &input)
            .await
            .unwrap();
        huxley_snippets::publish(&mut *tx, &ctx, made.summary.id, None)
            .await
            .unwrap();
    }
}

/// A provider with a client, Hardware and Network queues, a Networking
/// skill, and a client's untouched ticket.
async fn world(pools: &huxley_db::testing::TestPools) -> (Uuid, Vec<Uuid>, Uuid, Uuid) {
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let provider = org(&mut tx, root, "provider").await;
    let client = org(&mut tx, provider, "client").await;
    install_snippets(&mut tx, provider, "huxley/ai-triage").await;
    install_snippets(&mut tx, provider, "huxley/ai-ticket-insights").await;
    install_snippets(&mut tx, provider, "huxley/ai-auto-documentation").await;
    install_snippets(&mut tx, provider, "huxley/project-status-reports").await;
    for module in ["crm", "servicedesk", "workforce"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let mut queues = Vec::new();
    for name in ["Hardware", "Network"] {
        let input: huxley_servicedesk::queues::QueueInput = serde_json::from_value(
            json!({ "name": unique(name), "description": format!("{name} problems") }),
        )
        .unwrap();
        queues.push(
            huxley_servicedesk::queues::create(&mut tx, &ctx, provider, &input)
                .await
                .unwrap()
                .id,
        );
    }
    let skill = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO wf_skills (id, name, description) VALUES ($1, $2, 'VPNs and routers')",
    )
    .bind(skill)
    .bind(unique("Networking"))
    .execute(&mut *tx)
    .await
    .unwrap();
    let ticket = huxley_servicedesk::tickets::create(
        &mut tx,
        &ctx,
        &huxley_servicedesk::tickets::NewTicket {
            org_id: client,
            title: "VPN won't connect".into(),
            ..Default::default()
        },
        "T",
        None,
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();

    (provider, queues, skill, ticket)
}

/// An engine that may reach the stand-in provider, set up at `provider`.
async fn engine_with_ai(pools: &huxley_db::testing::TestPools, provider: Uuid) -> Engine {
    let ctx = RequestContext::system(Via::System);
    let port = mock_anthropic().await;
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_ai::settings::provision(
        &mut tx,
        &crypto,
        &ctx,
        provider,
        &huxley_ai::settings::Provision {
            provider: huxley_ai::ProviderKind::Anthropic,
            key: "anthropic",
            url: Some(&format!("http://localhost:{port}")),
            api_key: Some("sk-ant-test"),
            model: None,
            monthly_token_budget: None,
            uses: &[huxley_ai::Use::Chat],
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    Engine::with_config(pools.app.clone(), crypto, &config)
}

/// Runs the pack's workflow as `ticket.created` would, until it finishes.
async fn run_triage(
    engine: &Engine,
    pools: &huxley_db::testing::TestPools,
    provider: Uuid,
    ticket: Uuid,
) -> (RunStatus, Option<Json>) {
    run_pack(engine, pools, provider, ticket, TRIAGE, "ticket.created").await
}

#[tokio::test]
async fn a_ticket_gets_a_summary_with_its_entities() {
    let Some(db) = isolated("insights").await else {
        return;
    };
    let pools = db.pools.clone();
    let (provider, _, _, ticket) = world(&pools).await;
    let engine = engine_with_ai(&pools, provider).await;
    let (status, error) = run_pack(
        &engine,
        &pools,
        provider,
        ticket,
        SUMMARIZE,
        "ticket.insight_requested",
    )
    .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let (summary, entities, next): (String, Json, Option<String>) = sqlx::query_as(
        "SELECT summary, entities, next_step FROM sd_ticket_insights WHERE ticket_id = $1",
    )
    .bind(ticket)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(
        summary,
        "One person's VPN won't connect since this morning."
    );
    assert_eq!(
        entities,
        json!({ "people": ["Ada"], "devices": ["LAPTOP-42"], "applications": ["GlobalProtect"], "errors": ["Gateway unreachable"] })
    );
    assert_eq!(
        next.as_deref(),
        Some("Check the VPN gateway's certificate.")
    );
}

#[tokio::test]
async fn a_resolved_ticket_is_documented() {
    let Some(db) = isolated("autodoc").await else {
        return;
    };
    let pools = db.pools.clone();
    let (provider, _, _, ticket) = world(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let tech = Uuid::now_v7();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "knowledge", true, false)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, 'Tess')")
        .bind(tech)
        .bind(format!("{}@example.com", unique("tess").replace(' ', ".")))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE sd_tickets SET assignee_user_id = $2 WHERE id = $1")
        .bind(ticket)
        .bind(tech)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let engine = engine_with_ai(&pools, provider).await;
    let (status, error) = run_pack(
        &engine,
        &pools,
        provider,
        ticket,
        DOCUMENT,
        "ticket.status_changed",
    )
    .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let note: String = sqlx::query_scalar(
        "SELECT body FROM sd_ticket_notes WHERE ticket_id = $1 AND kind = 'internal'",
    )
    .bind(ticket)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(
        note,
        "Resolution summary (AI draft): The VPN client's certificate had expired; renewed it."
    );
    let (title, state, tags): (String, String, Vec<String>) = sqlx::query_as(
        "SELECT a.title, a.status, a.tags FROM kb_articles a JOIN kb_article_tickets l ON l.article_id = a.id \
          WHERE l.ticket_id = $1",
    )
    .bind(ticket)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(
        (title.as_str(), state.as_str()),
        (
            "VPN fails after the client certificate expires",
            "in_review"
        )
    );
    assert_eq!(tags, ["ai-draft"]);
    let (who, minutes): (Uuid, i32) =
        sqlx::query_as("SELECT user_id, minutes FROM sd_time_suggestions WHERE ticket_id = $1 AND status = 'pending'")
            .bind(ticket)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!((who, minutes), (tech, 45));
}

#[tokio::test]
async fn a_resolved_ticket_is_documented_to_a_template() {
    let Some(db) = isolated("autodoc_template").await else {
        return;
    };
    let pools = db.pools.clone();
    let (provider, _, _, ticket) = world(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "knowledge", true, false)
        .await
        .unwrap();
    let category = huxley_knowledge::categories::create(
        &mut tx,
        &ctx,
        provider,
        &serde_json::from_value(json!({ "name": "Known issues" })).unwrap(),
    )
    .await
    .unwrap();
    huxley_knowledge::templates::create(
        &mut tx,
        &ctx,
        provider,
        &serde_json::from_value(json!({
            "key": "known-issue", "name": "Known issue", "title": "Known issue: VPN",
            "body": "## Known issue marker\n", "categoryId": category.id,
            "visibility": "clients", "tags": ["known-issue"],
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    huxley_variables::set(
        &mut tx,
        &ctx,
        &crypto,
        provider,
        "kb_draft_template",
        &serde_json::from_value(json!({ "type": "string", "value": "known-issue" })).unwrap(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let engine = engine_with_ai(&pools, provider).await;
    let (status, error) = run_pack(
        &engine,
        &pools,
        provider,
        ticket,
        DOCUMENT,
        "ticket.status_changed",
    )
    .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    // The AI wrote to the template, and the draft took its title (the AI
    // gave none), category, visibility and tags.
    let (title, body, category_id, visibility, tags): (
        String,
        String,
        Option<Uuid>,
        String,
        Vec<String>,
    ) = sqlx::query_as(
        "SELECT a.title, a.body, a.category_id, a.visibility, a.tags FROM kb_articles a \
               JOIN kb_article_tickets l ON l.article_id = a.id WHERE l.ticket_id = $1",
    )
    .bind(ticket)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(title, "Known issue: VPN");
    assert!(body.starts_with("## Known issue marker"), "{body}");
    assert_eq!(category_id, Some(category.id));
    assert_eq!(visibility, "clients");
    assert_eq!(tags, ["ai-draft", "known-issue"]);
}

/// Runs a pack workflow as `event` about `ticket` would, until it finishes.
async fn run_pack(
    engine: &Engine,
    pools: &huxley_db::testing::TestPools,
    provider: Uuid,
    ticket: Uuid,
    yaml: &str,
    event: &str,
) -> (RunStatus, Option<Json>) {
    let document = serde_json::to_value(huxley_hwf::parse_yaml(yaml).unwrap()).unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let run = engine
        .start_run(
            &mut tx,
            StartRun {
                org_id: provider,
                workflow_id: None,
                version: None,
                document: Some(document),
                trigger_type: "event".into(),
                trigger: json!({ "event_type": event, "subject_type": "ticket", "subject_id": ticket }),
                inputs: json!({ "reference": "T-1", "actorId": null }),
                actor_id: None,
            },
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        engine.drain("triage-test", 50).await.unwrap();
        let row: (RunStatus, Option<Json>) =
            sqlx::query_as("SELECT status, error FROM runs WHERE id = $1")
                .bind(run)
                .fetch_one(&pools.owner)
                .await
                .unwrap();
        if row.0.is_finished() {
            return row;
        }
        assert!(Instant::now() < deadline, "the run didn't finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_report_is_emailed_as_a_spreadsheet() {
    let Some(db) = isolated("report_send").await else {
        return;
    };
    let pools = db.pools.clone();
    let (provider, _, _, _) = world(&pools).await;
    let reader = Uuid::now_v7();
    sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, 'Reggie')")
        .bind(reader)
        .bind(format!(
            "{}@example.com",
            unique("reggie").replace(' ', ".")
        ))
        .execute(&pools.owner)
        .await
        .unwrap();
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (mailer, sent) = huxley_email::Mailer::memory();
    let engine = Engine::with_config(pools.app.clone(), crypto, &EngineConfig::default())
        .with_mailer(mailer);
    let yaml = format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: report, name: Report }}\nspec:\n  steps:\n    \
         - id: send\n      type: core.report.send\n      with: {{ dashboard_id: service-desk, format: xlsx, to: \"user:{reader}\", \
         subject: Weekly desk }}\n"
    );
    let (status, error) =
        run_pack(&engine, &pools, provider, Uuid::now_v7(), &yaml, "manual").await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].subject, "Weekly desk");
    let attached = &sent[0].attachments[0];
    assert_eq!(attached.filename, "service-desk-overview.xlsx");
    assert_eq!(&attached.bytes[..2], b"PK");
}

#[tokio::test]
async fn a_dashboard_is_emailed_as_the_pdf_it_downloads_as() {
    let Some(db) = isolated("report_send_pdf").await else {
        return;
    };
    let pools = db.pools.clone();
    let (provider, _, _, _) = world(&pools).await;
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (mailer, sent) = huxley_email::Mailer::memory();
    let engine = Engine::with_config(pools.app.clone(), crypto, &EngineConfig::default())
        .with_mailer(mailer);
    let yaml = "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: { key: report, name: Report }\nspec:\n  steps:\n    \
         - id: send\n      type: core.report.send\n      with: { dashboard_id: service-desk, paper: letter, to: ops@example.com }\n";
    let (status, error) = run_pack(&engine, &pools, provider, Uuid::now_v7(), yaml, "manual").await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let sent = sent.lock().unwrap();
    let attached = &sent[0].attachments[0];
    assert_eq!(
        (attached.filename.as_str(), attached.content_type.as_str()),
        ("service-desk-overview.pdf", "application/pdf")
    );
    let pdf = &attached.bytes;
    let (lines, objects) = huxley_pdf_fonts::testing::extract(pdf);
    for want in [
        "Service desk overview",
        "Open tickets",
        "Tickets raised per day",
        "Open by queue",
    ] {
        assert!(lines.iter().any(|l| l == want), "{want:?} not in {lines:?}");
    }
    // Drawn as the grid shows (cards, clipped), landscape Letter.
    let drawn = objects
        .values()
        .map(|(_, data)| String::from_utf8_lossy(data).into_owned())
        .any(|s| s.contains(" re W n"));
    assert!(drawn);
    assert!(String::from_utf8_lossy(pdf).contains("/MediaBox [0 0 792 612]"));
}

#[tokio::test]
async fn active_projects_get_a_drafted_status_report() {
    let Some(db) = isolated("status_reports").await else {
        return;
    };
    let pools = &db.pools;
    let (provider, _, _, ticket) = world(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "projects", true, false)
        .await
        .unwrap();
    let client: Uuid = sqlx::query_scalar("SELECT org_id FROM sd_tickets WHERE id = $1")
        .bind(ticket)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let project = huxley_servicedesk::projects::create(
        &mut tx,
        &ctx,
        &huxley_servicedesk::projects::NewProject {
            org_id: client,
            name: "Firewall swap".into(),
            start_on: "2026-11-01".into(),
            budget_hours: Some(10.0),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    sqlx::query("UPDATE prj_projects SET status = 'active' WHERE id = $1")
        .bind(project.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let engine = engine_with_ai(pools, provider).await;
    let (status, error) = run_pack(&engine, pools, provider, project.id, STATUS, "manual").await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let (body, visible, author): (String, bool, String) = sqlx::query_as(
        "SELECT body, client_visible, author FROM prj_status_reports WHERE project_id = $1",
    )
    .bind(project.id)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert!(
        body.starts_with("The firewall was swapped on schedule."),
        "{body}"
    );
    assert!(
        body.contains("**Highlights**\n\n- Firewall swapped"),
        "{body}"
    );
    assert!(!body.contains("Risks"), "no risks, no section: {body}");
    assert!(
        body.contains("**Next steps**\n\n- Cut over the VPN"),
        "{body}"
    );
    assert_eq!((visible, author.as_str()), (false, "AI status reports"));
}

#[tokio::test]
async fn reports_are_rendered_and_emailed_by_key_or_for_a_record() {
    let Some(db) = isolated("report_send_reports").await else {
        return;
    };
    let pools = db.pools.clone();
    let (provider, _, _, ticket) = world(&pools).await;
    // A data report with a parameter, at the provider.
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let made = huxley_reports::store::create(
        &mut tx,
        &ctx,
        huxley_reports::store::Kind::Report,
        provider,
        &huxley_reports::store::NewItem {
            key: "weekly".into(),
            name: "Weekly".into(),
            description: None,
            spec: json!({
                "parameters": [{ "key": "who", "type": "text", "default": "everyone" }],
                "blocks": [{ "type": "heading", "text": "Hello {{ params.who }} at {{ org.name }}" }]
            }),
        },
    )
    .await
    .unwrap();
    huxley_reports::store::publish(
        &mut tx,
        &ctx,
        huxley_reports::store::Kind::Report,
        made.summary.id,
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (mailer, sent) = huxley_email::Mailer::memory();
    let engine = Engine::with_config(pools.app.clone(), crypto, &EngineConfig::default())
        .with_mailer(mailer);
    // By key, with a parameter, to an address.
    let yaml = "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: { key: weekly, name: Weekly }\nspec:\n  steps:\n    \
         - id: send\n      type: core.report.send\n      with: { report: weekly, params: { who: Ada }, to: ops@example.com }\n";
    let (status, error) = run_pack(&engine, &pools, provider, Uuid::now_v7(), yaml, "manual").await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    // A record kind: the ticket's PDF, as its downloads render it.
    let yaml = format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: ticket-pdf, name: Ticket PDF }}\nspec:\n  steps:\n    \
         - id: send\n      type: core.report.send\n      with: {{ report: ticket, record_id: \"{ticket}\", to: [ops@example.com], subject: Your ticket }}\n"
    );
    let (status, error) =
        run_pack(&engine, &pools, provider, Uuid::now_v7(), &yaml, "manual").await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    // A report that isn't there fails the step.
    let yaml = "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: { key: missing, name: Missing }\nspec:\n  steps:\n    \
         - id: send\n      type: core.report.send\n      with: { report: nope, to: ops@example.com }\n";
    let (status, _) = run_pack(&engine, &pools, provider, Uuid::now_v7(), yaml, "manual").await;
    assert_eq!(status, RunStatus::Failed);

    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].to, "ops@example.com");
    assert_eq!(sent[0].subject, "Weekly");
    let attached = &sent[0].attachments[0];
    assert_eq!(
        (attached.filename.as_str(), attached.content_type.as_str()),
        ("weekly.pdf", "application/pdf")
    );
    assert!(attached.bytes.starts_with(b"%PDF-1.4"));
    assert_eq!(sent[1].subject, "Your ticket");
    assert!(sent[1].attachments[0].bytes.starts_with(b"%PDF-1.4"));
}

/// The number of pages in a PDF.
fn pdf_pages(pdf: &[u8]) -> usize {
    let text = String::from_utf8_lossy(pdf);
    let rest = &text[text.find("/Type /Pages").expect("a page tree")..];
    rest[rest.find("/Count ").unwrap() + 7..]
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the organizations, the report and four runs
async fn a_record_report_from_a_workflow_sees_what_the_run_sees() {
    let Some(db) = isolated("report_send_scope").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let provider = org(&mut tx, root, "provider").await;
    let acme = org(&mut tx, provider, "client").await;
    let acme_site = org(&mut tx, acme, "client").await;
    let globex = org(&mut tx, provider, "client").await;
    for module in ["crm", "contracts", "billing"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    // An invoice report: a page, and one more for each invoice its query
    // returns.
    let made = huxley_reports::store::create(
        &mut tx,
        &ctx,
        huxley_reports::store::Kind::Report,
        provider,
        &huxley_reports::store::NewItem {
            key: "per-invoice".into(),
            name: "Per invoice".into(),
            description: None,
            spec: json!({
                "record": "invoice",
                "data": { "invoices": {
                    "source": "invoices", "measures": [{ "fn": "count" }], "dimensions": [{ "field": "number" }]
                } },
                "blocks": [
                    { "type": "text", "text": "Invoice {{ record.number }}" },
                    { "type": "markup", "content": "{% for r in data.invoices %}<page-break/><p>{{ r.number }}</p>{% endfor %}" }
                ]
            }),
        },
    )
    .await
    .unwrap();
    huxley_reports::store::publish(
        &mut tx,
        &ctx,
        huxley_reports::store::Kind::Report,
        made.summary.id,
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let invoice = async |org: Uuid| {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO billing_invoices (id, org_id, status, issued_on) VALUES ($1, $2, 'sent', current_date)",
        )
        .bind(id)
        .bind(org)
        .execute(&pools.owner)
        .await
        .unwrap();
        id
    };
    let acme_invoice = invoice(acme).await;
    invoice(acme_site).await;
    let globex_invoice = invoice(globex).await;

    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (mailer, sent) = huxley_email::Mailer::memory();
    let engine = Engine::with_config(pools.app.clone(), crypto, &EngineConfig::default())
        .with_mailer(mailer);
    let yaml = |record: Uuid| {
        format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: invoice-pdf, name: Invoice PDF }}\nspec:\n  steps:\n    \
             - id: send\n      type: core.report.send\n      with: {{ report: per-invoice, record_id: \"{record}\", to: ops@example.com }}\n"
        )
    };
    // A run at Acme: Acme's invoice, with Acme's and its site's invoices
    // (never Globex's).
    let (status, error) = run_pack(
        &engine,
        &pools,
        acme,
        Uuid::now_v7(),
        &yaml(acme_invoice),
        "manual",
    )
    .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    // A run at Acme can't read Globex's invoice, nor a run at the site
    // Acme's (above it).
    let (status, error) = run_pack(
        &engine,
        &pools,
        acme,
        Uuid::now_v7(),
        &yaml(globex_invoice),
        "manual",
    )
    .await;
    assert_eq!(status, RunStatus::Failed);
    assert!(
        error.unwrap().to_string().contains("no such record"),
        "not found in the run's scope"
    );
    let (status, _) = run_pack(
        &engine,
        &pools,
        acme_site,
        Uuid::now_v7(),
        &yaml(acme_invoice),
        "manual",
    )
    .await;
    assert_eq!(status, RunStatus::Failed);
    // A run at the provider: the same, the record's organization and below.
    let (status, error) = run_pack(
        &engine,
        &pools,
        provider,
        Uuid::now_v7(),
        &yaml(acme_invoice),
        "manual",
    )
    .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");

    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 2);
    for mail in sent.iter() {
        assert_eq!(
            pdf_pages(&mail.attachments[0].bytes),
            3,
            "cover, Acme, site"
        );
    }
}
