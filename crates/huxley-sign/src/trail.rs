//! Each envelope's audit trail (ADR-136): insert-only events, each hashed
//! with the one before it. `hash = SHA-256(prev_hash ‖ canonical JSON)`;
//! the first event's `prev_hash` is the SHA-256 of the envelope id. The
//! envelope keeps the head (`audit_seq`, `audit_hash`), and Huxley's own
//! audit log records it when the envelope completes.

use serde::Serialize;
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::SignResult;

/// Who did it, from where.
#[derive(Debug, Clone, Default)]
pub struct Origin {
    pub recipient_id: Option<Uuid>,
    pub actor_id: Option<Uuid>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

impl Origin {
    /// Staff (or the system) acting through a request.
    pub fn staff(ctx: &huxley_core::RequestContext) -> Self {
        Self {
            recipient_id: None,
            actor_id: ctx.actor.id(),
            ip: ctx.ip.map(|i| i.to_string()),
            user_agent: ctx.user_agent.clone(),
        }
    }

    /// A signer acting through their link.
    pub fn signer(recipient: Uuid, ctx: &huxley_core::RequestContext) -> Self {
        Self {
            recipient_id: Some(recipient),
            actor_id: ctx.actor.id(),
            ip: ctx.ip.map(|i| i.to_string()),
            user_agent: ctx.user_agent.clone(),
        }
    }

    pub fn system() -> Self {
        Self::default()
    }
}

/// An event as listed.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = SignEvent)]
pub struct Event {
    pub seq: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    pub kind: String,
    pub recipient_id: Option<Uuid>,
    /// The recipient's name, when it's theirs.
    pub recipient_name: Option<String>,
    pub actor_id: Option<Uuid>,
    pub actor_name: Option<String>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub details: Json,
    pub prev_hash: String,
    pub hash: String,
}

/// The trail with whether it re-hashes.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = SignTrail)]
pub struct Trail {
    pub events: Vec<Event>,
    /// Every event's hash recomputes and links to the one before, and the
    /// last is the envelope's head.
    pub valid: bool,
    pub head: Option<String>,
}

/// JSON with object keys sorted, recursively, without spaces.
pub fn canonical(value: &Json) -> String {
    match value {
        Json::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}:{}", Json::String(k.clone()), canonical(&map[k])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Json::Array(items) => format!(
            "[{}]",
            items.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

fn genesis(envelope: Uuid) -> String {
    crate::sha256_hex(envelope.as_bytes())
}

/// Postgres keeps microseconds.
fn micros(t: OffsetDateTime) -> OffsetDateTime {
    t.replace_nanosecond(t.nanosecond() / 1000 * 1000)
        .unwrap_or(t)
}

#[allow(clippy::too_many_arguments)]
fn hash_of(
    prev: &str,
    envelope: Uuid,
    seq: i32,
    at: OffsetDateTime,
    kind: &str,
    origin: (Option<Uuid>, Option<Uuid>, Option<&str>, Option<&str>),
    details: &Json,
) -> String {
    let body = json!({
        "envelope": envelope,
        "seq": seq,
        "at": at.format(&Rfc3339).unwrap_or_default(),
        "kind": kind,
        "recipient": origin.0,
        "actor": origin.1,
        "ip": origin.2,
        "userAgent": origin.3,
        "details": details,
    });
    let mut input = prev.as_bytes().to_vec();
    input.extend(canonical(&body).as_bytes());
    crate::sha256_hex(&input)
}

/// Appends an event to `envelope`'s trail (locking the envelope row).
///
/// # Errors
/// Database errors.
pub async fn append(
    conn: &mut PgConnection,
    envelope: Uuid,
    kind: &str,
    origin: &Origin,
    details: Json,
) -> SignResult<String> {
    let (org_id, seq, head): (Uuid, i32, Option<String>) = sqlx::query_as(
        "SELECT org_id, audit_seq, audit_hash FROM sign_envelopes WHERE id = $1 FOR UPDATE",
    )
    .bind(envelope)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(crate::SignError::NotFound)?;
    let prev = head.unwrap_or_else(|| genesis(envelope));
    let seq = seq + 1;
    let at = micros(OffsetDateTime::now_utc());
    let ua = origin.user_agent.as_deref().map(|u| {
        u.chars()
            .take(huxley_core::context::MAX_USER_AGENT_LEN)
            .collect::<String>()
    });
    let hash = hash_of(
        &prev,
        envelope,
        seq,
        at,
        kind,
        (
            origin.recipient_id,
            origin.actor_id,
            origin.ip.as_deref(),
            ua.as_deref(),
        ),
        &details,
    );
    sqlx::query(
        "INSERT INTO sign_events (id, envelope_id, org_id, seq, at, kind, recipient_id, actor_id, ip, \
         user_agent, details, prev_hash, hash) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
    )
    .bind(huxley_core::new_id())
    .bind(envelope)
    .bind(org_id)
    .bind(seq)
    .bind(at)
    .bind(kind)
    .bind(origin.recipient_id)
    .bind(origin.actor_id)
    .bind(&origin.ip)
    .bind(&ua)
    .bind(&details)
    .bind(&prev)
    .bind(&hash)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE sign_envelopes SET audit_seq = $2, audit_hash = $3, updated_at = now() WHERE id = $1")
        .bind(envelope)
        .bind(seq)
        .bind(&hash)
        .execute(&mut *conn)
        .await?;
    Ok(hash)
}

/// The trail, checked.
///
/// # Errors
/// Database errors.
pub async fn read(conn: &mut PgConnection, envelope: Uuid) -> SignResult<Trail> {
    let events: Vec<Event> = sqlx::query_as(
        "SELECT e.seq, e.at, e.kind, e.recipient_id, r.name AS recipient_name, e.actor_id, \
         u.display_name AS actor_name, e.ip, e.user_agent, e.details, e.prev_hash, e.hash \
         FROM sign_events e LEFT JOIN sign_recipients r ON r.id = e.recipient_id \
         LEFT JOIN users u ON u.id = e.actor_id WHERE e.envelope_id = $1 ORDER BY e.seq",
    )
    .bind(envelope)
    .fetch_all(&mut *conn)
    .await?;
    let head: Option<String> =
        sqlx::query_scalar("SELECT audit_hash FROM sign_envelopes WHERE id = $1")
            .bind(envelope)
            .fetch_optional(&mut *conn)
            .await?
            .flatten();
    let mut prev = genesis(envelope);
    let mut valid = true;
    for (i, e) in events.iter().enumerate() {
        let expected = hash_of(
            &prev,
            envelope,
            e.seq,
            e.at,
            &e.kind,
            (
                e.recipient_id,
                e.actor_id,
                e.ip.as_deref(),
                e.user_agent.as_deref(),
            ),
            &e.details,
        );
        if e.prev_hash != prev || e.hash != expected || usize::try_from(e.seq).ok() != Some(i + 1) {
            valid = false;
        }
        prev.clone_from(&e.hash);
    }
    if events.last().map(|e| &e.hash) != head.as_ref() {
        valid = false;
    }
    Ok(Trail {
        events,
        valid,
        head,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_json_sorts_keys_at_every_level() {
        let v = json!({"b": 1, "a": {"d": [1, {"z": 2, "y": null}], "c": "x"}});
        assert_eq!(
            canonical(&v),
            r#"{"a":{"c":"x","d":[1,{"y":null,"z":2}]},"b":1}"#
        );
    }
}
