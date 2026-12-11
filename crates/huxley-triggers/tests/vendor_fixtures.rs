//! The vendor event declarations documented in docs/pack-authoring.md
//! (ADR-129), against payloads shaped like the vendors' own documentation:
//! `ConnectWise` Manage callbacks and Microsoft Graph change notifications.

use base64::Engine as _;
use huxley_integrations::events::{Events, SubscribePer};
use huxley_triggers::integration_events::{Request, read_events, verify};
use ring::hmac;
use serde_json::{Value, json};

const CW: &str =
    include_str!("../../huxley-integrations/tests/fixtures/events/connectwise-manage.json");
const GRAPH: &str = include_str!("../../huxley-integrations/tests/fixtures/events/msgraph.json");

fn declaration(text: &str) -> Events {
    serde_json::from_str(text).unwrap()
}

/// A definition with the actions the fixtures call, to check them against.
fn definition(actions: &[&str]) -> huxley_integrations::Definition {
    serde_json::from_value(json!({
        "title": "T", "version": "1", "description": null, "sourceFormat": "3.0.3",
        "servers": [], "authSchemes": [],
        "actions": actions.iter().map(|k| json!({
            "key": k, "name": k, "description": null, "group": null, "method": "POST",
            "path": "/x", "parameters": [], "body": null, "inputSchema": {},
            "outputSchema": null, "auth": [], "deprecated": false
        })).collect::<Vec<_>>()
    }))
    .unwrap()
}

#[test]
fn both_fixtures_are_valid_declarations() {
    let cw = declaration(CW);
    cw.check(&definition(&[
        "postSystemCallbacks",
        "deleteSystemCallbacksById",
    ]))
    .unwrap();
    assert_eq!(cw.subscription.as_ref().unwrap().per, SubscribePer::Type);
    assert!(cw.dedupe.is_none(), "ConnectWise sends no delivery id");
    let graph = declaration(GRAPH);
    graph
        .check(&definition(&[
            "createSubscription",
            "updateSubscription",
            "deleteSubscription",
        ]))
        .unwrap();
    // A fixture calling an action the spec lacks is refused.
    assert!(graph.check(&definition(&["createSubscription"])).is_err());
}

/// A `ConnectWise` Manage callback: `Action`, `Type`, `ID`, `Entity` (a JSON
/// string) and `Metadata.key_url`, signed in `x-content-signature` with a
/// base64 HMAC-SHA256 keyed by the SHA-256 of the signing key.
#[test]
fn connectwise_manage_callbacks() {
    let cw = declaration(CW);
    let body = json!({
        "Action": "updated",
        "Type": "ticket",
        "ID": 4711,
        "CompanyId": "contoso",
        "MemberId": "jsmith",
        "FromUrl": "na.myconnectwise.net",
        "Entity": "{\"id\":4711,\"summary\":\"Printer offline\"}",
        "Metadata": { "key_url": "https://api-na.myconnectwise.net/v4_6_release/callback/key/abc" }
    });
    let read = read_events(
        &huxley_expr::Engine::new(),
        &cw,
        &body,
        &json!({}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].event_type.as_deref(), Some("ticket.updated"));
    assert_eq!(read[0].dedupe_key, None);

    let raw = body.to_string();
    let key = ring::digest::digest(&ring::digest::SHA256, b"signing-key-from-key-url");
    let tag = base64::engine::general_purpose::STANDARD.encode(
        hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, key.as_ref()),
            raw.as_bytes(),
        )
        .as_ref(),
    );
    let headers = [("x-content-signature".to_owned(), tag)].into();
    let query = std::collections::BTreeMap::new();
    let request = Request {
        query: &query,
        headers: &headers,
        body: raw.as_bytes(),
        now: 0,
    };
    assert_eq!(
        verify(&cw.verify, "signing-key-from-key-url", &request, &[]),
        Ok(())
    );
    assert!(verify(&cw.verify, "another-key", &request, &[]).is_err());
    // The key URL must stay on ConnectWise's hosts.
    let huxley_integrations::events::Secret::KeyUrl(k) = cw.verify.secret() else {
        panic!("ConnectWise fetches its key");
    };
    let base = Some("https://api-na.myconnectwise.net/v4_6_release/apis/3.0");
    assert!(huxley_triggers::integration_events::key_url_allowed(
        "https://api-eu.myconnectwise.net/v4_6_release/callback/key/abc",
        base,
        &k.hosts
    ));
    assert!(!huxley_triggers::integration_events::key_url_allowed(
        "https://attacker.example/key",
        base,
        &k.hosts
    ));
}

fn graph_body(items: &[Value]) -> Value {
    json!({ "value": items })
}

/// Microsoft Graph change notifications (a batch, each with the
/// subscription's `clientState`) and lifecycle notifications.
#[test]
fn microsoft_graph_notifications() {
    let graph = declaration(GRAPH);
    let body = graph_body(&[
        json!({
            "id": "lsgTZMr9KwAAA",
            "subscriptionId": "7f105c7d-2dc5-4530-97cd-4e7ae6534c07",
            "subscriptionExpirationDateTime": "2026-12-12T22:11:09.952Z",
            "clientState": "s3cret",
            "changeType": "updated",
            "resource": "Users/0c8f2a8e-2d6b-4b0e-9b4f-1f1c0b6f6a11",
            "tenantId": "84bd8158-6d4d-4958-8b9f-9d6445542f95",
            "resourceData": { "@odata.type": "#Microsoft.Graph.User", "id": "0c8f2a8e" }
        }),
        json!({
            "subscriptionId": "7f105c7d-2dc5-4530-97cd-4e7ae6534c07",
            "subscriptionExpirationDateTime": "2026-12-12T22:11:09.952Z",
            "clientState": "s3cret",
            "lifecycleEvent": "reauthorizationRequired",
            "tenantId": "84bd8158-6d4d-4958-8b9f-9d6445542f95"
        }),
    ]);
    let read = read_events(
        &huxley_expr::Engine::new(),
        &graph,
        &body,
        &json!({}),
        &json!({}),
    )
    .unwrap();
    let types: Vec<_> = read.iter().map(|e| e.event_type.clone().unwrap()).collect();
    assert_eq!(types, ["users.updated", "reauthorizationRequired"]);
    assert_eq!(read[0].dedupe_key.as_deref(), Some("lsgTZMr9KwAAA"));
    assert_eq!(read[1].dedupe_key, None);
    let items: Vec<Value> = read.iter().map(|e| e.payload.clone()).collect();
    let none = std::collections::BTreeMap::new();
    let request = Request {
        query: &none,
        headers: &none,
        body: b"",
        now: 0,
    };
    assert_eq!(verify(&graph.verify, "s3cret", &request, &items), Ok(()));
    assert!(verify(&graph.verify, "other", &request, &items).is_err());
    let subscription = graph.subscription.as_ref().unwrap();
    assert_eq!(subscription.renew_on, ["reauthorizationRequired"]);
    assert_eq!(subscription.resubscribe_on, ["subscriptionRemoved"]);
}
