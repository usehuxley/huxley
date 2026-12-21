//! Document signing steps (ADR-136): send a template for signature, void
//! an envelope, and read one back (for waiting loops).

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_sign::SignError;
use huxley_sign::envelopes::{self, Envelope, Patch};
use huxley_sign::templates::{self, RoleFill, UseTemplate};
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

fn flag(input: &Json, key: &str) -> Result<Option<bool>, Json> {
    match &input[key] {
        Json::Null => Ok(None),
        Json::Bool(b) => Ok(Some(*b)),
        Json::String(s) if s == "true" || s == "false" => Ok(Some(s == "true")),
        _ => Err(error("input", format!("{key} is true or false"))),
    }
}

impl Engine {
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

    /// `core.sign.send`: a draft from a template, its roles filled, sent
    /// (unless `send` is false). The envelope's organization is the run's
    /// or one below it; the template is the run organization's, one above
    /// it, or one below it. Output: the envelope.
    pub(crate) async fn sign_send(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let template =
            id(input, "template_id")?.ok_or_else(|| error("input", "template_id is required"))?;
        let target = id(input, "org_id")?.unwrap_or(org_id);
        let subtree = self.subtree(org_id).await?;
        if !subtree.contains(&target) {
            return Err(error(
                "input",
                "org_id must be the run's organization or one below it",
            ));
        }
        self.require_signing(target).await?;
        let roles = role_fills(&input["roles"])?;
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
        let ctx = RequestContext::system(Via::Workflow);
        let mut env = templates::use_template(
            &mut tx,
            &ctx,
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
            let hold = self
                .files
                .as_ref()
                .is_none_or(huxley_storage::Storage::holds_unscanned);
            let ok = huxley_db::scans::status(&mut tx, &t.document_key)
                .await
                .map_err(internal)?
                .servable(hold);
            let base = self.portal_base(&mut tx, target).await.map_err(internal)?;
            let links = envelopes::links_for(&mut tx, target, base.as_deref())
                .await
                .map_err(map)?;
            let out = envelopes::send(&mut tx, &ctx, env.id, &links, ok)
                .await
                .map_err(map)?;
            env = out.envelope;
            mail = out.mail;
        }
        tx.commit().await.map_err(internal)?;
        self.send_mail(mail);
        Ok(json!(env))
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

    /// `core.sign.get`: an envelope with its status and recipients.
    pub(crate) async fn sign_get(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let (env, _) = self.envelope_in(org_id, input).await?;
        self.require_signing(env.org_id).await?;
        Ok(json!(env))
    }
}
