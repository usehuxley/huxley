//! The `core.email` step: sends an email to any address through the
//! instance's email (SMTP or Microsoft Graph, set up under Settings →
//! Email). Each recipient gets their own copy, so they don't see each other.
//! With a `link`, it's Huxley's simple layout with a button; a path links
//! into the client portal of the run's organization. Besides addresses,
//! `to` takes `contact:<id>` (a contact at the run's organization or below)
//! and `client_approvers` (the run's company's client approvers and client
//! admins in the portal), so a workflow can write to a client without
//! looking their address up.

use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::walk::error;

/// Most recipients one step sends to.
pub const MAX_RECIPIENTS: usize = 20;

/// A plausible single address: no display names, lists or headers.
fn address(text: &str) -> Option<&str> {
    let text = text.trim();
    let (local, domain) = text.split_once('@')?;
    let ok = !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && text.len() <= 254
        && !text
            .contains(|c: char| c.is_whitespace() || c.is_control() || "<>,;:\\\"()[]".contains(c))
        && text.matches('@').count() == 1;
    ok.then_some(text)
}

fn recipients(to: &Json, resolved: &[(String, Vec<String>)]) -> Result<Vec<String>, Json> {
    let given: Vec<&Json> = match to {
        Json::Array(items) => items.iter().collect(),
        one => vec![one],
    };
    let mut out = Vec::new();
    let mut add = |address: &str| {
        if !out.iter().any(|a: &String| a.eq_ignore_ascii_case(address)) {
            out.push(address.to_owned());
        }
    };
    for item in given {
        let text = item.as_str().unwrap_or_default().trim();
        if let Some((_, found)) = resolved.iter().find(|(name, _)| name == text) {
            for a in found {
                add(a);
            }
            continue;
        }
        let Some(address) = address(text) else {
            return Err(error("input", format!("{text:?} isn't an email address")));
        };
        add(address);
    }
    if out.is_empty() {
        return Err(error(
            "input",
            "`to` needs at least one address (the contacts or client approvers named have none)",
        ));
    }
    if out.len() > MAX_RECIPIENTS {
        return Err(error(
            "input",
            format!("at most {MAX_RECIPIENTS} recipients per step"),
        ));
    }
    Ok(out)
}

/// The `contact:<id>` and `client_approvers` entries of `to`.
fn named(to: &Json) -> Vec<String> {
    let given: Vec<&Json> = match to {
        Json::Array(items) => items.iter().collect(),
        one => vec![one],
    };
    given
        .into_iter()
        .filter_map(|v| v.as_str().map(str::trim))
        .filter(|t| *t == "client_approvers" || t.starts_with("contact:"))
        .map(str::to_owned)
        .collect()
}

impl Engine {
    /// The addresses of the contacts and client approvers `to` names, each
    /// with what named them. A contact must be at the run's organization
    /// or below; client approvers are the run's company's (client
    /// approvers and client admins with portal access).
    async fn email_contacts(
        &self,
        org_id: Uuid,
        to: &Json,
    ) -> Result<Vec<(String, Vec<String>)>, Json> {
        let names = named(to);
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let internal = |e: sqlx::Error| error("internal", e.to_string());
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(|e| error("internal", e.to_string()))?;
        let mut out = Vec::new();
        for name in names {
            let found: Vec<Option<String>> =
                if name == "client_approvers" {
                    sqlx::query_scalar(
                        "SELECT a.email FROM portal_accounts a WHERE a.org_id = $1 \
                        AND a.status IN ('invited', 'active') \
                        AND a.role IN ('client_approver', 'client_admin') ORDER BY a.email",
                    )
                    .bind(org_id)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(internal)?
                } else {
                    let id = name["contact:".len()..]
                        .trim()
                        .parse::<Uuid>()
                        .map_err(|_| error("input", format!("{name:?}: expected contact:<id>")))?;
                    let email: Option<Option<String>> =
                        sqlx::query_scalar("SELECT email FROM crm_contacts WHERE id = $1")
                            .bind(id)
                            .fetch_optional(&mut *tx)
                            .await
                            .map_err(internal)?;
                    vec![email.ok_or_else(|| {
                        error("not_found", format!("{name}: no such contact here"))
                    })?]
                };
            let found: Vec<String> = found
                .into_iter()
                .flatten()
                .filter_map(|e| address(&e).map(str::to_owned))
                .collect();
            out.push((name, found));
        }
        tx.commit()
            .await
            .map_err(|e| error("internal", e.to_string()))?;
        Ok(out)
    }

    /// Where an email's button goes: an `https://` (or `http://`) address
    /// as it is, or a path in `org_id`'s client portal.
    async fn email_link(&self, org_id: Uuid, link: &str) -> Result<String, Json> {
        let link = link.trim();
        if link.starts_with("https://") || link.starts_with("http://") {
            if link.contains(char::is_whitespace) {
                return Err(error("input", "`link` is one address"));
            }
            return Ok(link.to_owned());
        }
        if !link.starts_with('/') || link.starts_with("//") || link.contains(char::is_whitespace) {
            return Err(error(
                "input",
                "`link` is an https:// address or a path in the client portal",
            ));
        }
        let internal = |e: &dyn std::fmt::Display| error("internal", e.to_string());
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(|e| internal(&e))?;
        let base = self
            .portal_base(&mut tx, org_id)
            .await
            .map_err(|e| internal(&e))?;
        tx.commit().await.map_err(|e| internal(&e))?;
        let Some(base) = base else {
            return Err(error(
                "email",
                "links into the client portal need its address: set http.portal_public_url or the organization's portal domain",
            ));
        };
        Ok(format!("{}{link}", base.trim_end_matches('/')))
    }

    pub(crate) async fn send_email(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let Some(mailer) = self.mailer.as_ref().filter(|m| m.enabled()) else {
            return Err(error(
                "email",
                "email isn't set up on this instance (Settings → Email)",
            ));
        };
        let resolved = self.email_contacts(org_id, &input["to"]).await?;
        let to = recipients(&input["to"], &resolved)?;
        let subject = input["subject"].as_str().unwrap_or_default().trim();
        if subject.is_empty() || subject.contains(['\r', '\n']) {
            return Err(error("input", "`subject` is one line of text"));
        }
        let text = input["text"].as_str().unwrap_or_default().to_owned();
        let part = |key: &str| {
            input[key]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        if let Some(link) = part("link") {
            if part("html").is_some() {
                return Err(error("input", "use `html` or `link`, not both"));
            }
            let link = self.email_link(org_id, &link).await?;
            let button = part("button").unwrap_or_else(|| "Open".to_owned());
            let greeting = part("greeting").unwrap_or_default();
            let footer = part("footer").unwrap_or_default();
            for address in &to {
                let email = huxley_email::action_email(
                    address, subject, &greeting, &text, &button, &link, &footer,
                );
                if let Err(e) = mailer.send(email).await {
                    return Err(error("email", format!("sending to {address} failed: {e}")));
                }
            }
            return Ok(json!({ "sent": to.len(), "to": to }));
        }
        let html = input["html"].as_str().map_or_else(
            || {
                format!(
                    "<p>{}</p>",
                    huxley_email::escape_html(&text).replace('\n', "<br>")
                )
            },
            str::to_owned,
        );
        for address in &to {
            let email = huxley_email::Email {
                to: address.clone(),
                subject: subject.to_owned(),
                text: text.clone(),
                html: html.clone(),
                reply: None,
                attachments: Vec::new(),
                sender: None,
                list_unsubscribe: None,
                message_id: None,
            };
            if let Err(e) = mailer.send(email).await {
                return Err(error("email", format!("sending to {address} failed: {e}")));
            }
        }
        Ok(json!({ "sent": to.len(), "to": to }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_checked() {
        assert_eq!(
            recipients(&json!(["a@example.com", "A@example.com", "b@x.io"]), &[]).unwrap(),
            vec!["a@example.com", "b@x.io"]
        );
        for bad in [
            json!("no-at"),
            json!("Ada <a@example.com>"),
            json!("a@example.com, b@example.com"),
            json!("a@example.com\r\nBcc: x@evil.com"),
            json!("a@localhost"),
            json!([]),
            json!(null),
        ] {
            assert!(recipients(&bad, &[]).is_err(), "{bad}");
        }
        let many: Vec<String> = (0..21).map(|i| format!("u{i}@example.com")).collect();
        assert!(recipients(&json!(many), &[]).is_err());
    }
}
