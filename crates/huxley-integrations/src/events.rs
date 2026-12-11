//! Integration events (ADR-129): how an integration's callbacks (an RMM
//! saying a device went offline, a PSA saying a ticket changed) are
//! verified and read, and, optionally, how Huxley registers for them with
//! the vendor.
//!
//! A declaration lives in the integration's overlay (`events`), or in the
//! spec itself as a top-level `x-huxley-events` extension; the overlay's
//! wins. Each connection then gets its own inbound URL,
//! `/hooks/c/<connection id>/<token>`. What arrives is verified, recorded in
//! the event inbox and dispatched to workflows with an `integration_event`
//! trigger; it never goes anywhere else.
//!
//! Paths and expressions are evaluated against `{ body, headers, query,
//! item }`: `item` is one event of a batch (see [`Events::items`]), or the
//! body when there are no batches. A path is dotted (`body.Action`); a value
//! containing `{{` is a Huxley expression (`{{ item.lifecycleEvent or
//! item.changeType }}`).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::Definition;

/// Most event types one declaration lists.
pub const MAX_TYPES: usize = 500;

/// An integration's events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(title = "Huxley integration events v1")]
pub struct Events {
    /// How a callback proves it came from the vendor.
    pub verify: Verify,
    /// A handshake to answer before anything else, such as Microsoft
    /// Graph's `validationToken`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handshake: Option<Handshake>,
    /// Where a batch's events are, e.g. `body.value`: each element becomes
    /// its own event. By default the body is one event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<String>,
    /// Where an event's type is: a dotted path (`body.Action`) or an
    /// expression (`{{ body.Type | lower }}.{{ body.Action | lower }}`).
    #[serde(rename = "type")]
    pub event_type: String,
    /// The types this integration sends, for the trigger picker and the
    /// docs. Events of other types are still recorded and dispatched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<EventType>,
    /// Where an event's unique id is (a path or an expression). An event
    /// whose id was already received for the connection is a duplicate:
    /// recorded once, dispatched once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dedupe: Option<String>,
    /// How Huxley registers for events with the vendor. Without it, the
    /// connection's page shows the URL (and secret) to paste into the
    /// vendor's settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription: Option<Subscription>,
}

/// One kind of event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EventType {
    /// What the type path or expression gives for it, e.g. `ticket.added`.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Values the subscription's calls read as `params` when subscribing
    /// per type, e.g. `{ "resource": "users", "changeType": "updated" }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Json>,
}

/// How a callback is verified. Every callback must pass, and the URL's
/// token is checked as well.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Verify {
    /// An HMAC of the raw body in a header.
    Hmac {
        #[serde(default)]
        algorithm: huxley_hwf::HmacAlgorithm,
        /// The header holding the signature, e.g. `x-content-signature`.
        header: String,
        /// Text before the signature, e.g. `sha256=`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prefix: Option<String>,
        /// A signed timestamp header: the message is then
        /// `{timestamp}.{body}`, and requests more than 5 minutes off are
        /// refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timestamp_header: Option<String>,
        /// The HMAC key is the SHA-256 digest of the secret rather than the
        /// secret itself (`ConnectWise` Manage).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        hash_key: bool,
        secret: Secret,
    },
    /// A shared secret sent as it is in a header.
    Header { header: String, secret: Secret },
    /// A secret Huxley gave the vendor when subscribing, echoed in every
    /// event at `path` (Microsoft Graph's `clientState`). Each event of a
    /// batch must carry it.
    ClientState { path: String, secret: Secret },
}

impl Verify {
    pub const fn secret(&self) -> &Secret {
        match self {
            Self::Hmac { secret, .. }
            | Self::Header { secret, .. }
            | Self::ClientState { secret, .. } => secret,
        }
    }

    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Hmac { .. } => "hmac",
            Self::Header { .. } => "header",
            Self::ClientState { .. } => "client_state",
        }
    }
}

/// Where a verification secret comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Secret {
    /// Huxley generates one for each connection. Subscriptions send it to
    /// the vendor (`secret` in their calls); without a subscription, an
    /// administrator copies it from the connection's page.
    Generated,
    /// A secret field of the connection, e.g. `webhook_secret`. Connections
    /// to the integration accept the field, whatever their auth scheme.
    Field(String),
    /// The callback says where to fetch the key (`ConnectWise` Manage's
    /// `Metadata.key_url`).
    KeyUrl(KeyUrl),
}

/// A signing key fetched from a URL the callback names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeyUrl {
    /// Where the URL is, e.g. `body.Metadata.key_url`.
    pub path: String,
    /// The answer's field holding the key, e.g. `signing_key`.
    pub field: String,
    /// Hosts the URL may be on besides the connection's own: exact names,
    /// or `*.example.com` for any subdomain. The URL must be `https`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
}

/// A handshake answered before verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Handshake {
    /// The query parameter carrying a token to echo back as `text/plain`
    /// (`validationToken`). Nothing is recorded or dispatched.
    pub query: String,
}

/// How Huxley registers for events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Subscription {
    /// One vendor subscription per connection (default) or per event type
    /// in use.
    #[serde(default)]
    pub per: SubscribePer,
    pub subscribe: Call,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsubscribe: Option<Call>,
    /// For subscriptions that expire, such as Microsoft Graph's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renew: Option<Call>,
    /// How long to ask for, e.g. `2d` (the calls read it as `expires_at`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifetime: Option<String>,
    /// Renew this long before a subscription expires (default: a quarter
    /// of its lifetime).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renew_before: Option<String>,
    /// Event types that mean "renew now", e.g. `reauthorizationRequired`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub renew_on: Vec<String>,
    /// Event types that mean the vendor dropped the subscription, e.g.
    /// `subscriptionRemoved`: Huxley subscribes again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resubscribe_on: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubscribePer {
    #[default]
    Connection,
    Type,
}

/// A call to one of the integration's actions. `with` holds its inputs
/// (strings may be expressions) and can read:
///
/// - `url`: the connection's inbound URL
/// - `secret`: the verification secret (for `clientState`)
/// - `events`: the event types the workflows want
/// - `type`, `params`: the type, when subscribing per type
/// - `expires_at`: now plus `lifetime`, as RFC 3339
/// - `subscription`: `{ id, expires_at }`, for renew and unsubscribe
/// - `connection`: `{ id, key, name }`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Call {
    /// The action's key.
    pub action: String,
    #[serde(default, rename = "with", skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Json>,
    /// Where the vendor's subscription id is in the response (subscribe),
    /// e.g. `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Where the new expiry is in the response, e.g. `expirationDateTime`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl Events {
    /// Checks the declaration against the definition it's for: every
    /// path set, the actions it calls exist. `(field, message)` on failure.
    pub fn check(&self, definition: &Definition) -> Result<(), (String, String)> {
        let bad = |at: &str, message: &str| Err((format!("events.{at}"), message.to_owned()));
        let empty = |s: &str| s.trim().is_empty();
        if empty(&self.event_type) {
            return bad("type", "where the event's type is: a path or an expression");
        }
        match &self.verify {
            Verify::Hmac { header, .. } | Verify::Header { header, .. } if empty(header) => {
                return bad("verify.header", "is required");
            }
            Verify::ClientState { path, .. } if empty(path) => {
                return bad("verify.path", "is required");
            }
            _ => {}
        }
        match self.verify.secret() {
            Secret::Field(name) if !valid_field(name) => {
                return bad(
                    "verify.secret.field",
                    "a field name: letters, digits and underscores",
                );
            }
            Secret::KeyUrl(k) if empty(&k.path) || empty(&k.field) => {
                return bad("verify.secret.keyUrl", "path and field are required");
            }
            Secret::KeyUrl(_) if !matches!(self.verify, Verify::Hmac { .. }) => {
                return bad("verify.secret", "a key URL only works with hmac");
            }
            _ => {}
        }
        if let Some(h) = &self.handshake
            && empty(&h.query)
        {
            return bad("handshake.query", "is required");
        }
        if self.types.len() > MAX_TYPES {
            return bad("types", "at most 500");
        }
        let mut seen = std::collections::BTreeSet::new();
        for (i, t) in self.types.iter().enumerate() {
            if empty(&t.name) || t.name.chars().count() > 200 {
                return bad(&format!("types[{i}].name"), "1 to 200 characters");
            }
            if !seen.insert(t.name.as_str()) {
                return bad(&format!("types[{i}].name"), "listed twice");
            }
        }
        if let Some(s) = &self.subscription {
            let calls = [
                ("subscribe", Some(&s.subscribe)),
                ("unsubscribe", s.unsubscribe.as_ref()),
                ("renew", s.renew.as_ref()),
            ];
            for (name, call) in calls {
                let Some(call) = call else { continue };
                if !definition.actions.iter().any(|a| a.key == call.action) {
                    return bad(
                        &format!("subscription.{name}.action"),
                        &format!("the integration has no action {:?}", call.action),
                    );
                }
            }
            if s.subscribe.id.as_deref().is_none_or(empty) {
                return bad(
                    "subscription.subscribe.id",
                    "where the subscription's id is in the response",
                );
            }
            for (name, value) in [("lifetime", &s.lifetime), ("renewBefore", &s.renew_before)] {
                if let Some(v) = value
                    && huxley_hwf::duration::parse(v).is_none()
                {
                    return bad(&format!("subscription.{name}"), "a duration, e.g. 2d");
                }
            }
            if s.renew.is_some() && s.lifetime.is_none() {
                return bad(
                    "subscription.lifetime",
                    "subscriptions that are renewed need a lifetime",
                );
            }
        }
        Ok(())
    }

    /// The type's declared parameters, if it's listed.
    pub fn params(&self, name: &str) -> Option<&Json> {
        self.types
            .iter()
            .find(|t| t.name == name)
            .and_then(|t| t.params.as_ref())
    }
}

fn valid_field(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The value at a dotted path (`body.Metadata.key_url`); array elements by
/// index (`body.value.0`). The whole value for an empty path.
pub fn at<'a>(value: &'a Json, path: &str) -> Option<&'a Json> {
    path.split('.')
        .filter(|p| !p.is_empty())
        .try_fold(value, |v, part| match v {
            Json::Array(items) => part.parse::<usize>().ok().and_then(|i| items.get(i)),
            _ => v.get(part),
        })
}

/// Whether a declared path or expression is an expression.
pub fn is_expression(text: &str) -> bool {
    text.contains("{{")
}

/// A scalar as text: strings as they are, numbers and booleans printed.
pub fn as_text(value: &Json) -> Option<String> {
    match value {
        Json::String(s) if !s.is_empty() => Some(s.clone()),
        Json::Number(n) => Some(n.to_string()),
        Json::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// The published JSON Schema (`schemas/integration-events/v1.json`).
pub fn json_schema() -> Json {
    let mut schema = schemars::schema_for!(Events).to_value();
    if let Some(object) = schema.as_object_mut() {
        object.insert(
            "$id".into(),
            "https://usehuxley.io/schemas/integration-events/v1.json".into(),
        );
    }
    sorted(schema)
}

fn sorted(value: Json) -> Json {
    match value {
        Json::Object(map) => {
            let entries: BTreeMap<String, Json> =
                map.into_iter().map(|(k, v)| (k, sorted(v))).collect();
            Json::Object(entries.into_iter().collect())
        }
        Json::Array(items) => Json::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn definition(actions: &[&str]) -> Definition {
        serde_json::from_value(json!({
            "title": "T", "version": "1", "description": null, "sourceFormat": "3.1.0",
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
    fn declarations_read_and_check() {
        let events: Events = serde_json::from_value(json!({
            "verify": { "type": "client_state", "path": "item.clientState", "secret": "generated" },
            "handshake": { "query": "validationToken" },
            "items": "body.value",
            "type": "{{ item.lifecycleEvent or item.changeType }}",
            "dedupe": "item.id",
            "types": [{ "name": "updated", "params": { "resource": "users" } }],
            "subscription": {
                "per": "type",
                "subscribe": { "action": "create", "with": { "clientState": "{{ secret }}" }, "id": "id", "expiresAt": "expirationDateTime" },
                "renew": { "action": "update" },
                "lifetime": "2d",
                "renewOn": ["reauthorizationRequired"]
            }
        }))
        .unwrap();
        assert_eq!(events.verify.secret(), &Secret::Generated);
        assert_eq!(
            events.params("updated"),
            Some(&json!({ "resource": "users" }))
        );
        assert!(events.check(&definition(&["create", "update"])).is_ok());
        let (at, _) = events.check(&definition(&["create"])).unwrap_err();
        assert_eq!(at, "events.subscription.renew.action");

        let mut no_lifetime = events.clone();
        no_lifetime.subscription.as_mut().unwrap().lifetime = None;
        assert!(
            no_lifetime
                .check(&definition(&["create", "update"]))
                .is_err()
        );

        // Unknown fields are refused.
        assert!(
            serde_json::from_value::<Events>(json!({
                "verify": { "type": "header", "header": "X", "secret": "generated", "extra": 1 },
                "type": "body.t"
            }))
            .is_err()
        );
    }

    #[test]
    fn secrets_have_three_shapes() {
        for (value, expected) in [
            (json!("generated"), Secret::Generated),
            (
                json!({ "field": "webhook_secret" }),
                Secret::Field("webhook_secret".into()),
            ),
            (
                json!({ "keyUrl": { "path": "body.Metadata.key_url", "field": "signing_key" } }),
                Secret::KeyUrl(KeyUrl {
                    path: "body.Metadata.key_url".into(),
                    field: "signing_key".into(),
                    hosts: vec![],
                }),
            ),
        ] {
            assert_eq!(serde_json::from_value::<Secret>(value).unwrap(), expected);
        }
        let header = Events {
            verify: Verify::Header {
                header: "X-Secret".into(),
                secret: Secret::KeyUrl(KeyUrl {
                    path: "a".into(),
                    field: "b".into(),
                    hosts: vec![],
                }),
            },
            handshake: None,
            items: None,
            event_type: "body.type".into(),
            types: vec![],
            dedupe: None,
            subscription: None,
        };
        assert!(header.check(&definition(&[])).is_err());
    }

    #[test]
    fn paths() {
        let v =
            json!({ "body": { "value": [{ "id": 7 }], "Metadata": { "key_url": "https://x" } } });
        assert_eq!(at(&v, "body.value.0.id"), Some(&json!(7)));
        assert_eq!(at(&v, "body.Metadata.key_url"), Some(&json!("https://x")));
        assert_eq!(at(&v, "body.nope"), None);
        assert_eq!(at(&v, ""), Some(&v));
        assert_eq!(as_text(&json!(7)).as_deref(), Some("7"));
        assert!(is_expression("{{ item.x }}"));
    }
}
