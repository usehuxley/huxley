//! The certificate of completion (ADR-136): who signed, how they were
//! verified, from where, and the envelope's audit trail, laid out with
//! the report designer's blocks.

use std::collections::BTreeMap;

use base64::Engine as _;
use serde_json::{Value as Json, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::envelopes::{Envelope, Kind, Role};
use crate::trail::Event;
use crate::{SignError, SignResult};

/// A recipient's adopted signature (PNG), for the certificate.
pub type Signatures = BTreeMap<uuid::Uuid, Vec<u8>>;

fn when(t: Option<OffsetDateTime>) -> String {
    t.map_or_else(
        || "—".into(),
        |t| {
            let t = t.to_offset(time::UtcOffset::UTC);
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
                t.year(),
                u8::from(t.month()),
                t.day(),
                t.hour(),
                t.minute(),
                t.second()
            )
        },
    )
}

fn verification(v: Option<&str>) -> &'static str {
    match v {
        Some("email_code") => "Emailed code",
        Some("huxley_sign_in") => "Signed in to Huxley",
        Some("portal_sign_in") => "Signed in to the portal",
        Some("email_link") => "Emailed link",
        _ => "—",
    }
}

fn event_label(kind: &str) -> String {
    match kind {
        "created" => "Created".into(),
        "sent" => "Sent".into(),
        "emailed" => "Emailed signing link".into(),
        "viewed" => "Opened".into(),
        "consented" => "Agreed to electronic records".into(),
        "code_sent" => "Code emailed".into(),
        "code_verified" => "Code verified".into(),
        "downloaded" => "Downloaded".into(),
        "signed" => "Signed".into(),
        "declined" => "Declined".into(),
        "reminded" => "Reminded".into(),
        "voided" => "Voided".into(),
        "expired" => "Expired".into(),
        "completed" => "Completed".into(),
        other => other.replace('_', " "),
    }
}

/// The template's context.
pub fn context(env: &Envelope, sender: &str, events: &[Event], signatures: &Signatures) -> Json {
    let recipients: Vec<Json> = env
        .recipients
        .iter()
        .map(|r| {
            let signature = signatures.get(&r.id).map(|png| {
                format!(
                    "data:image/png;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(png)
                )
            });
            let mut facts = vec![
                json!(["Step", r.step.to_string()]),
                json!(["Sent", when(r.sent_at)]),
                json!(["Opened", when(r.viewed_at)]),
            ];
            if r.role == Role::Signer {
                facts.push(json!(["Consented", when(r.consented_at)]));
                facts.push(json!(["Signed", when(r.signed_at)]));
                facts.push(json!(["Verified by", verification(r.verified_by.as_deref())]));
                if let Some(k) = &r.signature_kind {
                    facts.push(json!(["Signature", if k == "typed" { "Typed" } else { "Drawn" }]));
                }
                facts.push(json!(["IP address", r.ip.clone().unwrap_or_else(|| "—".into())]));
                facts.push(json!(["Browser", r.user_agent.clone().unwrap_or_else(|| "—".into())]));
            }
            json!({
                "name": r.name,
                "email": r.email,
                "kindLabel": match r.kind { Kind::Staff => "Staff", Kind::Contact => "Contact", Kind::External => "External" },
                "roleLabel": if r.role == Role::Signer { "Signer" } else { "Copy" },
                "signature": signature,
                "facts": facts,
            })
        })
        .collect();
    let events: Vec<Json> = events
        .iter()
        .map(|e| {
            json!({
                "seq": e.seq,
                "at": when(Some(e.at)),
                "kind": event_label(&e.kind),
                "who": e.recipient_name.clone().or_else(|| e.actor_name.clone()).unwrap_or_else(|| "Huxley".into()),
                "ip": e.ip.clone().unwrap_or_default(),
            })
        })
        .collect();
    json!({
        "e": {
            "id": env.id,
            "title": env.title,
            "trailHead": env.audit_hash,
            "facts": [
                ["Envelope", env.id.to_string()],
                ["Document", env.document_name],
                ["Original SHA-256", env.document_sha256.clone().unwrap_or_default()],
                ["Pages", env.pages.len().to_string()],
                ["Organization", env.org_name],
                ["Sent by", sender],
                ["Sent", when(env.sent_at)],
                ["Completed", when(env.completed_at)],
            ],
        },
        "recipients": recipients,
        "events": events,
        "generatedAt": OffsetDateTime::now_utc().format(&Rfc3339).unwrap_or_default(),
    })
}

/// Renders the certificate as a PDF.
///
/// # Errors
/// The template failed (a bug).
pub fn render(context: &Json) -> SignResult<Vec<u8>> {
    let spec: huxley_reports::ReportSpec =
        serde_saphyr::from_str(include_str!("../assets/certificate.yaml"))
            .map_err(|e| SignError::Internal(format!("certificate template: {e}")))?;
    let template = spec.template();
    let out = huxley_reports::render(
        &template,
        &BTreeMap::new(),
        context,
        spec.page.setup(),
        "Certificate of Completion",
    )
    .map_err(|e| SignError::Internal(format!("certificate: {e}")))?;
    Ok(out.pdf)
}
