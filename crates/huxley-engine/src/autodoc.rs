//! The auto-documentation steps (ADR-051): `core.kb.draft` drafts a
//! knowledge article (into review) from a ticket, optionally following a
//! knowledge template that `core.kb.template` reads, and
//! `core.time.suggest` suggests time for whoever resolved it.

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::walk::error;

fn internal(e: impl std::fmt::Display) -> Json {
    error("internal", e.to_string())
}

fn id(input: &Json, key: &str) -> Result<Option<Uuid>, Json> {
    match input[key].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => s
            .parse()
            .map(Some)
            .map_err(|_| error("input", format!("{key} isn't an id"))),
    }
}

/// A text input, trimmed; empty is none.
fn text(input: &Json, key: &str) -> Option<String> {
    input[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

impl Engine {
    /// `core.kb.draft`: a new article at `org_id` (default the run's), in
    /// review unless `submit` is false, linked to `ticket_id` if given.
    /// Output: `{ article_id, status }`.
    pub(crate) async fn kb_draft(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let at = id(input, "org_id")?.unwrap_or(org_id);
        let subtree = self.subtree(org_id).await?;
        if !subtree.contains(&at) {
            return Err(error("input", "org_id is outside the run's organization"));
        }
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        if !huxley_modules::is_active_at(&mut tx, huxley_knowledge::MODULE, at)
            .await
            .map_err(internal)?
        {
            return Err(error(
                "module_disabled",
                "The knowledge base is turned off for this organization",
            ));
        }
        let ctx = RequestContext::system(Via::Workflow);
        let kb = |e: huxley_knowledge::KbError| error("input", e.to_string());
        let mut title = input["title"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        let mut tags = vec!["ai-draft".to_owned()];
        let (mut category_id, mut visibility) = (None, None);
        if let Some(key) = text(input, "template") {
            let template = huxley_knowledge::templates::find(&mut tx, at, &key)
                .await
                .map_err(|e| match e {
                    huxley_knowledge::KbError::NotFound => {
                        error("not_found", format!("No knowledge template {key:?} here"))
                    }
                    other => internal(other),
                })?;
            if title.is_empty() {
                template.title.trim().clone_into(&mut title);
            }
            category_id = template.category_id;
            visibility = Some(template.visibility);
            tags.extend(template.tags.into_iter().filter(|t| t != "ai-draft"));
        }
        let article = huxley_knowledge::articles::create(
            &mut tx,
            &ctx,
            &huxley_knowledge::articles::ArticleInput {
                org_id: at,
                title,
                body: input["body"].as_str().map(str::to_owned),
                category_id,
                visibility,
                tags: Some(tags),
            },
        )
        .await
        .map_err(kb)?;
        let id_ = article.summary.id;
        let mut status = article.summary.status.clone();
        if input["submit"].as_bool().unwrap_or(true) {
            status = huxley_knowledge::articles::submit(&mut tx, &ctx, id_)
                .await
                .map_err(kb)?
                .summary
                .status;
        }
        if let Some(ticket) = id(input, "ticket_id")? {
            huxley_knowledge::links::link(&mut tx, &ctx, id_, ticket)
                .await
                .map_err(kb)?;
        }
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "article_id": id_, "status": status }))
    }

    /// `core.kb.template`: the knowledge template with key `template` at
    /// `org_id` (default the run's, which it must be in) or the nearest
    /// organization above. Output: its fields and `found`, or `found: false`
    /// with the rest null when there's none.
    pub(crate) async fn kb_template(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let at = id(input, "org_id")?.unwrap_or(org_id);
        let subtree = self.subtree(org_id).await?;
        if !subtree.contains(&at) {
            return Err(error("input", "org_id is outside the run's organization"));
        }
        let key = text(input, "template").ok_or_else(|| error("input", "template is required"))?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        if !huxley_modules::is_active_at(&mut tx, huxley_knowledge::MODULE, at)
            .await
            .map_err(internal)?
        {
            return Err(error(
                "module_disabled",
                "The knowledge base is turned off for this organization",
            ));
        }
        let found = huxley_knowledge::templates::find(&mut tx, at, &key).await;
        tx.commit().await.map_err(internal)?;
        match found {
            Ok(t) => Ok(json!({
                "found": true, "key": t.key, "name": t.name, "description": t.description,
                "title": t.title, "body": t.body, "visibility": t.visibility, "tags": t.tags,
            })),
            Err(huxley_knowledge::KbError::NotFound) => Ok(json!({
                "found": false, "key": key, "name": null, "description": null,
                "title": null, "body": null, "visibility": null, "tags": null,
            })),
            Err(e) => Err(internal(e)),
        }
    }

    /// `core.time.suggest`: suggests `minutes` on a ticket (in the run's
    /// organization or below) for `user_id` (default its assignee), unless
    /// they logged time on it already. Output: `{ suggestion }` (none:
    /// skipped).
    pub(crate) async fn time_suggest(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        self.require_desk(org_id).await?;
        let ticket =
            id(input, "ticket_id")?.ok_or_else(|| error("input", "ticket_id is required"))?;
        let minutes = input["minutes"]
            .as_i64()
            .or_else(|| {
                input["minutes"]
                    .as_str()
                    .and_then(|s| s.trim().parse().ok())
            })
            .and_then(|m| i32::try_from(m).ok())
            .ok_or_else(|| error("input", "minutes is 1 to 1440"))?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let made = huxley_servicedesk::suggestions::suggest(
            &mut tx,
            ticket,
            id(input, "user_id")?,
            minutes,
            input["notes"].as_str().unwrap_or_default(),
        )
        .await
        .map_err(|e| match e {
            huxley_servicedesk::DeskError::NotFound => error("not_found", "No such ticket here"),
            huxley_servicedesk::DeskError::Invalid { field, message } => {
                error("input", format!("{field}: {message}"))
            }
            other => internal(other),
        })?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "suggestion": made }))
    }
}

impl Engine {
    /// `core.report.send`: a shared or prebuilt dashboard, with the numbers
    /// of the run's organization and below, emailed as a CSV, XLSX or PDF
    /// (the grid drawn as it shows, on landscape `paper`: `a4` or
    /// `letter`) to people (`user:`, `team:` or `role:` entries). Output:
    /// `{ sent, file_name }`.
    pub(crate) async fn report_send(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        use huxley_analytics::export;
        let mailer = self
            .mailer
            .as_ref()
            .filter(|m| m.enabled())
            .ok_or_else(|| error("email_disabled", "Email isn't set up on this instance"))?;
        if let Some(key) = input["report"]
            .as_str()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            return self.report_send_report(mailer, org_id, key, input).await;
        }
        let format = export::Format::parse(input["format"].as_str().unwrap_or("pdf"))
            .ok_or_else(|| error("input", "format is csv, xlsx or pdf"))?;
        let paper = match input["paper"].as_str().map(str::trim) {
            None | Some("") => huxley_reports::dashboard::Paper::default(),
            Some(p) => huxley_reports::dashboard::Paper::parse(p)
                .ok_or_else(|| error("input", "paper is a4 or letter"))?,
        };
        let key = input["dashboard_id"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let dashboard = report_dashboard(&mut tx, &key, org_id).await?;
        let range = input["range"]
            .as_str()
            .filter(|r| huxley_analytics::query::ranges().any(|k| k == *r))
            .map_or_else(|| dashboard.range().to_owned(), str::to_owned);
        let scope = huxley_analytics::Scope::Orgs(subtree);
        let mut resolved = export::Resolved::new();
        for source_key in export::sources(&dashboard) {
            let found = if huxley_analytics::Source::is_dataset(&source_key) {
                huxley_analytics::datasets::source(&mut tx, &scope, &source_key)
                    .await
                    .map_err(internal)?
            } else {
                huxley_analytics::catalog::source(&source_key).cloned()
            };
            resolved.insert(
                source_key,
                found
                    .map(|s| (s, scope.clone()))
                    .ok_or_else(|| "No such source here.".to_owned()),
            );
        }
        let emails = recipient_emails(&mut tx, org_id, &input["to"]).await?;
        tx.commit().await.map_err(internal)?;
        let cache = huxley_analytics::Cache::default();
        let bytes = huxley_reports::dashboard::export(
            self.db(),
            &cache,
            &dashboard,
            &range,
            &resolved,
            format,
            paper,
        )
        .await
        .map_err(internal)?;
        let file_name = export::file_name(&dashboard.name, format);
        let subject = input["subject"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map_or_else(
                || format!("{} ({})", dashboard.name, export::range_label(&range)),
                str::to_owned,
            );
        let message = input["message"].as_str().unwrap_or_default();
        let text = format!("{message}\n\nAttached: {file_name}.")
            .trim()
            .to_owned();
        let html = format!(
            "<p>{}</p><p>Attached: {file_name}.</p>",
            message.replace('&', "&amp;").replace('<', "&lt;")
        );
        let sent = send_all(
            mailer,
            &emails,
            &subject,
            (&text, &html),
            (&file_name, format.content_type(), &bytes),
        )
        .await?;
        Ok(json!({ "sent": sent, "file_name": file_name }))
    }

    /// `core.report.send` with a `report` (ADR-133): rendered as a PDF for
    /// the run's organization (its queries cover it and those below), or
    /// for `record_id`, and emailed.
    async fn report_send_report(
        &self,
        mailer: &huxley_email::Mailer,
        org_id: Uuid,
        key: &str,
        input: &Json,
    ) -> Result<Json, Json> {
        use huxley_reports::run::RunError;
        let record_id = match &input["record_id"] {
            Json::Null => None,
            Json::String(s) if s.trim().is_empty() => None,
            v => Some(
                v.as_str()
                    .and_then(|s| s.trim().parse::<Uuid>().ok())
                    .ok_or_else(|| error("input", "record_id is a record's id"))?,
            ),
        };
        let params = match &input["params"] {
            Json::Null => serde_json::Map::new(),
            Json::Object(m) => m.clone(),
            _ => return Err(error("input", "params is a map of the report's parameters")),
        };
        let cache = huxley_analytics::Cache::default();
        let file = huxley_reports::run::render(self.db(), &cache, org_id, key, record_id, &params)
            .await
            .map_err(|e| match e {
                RunError::NotFound(_) => error("not_found", e.to_string()),
                RunError::Input(..) => error("input", e.to_string()),
                RunError::Render(_) => error("render", e.to_string()),
                RunError::Internal(m) => internal(m),
            })?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let emails = recipient_emails(&mut tx, org_id, &input["to"]).await?;
        tx.commit().await.map_err(internal)?;
        let subject = input["subject"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map_or_else(|| file.title.clone(), str::to_owned);
        let message = input["message"].as_str().unwrap_or_default();
        let text = format!("{message}\n\nAttached: {}.", file.file_name)
            .trim()
            .to_owned();
        let html = format!(
            "<p>{}</p><p>Attached: {}.</p>",
            message.replace('&', "&amp;").replace('<', "&lt;"),
            file.file_name.replace('&', "&amp;").replace('<', "&lt;")
        );
        let sent = send_all(
            mailer,
            &emails,
            &subject,
            (&text, &html),
            (&file.file_name, "application/pdf", &file.pdf),
        )
        .await?;
        Ok(json!({ "sent": sent, "file_name": file.file_name }))
    }
}

/// The addresses `to` names: people (`user:`, `team:` and `role:`
/// entries, active users only) and email addresses as written.
async fn recipient_emails(
    tx: &mut sqlx::PgConnection,
    org_id: Uuid,
    to: &Json,
) -> Result<Vec<String>, Json> {
    let entries: Vec<Json> = match to {
        Json::Array(items) => items.clone(),
        other => vec![other.clone()],
    };
    let (addresses, people): (Vec<Json>, Vec<Json>) = entries
        .into_iter()
        .partition(|e| e.as_str().is_some_and(|s| s.contains('@')));
    let mut emails: Vec<String> = addresses
        .iter()
        .filter_map(Json::as_str)
        .map(|s| s.trim().to_owned())
        .collect();
    if !people.is_empty() {
        let users = crate::notify::recipients(&mut *tx, org_id, &Json::Array(people))
            .await
            .map_err(internal)??;
        let found: Vec<String> =
            sqlx::query_scalar("SELECT email FROM users WHERE id = ANY($1) AND status = 'active'")
                .bind(&users)
                .fetch_all(&mut *tx)
                .await
                .map_err(internal)?;
        emails.extend(found);
    }
    emails.sort();
    emails.dedup();
    if emails.len() > 50 {
        return Err(error("input", "at most 50 recipients"));
    }
    Ok(emails)
}

/// The dashboard a report is of: a built-in one by its key (e.g.
/// `service-desk`, ADR-134), or shared at the run's organization, above it
/// or below it. A built-in one is the version the run's organization sees
/// (sc-170): its own, or the nearest above, by its key or the built-in's
/// id.
async fn report_dashboard(
    tx: &mut sqlx::PgConnection,
    key: &str,
    org_id: Uuid,
) -> Result<huxley_analytics::dashboards::Dashboard, Json> {
    let found = match key.parse::<Uuid>() {
        Err(_) => {
            huxley_reports::builtin_dashboards::ensure_in(&mut *tx)
                .await
                .map_err(internal)?;
            huxley_analytics::builtin::effective(&mut *tx, key, org_id)
                .await
                .map_err(internal)?
        }
        Ok(id) => {
            // Shared at the run's organization, above it or below it.
            let related: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM dashboards d JOIN organizations o ON o.id = d.org_id \
                  JOIN organizations r ON r.id = $2 \
                  WHERE d.id = $1 AND d.owner_user_id IS NULL AND (o.path @> r.path OR o.path <@ r.path))",
            )
            .bind(id)
            .bind(org_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;
            if related {
                huxley_analytics::dashboards::get(
                    &mut *tx,
                    &huxley_analytics::dashboards::Viewer {
                        manager: true,
                        ..Default::default()
                    },
                    id,
                )
                .await
                .map_err(internal)?
            } else {
                None
            }
        }
    };
    let mut found = found.ok_or_else(|| error("not_found", "No such shared dashboard here"))?;
    if found.builtin
        && let Some(key) = found.builtin_key.clone()
        && let Some(nearest) = huxley_analytics::builtin::effective(&mut *tx, &key, org_id)
            .await
            .map_err(internal)?
    {
        found = nearest;
    }
    // Its library widgets, found from its organization up (ADR-134).
    huxley_analytics::dashboards::resolve(&mut *tx, &mut found)
        .await
        .map_err(internal)?;
    Ok(found)
}

/// Emails the report to each address. Returns how many were sent.
async fn send_all(
    mailer: &huxley_email::Mailer,
    emails: &[String],
    subject: &str,
    (text, html): (&str, &str),
    (file_name, content_type, bytes): (&str, &str, &[u8]),
) -> Result<usize, Json> {
    let mut sent = 0;
    for to in emails {
        mailer
            .send(huxley_email::Email {
                to: to.clone(),
                subject: subject.to_owned(),
                text: text.to_owned(),
                html: html.to_owned(),
                reply: None,
                attachments: vec![huxley_email::Attachment {
                    filename: file_name.to_owned(),
                    content_type: content_type.to_owned(),
                    bytes: bytes.to_vec(),
                }],
                sender: None,
                list_unsubscribe: None,
                message_id: None,
            })
            .await
            .map_err(|e| error("email", e.to_string()))?;
        sent += 1;
    }
    Ok(sent)
}
