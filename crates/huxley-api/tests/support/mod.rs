//! Shared by the API tests of built-in packs' notice workflows (sc-333):
//! a module raises an event, and the pack's workflow sends the notice.
#![allow(dead_code)]

use std::time::{Duration, Instant};

use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, RunStatus, StartRun};
use serde_json::{Value as Json, json};
use sqlx::PgPool;
use uuid::Uuid;

/// Runs workflow `yaml` as its event trigger would for the latest event
/// about `subject` that one of its triggers names: `false` when there's
/// none, or the trigger's filter turns it away. Otherwise it runs at
/// `org` (as the event's run would) and must succeed.
pub async fn on_latest_event(
    engine: &Engine,
    owner: &PgPool,
    org: Uuid,
    yaml: &str,
    subject: Uuid,
) -> bool {
    match Box::pin(start_on_latest_event(engine, org, yaml, subject, owner)).await {
        Some(run) => {
            finish(engine, owner, run).await;
            true
        }
        None => false,
    }
}

/// As [`on_latest_event`], but only starts the run (for one that waits,
/// on an approval say): its id, or `None` when nothing triggers it. Run
/// it on with [`waiting`] and [`finish`].
pub async fn start_on_latest_event(
    engine: &Engine,
    org: Uuid,
    yaml: &str,
    subject: Uuid,
    owner: &PgPool,
) -> Option<Uuid> {
    let workflow = huxley_hwf::parse_yaml(yaml).unwrap();
    let triggers: Vec<(String, Option<String>)> = workflow
        .spec
        .triggers
        .iter()
        .filter_map(|t| match t {
            huxley_hwf::Trigger::Event(e) => Some((e.event.clone(), e.filter.clone())),
            _ => None,
        })
        .collect();
    let types: Vec<String> = triggers.iter().map(|(e, _)| e.clone()).collect();
    let row: Option<(Uuid, String, String, Json)> = sqlx::query_as(
        "SELECT id, event_type, subject_type, payload FROM events_outbox \
          WHERE subject_id = $1 AND event_type = ANY($2) \
          ORDER BY occurred_at DESC, id DESC LIMIT 1",
    )
    .bind(subject)
    .bind(&types)
    .fetch_optional(owner)
    .await
    .unwrap();
    let (id, event_type, subject_type, payload) = row?;
    let event = json!({
        "id": id, "type": event_type, "org_id": org, "subject_type": subject_type,
        "subject_id": subject, "payload": payload,
    });
    let (_, filter) = triggers.iter().find(|(e, _)| *e == event_type).unwrap();
    if let Some(filter) = filter {
        let scope = huxley_expr::Scope::new()
            .with("event", &event)
            .with("org", &json!({ "id": org }));
        if !engine.expr().eval_condition(filter, &scope).unwrap() {
            return None;
        }
    }
    let document = serde_json::to_value(workflow).unwrap();
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await.unwrap();
    let run = Box::pin(engine.start_run(
        &mut tx,
        StartRun {
            org_id: org,
            workflow_id: None,
            version: None,
            document: Some(document),
            trigger_type: "event".into(),
            trigger: event,
            inputs: payload,
            actor_id: None,
        },
    ))
    .await
    .unwrap();
    tx.commit().await.unwrap();
    Some(run)
}

/// Works the queue until run `run` waits (on an approval, say) or ends.
pub async fn waiting(engine: &Engine, owner: &PgPool, run: Uuid) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        engine.drain("notices", 20).await.unwrap();
        let (finished, waits): (bool, bool) = sqlx::query_as(
            "SELECT status IN ('succeeded', 'failed', 'cancelled'), \
                    EXISTS (SELECT 1 FROM step_runs WHERE run_id = $1 AND status = 'waiting') \
               FROM runs WHERE id = $1",
        )
        .bind(run)
        .fetch_one(owner)
        .await
        .unwrap();
        if finished || waits {
            return;
        }
        assert!(Instant::now() < deadline, "the run didn't get to wait");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Works the queue until run `run` finishes; it must succeed.
pub async fn finish(engine: &Engine, owner: &PgPool, run: Uuid) {
    let (status, error) = settle(engine, owner, run).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
}

/// Works the queue until run `run` finishes: how it ended, and its error.
pub async fn settle(engine: &Engine, owner: &PgPool, run: Uuid) -> (RunStatus, Option<Json>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        engine.drain("notices", 20).await.unwrap();
        let (status, error): (RunStatus, Option<Json>) =
            sqlx::query_as("SELECT status, error FROM runs WHERE id = $1")
                .bind(run)
                .fetch_one(owner)
                .await
                .unwrap();
        if status.is_finished() {
            return (status, error);
        }
        assert!(Instant::now() < deadline, "the run didn't finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// What `user` was told, as `(kind, title, body, link)`, oldest first.
pub async fn told(owner: &PgPool, user: Uuid) -> Vec<(String, String, String, Option<String>)> {
    sqlx::query_as(
        "SELECT kind, title, body, link FROM notifications WHERE user_id = $1 ORDER BY created_at, id",
    )
    .bind(user)
    .fetch_all(owner)
    .await
    .unwrap()
}

/// An engine for running notice workflows: email kept in memory (returned)
/// and the client portal at `https://portal.example`.
pub fn engine(
    pools: &huxley_db::testing::TestPools,
) -> (
    Engine,
    std::sync::Arc<std::sync::Mutex<Vec<huxley_email::Email>>>,
) {
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (mailer, mail) = huxley_email::Mailer::memory();
    let engine = Engine::new(pools.app.clone(), crypto)
        .with_mailer(mailer)
        .with_portal_url(Some("https://portal.example".into()));
    (engine, mail)
}
