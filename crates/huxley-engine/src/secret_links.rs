//! The `core.secret_link.create` step (ADR-148): a one-time link for a
//! password or a file (sc-325: from a `storage.get` step, say), made on
//! the server. The step does the browser's part itself:
//! it encrypts the text with a new key and puts the key in the link's
//! `#fragment`; Huxley keeps only the ciphertext (sealed again at rest)
//! and never the key. The step's input and output are sealed in the run's
//! history (see `walk::external` and `step::record`).

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_secret_links::{self as links, LinkError, NewLink, Plain, PlainFile};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::walk::error;

fn internal(e: impl std::fmt::Display) -> Json {
    error("internal", e.to_string())
}

fn uuid_field(input: &Json, field: &str) -> Result<Option<Uuid>, Json> {
    match &input[field] {
        Json::Null => Ok(None),
        Json::String(s) if s.trim().is_empty() => Ok(None),
        Json::String(s) => s
            .trim()
            .parse()
            .map(Some)
            .map_err(|_| error("input", format!("{field} isn't an id"))),
        _ => Err(error("input", format!("{field} isn't an id"))),
    }
}

fn int_field(input: &Json, field: &str) -> Result<Option<i32>, Json> {
    match &input[field] {
        Json::Null => Ok(None),
        Json::Number(n) => n
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| error("input", format!("{field} is a whole number"))),
        Json::String(s) => s
            .trim()
            .parse()
            .map(Some)
            .map_err(|_| error("input", format!("{field} is a whole number"))),
        _ => Err(error("input", format!("{field} is a whole number"))),
    }
}

fn text_field(input: &Json, field: &str) -> Option<String> {
    match &input[field] {
        Json::Null => None,
        Json::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

const FILE_SHAPE: &str = "file is an object with its content as base64 (or content and encoding, like a storage.get step's output), and an optional name and content_type";

/// The `file` input: `{ base64 }` or `{ content, encoding }` (a
/// `storage.get` output as it is), with an optional `name` (default: the
/// last part of `key`) and `content_type`.
fn file_field(input: &Json) -> Result<Option<PlainFile>, Json> {
    let file = &input["file"];
    if file.is_null() {
        return Ok(None);
    }
    let Json::Object(fields) = file else {
        return Err(error("input", FILE_SHAPE));
    };
    let base64 = |text: &str| {
        let compact: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        STANDARD
            .decode(compact)
            .map_err(|_| error("input", "file's base64 isn't valid base64"))
    };
    let data = match (
        fields.get("base64"),
        fields.get("content"),
        fields.get("encoding").and_then(Json::as_str),
    ) {
        (Some(Json::String(b)), _, _) => base64(b)?,
        (None, Some(Json::String(c)), Some("base64")) => base64(c)?,
        (None, Some(Json::String(c)), None | Some("text")) => c.as_bytes().to_vec(),
        (None, Some(value), Some("json")) => serde_json::to_vec(value).map_err(internal)?,
        _ => return Err(error("input", FILE_SHAPE)),
    };
    let text = |field: &str| fields.get(field).and_then(Json::as_str).map(str::trim);
    let name = text("name")
        .filter(|n| !n.is_empty())
        .or_else(|| {
            text("key")
                .and_then(|k| k.rsplit('/').next())
                .filter(|n| !n.is_empty())
        })
        .unwrap_or("file");
    // Only a file's own name, never a path.
    let name: String = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("file")
        .chars()
        .filter(|c| !c.is_control())
        .take(255)
        .collect();
    let content_type = text("content_type")
        .filter(|t| !t.is_empty() && t.len() <= 255)
        .unwrap_or("application/octet-stream")
        .to_owned();
    Ok(Some(PlainFile {
        name,
        content_type,
        data,
    }))
}

impl Engine {
    /// `core.secret_link.create`: makes a link for `text` and/or `file` at
    /// the run's organization (or `org_id` below it). Output: `{id, url, expires_at,
    /// views}`; the URL holds the key.
    pub(crate) async fn secret_link_create(
        &self,
        run_id: Uuid,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let text = text_field(input, "text").filter(|t| !t.is_empty());
        let file = file_field(input)?;
        if text.is_none() && file.is_none() {
            return Err(error("input", "text or file is required"));
        }
        if text
            .as_ref()
            .is_some_and(|t| t.chars().count() > links::MAX_TEXT_CHARS)
        {
            return Err(error(
                "input",
                format!("text is at most {} characters", links::MAX_TEXT_CHARS),
            ));
        }
        let subtree = self.subtree(org_id).await?;
        let target = uuid_field(input, "org_id")?.unwrap_or(org_id);
        if !subtree.contains(&target) {
            return Err(error(
                "input",
                "org_id must be the run's organization or one below it",
            ));
        }
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, links::MODULE, target)
            .await
            .map_err(internal)?;
        let base = links::portal_base(&mut tx, target, self.portal_url.as_deref()).await;
        tx.commit().await.map_err(internal)?;
        if !on {
            return Err(error(
                "module_disabled",
                "the secret_links module is turned off there",
            ));
        }
        let base = base.ok_or_else(|| {
            error(
                "configuration",
                "secret links open in the client portal: set its address (http.portal_public_url) or the organization's portal domain",
            )
        })?;
        let hours = match text_field(input, "expires_in") {
            None => None,
            Some(d) => {
                let parsed = huxley_hwf::duration::parse(d.trim())
                    .ok_or_else(|| error("input", "expires_in is a duration, e.g. 24h"))?;
                Some(
                    i32::try_from(parsed.as_secs().div_ceil(3600))
                        .unwrap_or(i32::MAX)
                        .max(1),
                )
            }
        };
        let retrieval_step = match &input["retrieval_step"] {
            Json::Null => None,
            Json::Bool(b) => Some(*b),
            _ => return Err(error("input", "retrieval_step is true or false")),
        };
        let has_file = file.is_some();
        let (payload, key) = links::seal_payload(&Plain { text, file }).map_err(internal)?;
        let new = NewLink {
            org_id: target,
            payload,
            has_file,
            label: text_field(input, "label"),
            views: int_field(input, "views")?,
            expires_in_hours: hours,
            passphrase: text_field(input, "passphrase"),
            contact_id: uuid_field(input, "contact_id")?,
            retrieval_step,
            ticket_id: uuid_field(input, "ticket_id")?,
            vault_item_id: None,
        };
        let ctx = RequestContext::system(Via::Workflow);
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let created = links::create(&mut tx, &ctx, &self.crypto, &new, Some(run_id))
            .await
            .map_err(|e| match e {
                LinkError::Invalid { field, message } => {
                    error("input", format!("{field}: {message}"))
                }
                other => internal(other),
            })?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({
            "id": created.link.id,
            "url": links::url(&base, &created.token, Some(key.as_str())),
            "expires_at": created.link.expires_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
            "views": created.link.max_views,
        }))
    }
}
