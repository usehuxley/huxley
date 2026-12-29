//! Document signing steps (ADR-136): send a template for signature, void
//! an envelope, and read one back (for waiting loops).

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_reports::RecordKind;
use huxley_sign::envelopes::{self, Envelope, Patch, RecipientInput, Role, Source};
use huxley_sign::templates::{self, RoleFill, UseTemplate};
use huxley_sign::trail::Origin;
use huxley_sign::{SignError, sources};
use serde_json::{Value as Json, json};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::Engine;
use crate::triage::{id, internal};
use crate::walk::error;

fn map(e: SignError) -> Json {
    match e {
        SignError::NotFound => error("not_found", "no such envelope or template here"),
        SignError::Conflict(m) | SignError::TooMany(m) => error("conflict", &m),
        SignError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        SignError::Withheld(s) => error(
            "conflict",
            format!("the document is held by the malware scan ({})", s.as_str()),
        ),
        other => internal(other),
    }
}

/// `roles` as given: `{ key: { user_id | contact_id | name, email } }`.
fn role_fills(roles: &Json) -> Result<Vec<RoleFill>, Json> {
    let Json::Object(map) = roles else {
        return Err(error(
            "input",
            "roles maps each of the template's roles to who takes it",
        ));
    };
    map.iter()
        .map(|(role, who)| {
            let uuid = |key: &str| -> Result<Option<Uuid>, Json> { id(who, key) };
            let text = |key: &str| {
                who[key]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            };
            if !who.is_object() {
                return Err(error(
                    "input",
                    format!("roles.{role} is {{ user_id }}, {{ contact_id }} or {{ name, email }}"),
                ));
            }
            Ok(RoleFill {
                role: role.clone(),
                user_id: uuid("user_id")?,
                contact_id: uuid("contact_id")?,
                name: text("name"),
                email: text("email"),
            })
        })
        .collect()
}

type Tx = sqlx::Transaction<'static, sqlx::Postgres>;

/// What a source record gives its envelope.
struct SourceRecord {
    org_id: Uuid,
    /// The module the record belongs to (on at its organization).
    module: &'static str,
    source: Source,
    revision: Option<i32>,
    title: String,
    file_name: Option<String>,
    /// A quote's contact.
    default_signer: Option<Uuid>,
    /// Signature blocks when fewer signers are given.
    blocks: usize,
}

/// `source`: `{ quote: <id> }`, `{ agreement: <id> }` or `{ policy: <id> }`.
fn source_of(source: &Json) -> Result<(RecordKind, Uuid), Json> {
    let wrong = || {
        error(
            "input",
            "source is { quote: <id> }, { agreement: <id> } or { policy: <id> }",
        )
    };
    let Json::Object(map) = source else {
        return Err(wrong());
    };
    if map.len() != 1 {
        return Err(wrong());
    }
    let (key, _) = map.iter().next().ok_or_else(wrong)?;
    let kind = match key.as_str() {
        "quote" => RecordKind::Quote,
        "agreement" => RecordKind::Agreement,
        "policy" => RecordKind::Policy,
        _ => return Err(wrong()),
    };
    let record = id(source, key)?.ok_or_else(wrong)?;
    Ok((kind, record))
}

/// `recipients`: a list of `{ user_id }`, `{ contact_id }` or `{ name,
/// email }`, each with an optional `step` (default 1) and `cc` (true: a
/// copy, no signature).
fn recipients_of(list: &Json) -> Result<Vec<RecipientInput>, Json> {
    let items = match list {
        Json::Null => return Ok(Vec::new()),
        Json::Array(items) => items,
        _ => {
            return Err(error(
                "input",
                "recipients is a list of { user_id }, { contact_id } or { name, email }",
            ));
        }
    };
    items
        .iter()
        .enumerate()
        .map(|(i, who)| {
            if !who.is_object() {
                return Err(error(
                    "input",
                    format!(
                        "recipients[{i}] is {{ user_id }}, {{ contact_id }} or {{ name, email }}"
                    ),
                ));
            }
            let text = |key: &str| {
                who[key]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            };
            let step = match &who["step"] {
                Json::Null => 1,
                v => v
                    .as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                    .and_then(|s| i32::try_from(s).ok())
                    .filter(|s| (1..=20).contains(s))
                    .ok_or_else(|| error("input", format!("recipients[{i}].step is 1 to 20")))?,
            };
            Ok(RecipientInput {
                id: None,
                role: if flag(who, "cc")?.unwrap_or(false) {
                    Role::Cc
                } else {
                    Role::Signer
                },
                step,
                user_id: id(who, "user_id")?,
                contact_id: id(who, "contact_id")?,
                name: text("name"),
                email: text("email"),
                template_role: None,
            })
        })
        .collect()
}

fn flag(input: &Json, key: &str) -> Result<Option<bool>, Json> {
    match &input[key] {
        Json::Null => Ok(None),
        Json::Bool(b) => Ok(Some(*b)),
        Json::String(s) if s == "true" || s == "false" => Ok(Some(s == "true")),
        _ => Err(error("input", format!("{key} is true or false"))),
    }
}

impl Engine {
    /// `module` is on at `org_id`.
    async fn require_module(&self, module: &str, org_id: Uuid) -> Result<(), Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, module, org_id)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        if on {
            Ok(())
        } else {
            Err(error(
                "module_disabled",
                format!("the {module} module is turned off there"),
            ))
        }
    }

    async fn require_signing(&self, org_id: Uuid) -> Result<(), Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, huxley_sign::MODULE, org_id)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        if on {
            Ok(())
        } else {
            Err(error("module_disabled", "Document signing is turned off"))
        }
    }

    /// An envelope in the run's organization or below.
    async fn envelope_in(&self, org_id: Uuid, input: &Json) -> Result<(Envelope, Vec<Uuid>), Json> {
        let envelope =
            id(input, "envelope_id")?.ok_or_else(|| error("input", "envelope_id is required"))?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree.clone()))
            .await
            .map_err(internal)?;
        let env = envelopes::get(&mut tx, envelope).await.map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok((env, subtree))
    }

    fn send_mail(&self, mail: Vec<huxley_email::Email>) {
        if let Some(mailer) = self.mailer.as_ref().filter(|m| m.enabled()) {
            for m in mail {
                mailer.send_later(m);
            }
        }
    }

    /// `core.sign.send`: a draft from a template (its roles filled) or from
    /// a Huxley `source` (a quote, agreement or policy, as its PDF with a
    /// signature page), sent unless `send` is false. The envelope's
    /// organization is the run's or one below it; a template is the run
    /// organization's, one above it, or one below it; a source must be at
    /// the run's organization or below. The envelope records the run's
    /// workflow, whose owner hears how it ends. Output: the envelope.
    pub(crate) async fn sign_send(
        &self,
        org_id: Uuid,
        run_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let send = flag(input, "send")?.unwrap_or(true);
        let require_code = flag(input, "require_code")?;
        let expires = match &input["expires_in_days"] {
            Json::Null => None,
            v => {
                let days = v
                    .as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                    .filter(|d| (1..=365).contains(d))
                    .ok_or_else(|| error("input", "expires_in_days is 1 to 365"))?;
                Some(OffsetDateTime::now_utc() + Duration::days(days))
            }
        };
        let subtree = self.subtree(org_id).await?;
        let ctx = RequestContext::system(Via::Workflow);
        let (mut tx, mut env, scanned) = if input["source"].is_null() {
            self.sign_from_template(org_id, &subtree, input, &ctx)
                .await?
        } else {
            if !input["template_id"].is_null() || !input["roles"].is_null() {
                return Err(error(
                    "input",
                    "give a template_id with roles, or a source with recipients, not both",
                ));
            }
            self.sign_from_source(&subtree, input, &ctx).await?
        };
        sqlx::query(
            "UPDATE sign_envelopes SET workflow_id = (SELECT workflow_id FROM runs WHERE id = $2) \
              WHERE id = $1",
        )
        .bind(env.id)
        .bind(run_id)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        if require_code.is_some() || expires.is_some() {
            env = envelopes::update(
                &mut tx,
                &ctx,
                env.id,
                Patch {
                    require_code,
                    expires_at: expires,
                    ..Patch::default()
                },
            )
            .await
            .map_err(map)?;
        }
        let mut mail = Vec::new();
        if send {
            let base = self
                .portal_base(&mut tx, env.org_id)
                .await
                .map_err(internal)?;
            let links = envelopes::links_for(&mut tx, env.org_id, base.as_deref())
                .await
                .map_err(map)?;
            let out = envelopes::send(&mut tx, &ctx, env.id, &links, scanned)
                .await
                .map_err(map)?;
            env = out.envelope;
            mail = out.mail;
        }
        tx.commit().await.map_err(internal)?;
        self.send_mail(mail);
        Ok(json!(env))
    }

    /// A draft from a template, its roles filled; whether its document is
    /// cleared by the malware scan.
    async fn sign_from_template(
        &self,
        org_id: Uuid,
        subtree: &[Uuid],
        input: &Json,
        ctx: &RequestContext,
    ) -> Result<(Tx, Envelope, bool), Json> {
        let template = id(input, "template_id")?
            .ok_or_else(|| error("input", "template_id (or a source) is required"))?;
        let target = id(input, "org_id")?.unwrap_or(org_id);
        if !subtree.contains(&target) {
            return Err(error(
                "input",
                "org_id must be the run's organization or one below it",
            ));
        }
        self.require_signing(target).await?;
        let roles = role_fills(&input["roles"])?;
        let text = |key: &str| input[key].as_str().map(str::to_owned);
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let t = templates::get(&mut tx, template).await.map_err(map)?;
        let ancestors = huxley_orgs::ancestors(&mut tx, org_id)
            .await
            .map_err(internal)?;
        if !subtree.contains(&t.org_id) && !ancestors.iter().any(|o| o.id == t.org_id) {
            return Err(error("not_found", "no such template here"));
        }
        let env = templates::use_template(
            &mut tx,
            ctx,
            template,
            UseTemplate {
                org_id: target,
                title: text("title"),
                message: text("message"),
                roles,
            },
        )
        .await
        .map_err(map)?;
        let hold = self
            .files
            .as_ref()
            .is_none_or(huxley_storage::Storage::holds_unscanned);
        let ok = huxley_db::scans::status(&mut tx, &t.document_key)
            .await
            .map_err(internal)?
            .servable(hold);
        Ok((tx, env, ok))
    }

    /// A draft from a quote, agreement or policy at the run's organization
    /// or below: its PDF with a signature page, and its signers' fields
    /// there. Huxley made the document, so there's nothing to scan.
    async fn sign_from_source(
        &self,
        subtree: &[Uuid],
        input: &Json,
        ctx: &RequestContext,
    ) -> Result<(Tx, Envelope, bool), Json> {
        let (kind, record) = source_of(&input["source"])?;
        let mut signers = recipients_of(&input["recipients"])?;
        let send = flag(input, "send")?.unwrap_or(true);
        let found = self.source_record(subtree, kind, record).await?;
        if signers.is_empty() {
            signers.extend(found.default_signer.map(|c| RecipientInput {
                id: None,
                role: Role::Signer,
                step: 1,
                user_id: None,
                contact_id: Some(c),
                name: None,
                email: None,
                template_role: None,
            }));
        }
        let signing = signers.iter().filter(|r| r.role == Role::Signer).count();
        if send && signing == 0 {
            return Err(error(
                "input",
                "recipients is required: who signs it (the quote's contact signs a quote by default)",
            ));
        }
        if signing > 100 {
            return Err(error("input", "at most 100 signers"));
        }
        self.require_signing(found.org_id).await?;
        let storage = self
            .files
            .as_ref()
            .ok_or_else(|| internal("file storage isn't set up for workflows"))?;
        let cache = huxley_analytics::Cache::default();
        // As many signature pages as `sources::store` adds, counted in the
        // document's own page numbers.
        let appended = sources::signature_page_count(signing.max(found.blocks).max(signers.len()));
        let file = huxley_reports::run::render_record(
            self.db(),
            &cache,
            found.org_id,
            kind,
            record,
            appended,
        )
        .await
        .map_err(|e| match e {
            huxley_reports::run::RunError::NotFound(_) => error("not_found", e.to_string()),
            huxley_reports::run::RunError::Input(..) => error("input", e.to_string()),
            huxley_reports::run::RunError::Render(_) => error("render", e.to_string()),
            huxley_reports::run::RunError::Internal(m) => internal(m),
        })?;
        // Signers first, in the order given, so block n is signer n's.
        signers.sort_by_key(|r| r.role != Role::Signer);
        let title = input["title"]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map_or(found.title, str::to_owned);
        let g = sources::Generated {
            org_id: found.org_id,
            title,
            source: found.source,
            source_id: record,
            source_revision: found.revision,
            source_data: json!({}),
            file_name: found.file_name.unwrap_or(file.file_name),
            pdf: file.pdf,
            blocks: signing.max(found.blocks),
            signers,
        };
        let (document, fields) = sources::store(storage, &g).await.map_err(map)?;
        // The record was found at the run's organization or below; the
        // envelope is made as a template's is.
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let mut env = sources::draft(&mut tx, ctx, g, document, &fields)
            .await
            .map_err(map)?;
        if let Some(message) = input["message"].as_str() {
            env = envelopes::update(
                &mut tx,
                ctx,
                env.id,
                Patch {
                    message: Some(message.to_owned()),
                    ..Patch::default()
                },
            )
            .await
            .map_err(map)?;
        }
        Ok((tx, env, true))
    }

    /// The record a `source` names, read at the run's organization and
    /// below: a quote must be sent, a policy published.
    async fn source_record(
        &self,
        subtree: &[Uuid],
        kind: RecordKind,
        record: Uuid,
    ) -> Result<SourceRecord, Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree.to_vec()))
            .await
            .map_err(internal)?;
        let gone = || {
            error(
                "not_found",
                format!("no such {} here", kind.label().to_lowercase()),
            )
        };
        let found = match kind {
            RecordKind::Quote => {
                let row: Option<(Uuid, String, i32, Option<Uuid>, i64, String)> = sqlx::query_as(
                    "SELECT org_id, status, revision, contact_id, number::bigint, title FROM sales_quotes WHERE id = $1",
                )
                .bind(record)
                .fetch_optional(&mut *tx)
                .await
                .map_err(internal)?;
                let (org, status, revision, contact, number, title) = row.ok_or_else(gone)?;
                if status != "sent" {
                    return Err(error(
                        "conflict",
                        "send the quote first: it's signed as sent",
                    ));
                }
                SourceRecord {
                    org_id: org,
                    module: huxley_sales::MODULE,
                    source: Source::Quote,
                    revision: Some(revision),
                    title: format!("Quote Q-{number}: {title}"),
                    file_name: Some(format!("Q-{number}-r{revision}.pdf")),
                    default_signer: contact,
                    blocks: 1,
                }
            }
            RecordKind::Agreement => {
                let row: Option<(Uuid, i32, String, String)> = sqlx::query_as(
                    "SELECT org_id, version, status, name FROM contract_agreements WHERE id = $1",
                )
                .bind(record)
                .fetch_optional(&mut *tx)
                .await
                .map_err(internal)?;
                let (org, version, status, name) = row.ok_or_else(gone)?;
                if status == "cancelled" {
                    return Err(error("conflict", "the agreement is cancelled"));
                }
                SourceRecord {
                    org_id: org,
                    module: "contracts",
                    source: Source::Agreement,
                    revision: Some(version),
                    title: name,
                    file_name: None,
                    default_signer: None,
                    blocks: 2,
                }
            }
            RecordKind::Policy => {
                let row: Option<(Uuid, String, Option<i32>, String)> = sqlx::query_as(
                    "SELECT org_id, status, published_version, title FROM grc_policies WHERE id = $1",
                )
                .bind(record)
                .fetch_optional(&mut *tx)
                .await
                .map_err(internal)?;
                let (org, status, version, title) = row.ok_or_else(gone)?;
                let version = version.filter(|_| status == "published").ok_or_else(|| {
                    error(
                        "conflict",
                        "publish the policy first: its published version is signed",
                    )
                })?;
                SourceRecord {
                    org_id: org,
                    module: huxley_grc::MODULE,
                    source: Source::Policy,
                    revision: Some(version),
                    title: format!("{title} (version {version})"),
                    file_name: None,
                    default_signer: None,
                    blocks: 1,
                }
            }
            _ => return Err(error("input", "source is a quote, agreement or policy")),
        };
        tx.commit().await.map_err(internal)?;
        self.require_module(found.module, found.org_id).await?;
        Ok(found)
    }

    /// `core.sign.void`: voids an envelope out for signature. Output: the
    /// envelope.
    pub(crate) async fn sign_void(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let (env, subtree) = self.envelope_in(org_id, input).await?;
        self.require_signing(env.org_id).await?;
        let reason = input["reason"]
            .as_str()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .ok_or_else(|| error("input", "reason is required"))?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let voided = envelopes::void(&mut tx, &ctx, env.id, reason)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        self.send_mail(voided.mail);
        Ok(json!(voided.envelope))
    }

    /// `core.sign.remind`: emails the current step's signers (or only
    /// `recipient_id`) their link again, as Remind does; each is reminded
    /// at most once an hour. Output: `{ reminded }`, how many were.
    pub(crate) async fn sign_remind(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let (env, _) = self.envelope_in(org_id, input).await?;
        self.require_signing(env.org_id).await?;
        let only = id(input, "recipient_id")?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let base = self
            .portal_base(&mut tx, env.org_id)
            .await
            .map_err(internal)?;
        let links = envelopes::links_for(&mut tx, env.org_id, base.as_deref())
            .await
            .map_err(map)?;
        let ctx = RequestContext::system(Via::Workflow);
        let mail = envelopes::remind(&mut tx, &Origin::staff(&ctx), env.id, &links, only)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        let reminded = mail.len();
        self.send_mail(mail);
        Ok(json!({ "reminded": reminded }))
    }

    /// `core.sign.get`: an envelope with its status and recipients.
    pub(crate) async fn sign_get(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let (env, _) = self.envelope_in(org_id, input).await?;
        self.require_signing(env.org_id).await?;
        Ok(json!(env))
    }
}
