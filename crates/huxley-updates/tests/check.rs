//! Update checks against a release endpoint served from this test and a
//! real PostgreSQL of their own (the `update_check` row is instance-wide).

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_updates::{Checker, UpdatesConfig, check};
use uuid::Uuid;

type Answer = Arc<Mutex<(StatusCode, String)>>;

/// Answers every GET with what's in `answer`.
async fn release_server(answer: Answer) -> String {
    async fn serve(State(answer): State<Answer>) -> (StatusCode, String) {
        answer.lock().unwrap().clone()
    }
    let app = axum::Router::new()
        .route("/latest", axum::routing::get(serve))
        .with_state(answer);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/latest", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

fn release(tag: &str) -> (StatusCode, String) {
    (
        StatusCode::OK,
        format!(
            r#"{{"tag_name":"{tag}","html_url":"https://example.com/releases/{tag}","name":"Huxley {tag}","published_at":"2027-01-05T10:00:00Z","draft":false,"prerelease":false}}"#
        ),
    )
}

async fn user(pools: &TestPools, owner: bool) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let email = format!("{}@example.com", unique("upd").replace(' ', "."));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(
        &mut tx,
        &ctx,
        &email,
        "Una Update",
        "a fine long passphrase",
    )
    .await
    .unwrap();
    if owner {
        huxley_authz::grant_root_owner(&mut tx, &ctx, u.id)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    u.id
}

async fn notices(pools: &TestPools, user: Uuid) -> Vec<(String, String, Option<String>)> {
    sqlx::query_as(
        "SELECT title, body, link FROM notifications \
          WHERE user_id = $1 AND kind = 'system.update_available' ORDER BY id",
    )
    .bind(user)
    .fetch_all(&pools.owner)
    .await
    .unwrap()
}

#[tokio::test]
async fn owners_hear_about_each_new_release_once() {
    let Some(db) = isolated("updates").await else {
        return;
    };
    let pools = &db.pools;
    ensure_root(pools).await;
    let owner = user(pools, true).await;
    let staff = user(pools, false).await;

    let answer: Answer = Arc::new(Mutex::new((StatusCode::NOT_FOUND, String::new())));
    let url = release_server(answer.clone()).await;
    let checker = Checker::new(&UpdatesConfig { check: true, url }).with_running("1.1.0");

    // No releases yet: not an error, nothing to tell.
    let s = check(&pools.app, &checker).await.unwrap();
    assert!(s.enabled && !s.newer && s.latest.is_none());
    assert!(s.checked_at.is_some() && s.last_error.is_none());
    assert_eq!(s.current, "1.1.0");

    // A newer release: the owner hears once, however often it's checked.
    *answer.lock().unwrap() = release("v1.2.0");
    for _ in 0..3 {
        let s = check(&pools.app, &checker).await.unwrap();
        assert!(s.newer);
        assert_eq!(s.latest.as_deref(), Some("1.2.0"));
        assert_eq!(s.release_name.as_deref(), Some("Huxley v1.2.0"));
        assert!(s.published_at.is_some());
    }
    let heard = notices(pools, owner).await;
    assert_eq!(
        heard,
        [(
            "Huxley 1.2.0 is available".to_owned(),
            "You're running 1.1.0. See what's new and how to update.".to_owned(),
            Some("/settings/updates".to_owned())
        )]
    );
    assert!(notices(pools, staff).await.is_empty(), "owners only");

    // A failed check keeps what was found and says why.
    *answer.lock().unwrap() = (StatusCode::INTERNAL_SERVER_ERROR, String::new());
    let s = check(&pools.app, &checker).await.unwrap();
    assert_eq!(s.latest.as_deref(), Some("1.2.0"));
    assert!(s.last_error.unwrap().contains("500"));

    // The next version is announced too; prereleases aren't.
    *answer.lock().unwrap() = (
        StatusCode::OK,
        r#"{"tag_name":"v1.3.0-rc.1","prerelease":true}"#.to_owned(),
    );
    check(&pools.app, &checker).await.unwrap();
    assert_eq!(notices(pools, owner).await.len(), 1);
    *answer.lock().unwrap() = release("v1.3.0");
    let s = check(&pools.app, &checker).await.unwrap();
    assert!(s.newer && s.last_error.is_none());
    assert_eq!(notices(pools, owner).await.len(), 2);

    // Once running it, it isn't newer and nobody is told again.
    let current = checker.clone().with_running("1.3.0");
    let s = check(&pools.app, &current).await.unwrap();
    assert!(!s.newer);
    assert_eq!(notices(pools, owner).await.len(), 2);

    // Off: nothing is fetched, but what's known is still shown.
    *answer.lock().unwrap() = release("v9.0.0");
    let off = Checker::off().with_running("1.1.0");
    let s = check(&pools.app, &off).await.unwrap();
    assert!(!s.enabled);
    assert_eq!(s.latest.as_deref(), Some("1.3.0"));
    assert_eq!(notices(pools, owner).await.len(), 2);

    // Two schedulers checking at once announce it once.
    let (a, b) = tokio::join!(check(&pools.app, &checker), check(&pools.app, &checker));
    assert!(a.unwrap().newer && b.unwrap().newer);
    assert_eq!(notices(pools, owner).await.len(), 3);
}
