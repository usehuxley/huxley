//! More marketing steps (sc-333 slice 6, ADR-011): static list
//! membership, campaigns, scheduling campaign email, who opened it, and
//! opting contacts out. Each acts at the run's organization or below, as a
//! workflow, with Marketing on there.
//!
//! Workflows can only opt people **out** (`core.marketing.opt_out`): no
//! step opts a contact in or records their consent. Consent comes from the
//! person (a form, their email's link) or from staff.

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_marketing::campaigns::{self, CampaignInput, Status};
use huxley_marketing::consent::{self, ConsentInput, ConsentSource, ConsentStatus};
use huxley_marketing::email::{self, EmailInput};
use huxley_marketing::lists;
use huxley_marketing::members::MemberStatus;
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Engine;
use crate::marketing::marketing_error;
use crate::triage::{id, internal};
use crate::walk::error;

/// Contact ids: one id or a list of them; required.
fn contacts(input: &Json) -> Result<Vec<Uuid>, Json> {
    let bad = || error("input", "contact_ids is a contact id or a list of them");
    let one = |v: &Json| -> Result<Option<Uuid>, Json> {
        match v {
            Json::Null => Ok(None),
            Json::String(s) if s.trim().is_empty() => Ok(None),
            Json::String(s) => s.trim().parse().map(Some).map_err(|_| bad()),
            _ => Err(bad()),
        }
    };
    let mut out = Vec::new();
    match &input["contact_ids"] {
        Json::Array(items) => {
            for v in items {
                out.extend(one(v)?);
            }
        }
        v => out.extend(one(v)?),
    }
    if out.is_empty() {
        return Err(error("input", "contact_ids is required"));
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

fn text(input: &Json, key: &str) -> Option<String> {
    input[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn choice<T: serde::de::DeserializeOwned>(
    input: &Json,
    key: &str,
    one_of: &str,
) -> Result<Option<T>, Json> {
    match &input[key] {
        Json::Null => Ok(None),
        Json::String(s) if s.trim().is_empty() => Ok(None),
        v => serde_json::from_value(v.clone())
            .map(Some)
            .map_err(|_| error("input", format!("{key} is {one_of}"))),
    }
}

impl Engine {
    /// A transaction in system scope with Marketing checked at `org_id`.
    async fn marketing_tx(
        &self,
        org_id: Uuid,
    ) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, huxley_marketing::MODULE, org_id)
            .await
            .map_err(internal)?;
        if !on {
            return Err(error("module_disabled", "Marketing is turned off"));
        }
        Ok(tx)
    }

    /// Checks the record (of `table`) is at the run's organization or
    /// below.
    async fn here(
        tx: &mut PgConnection,
        table: &'static str,
        record: Uuid,
        org_id: Uuid,
    ) -> Result<(), Json> {
        let sql = match table {
            "lists" => {
                "SELECT EXISTS (SELECT 1 FROM marketing_lists r JOIN organizations ro ON ro.id = r.org_id \
                   JOIN organizations o ON o.id = $2 WHERE r.id = $1 AND o.path @> ro.path)"
            }
            "campaigns" => {
                "SELECT EXISTS (SELECT 1 FROM marketing_campaigns r JOIN organizations ro ON ro.id = r.org_id \
                   JOIN organizations o ON o.id = $2 WHERE r.id = $1 AND o.path @> ro.path)"
            }
            "emails" => {
                "SELECT EXISTS (SELECT 1 FROM marketing_emails r JOIN organizations ro ON ro.id = r.org_id \
                   JOIN organizations o ON o.id = $2 WHERE r.id = $1 AND o.path @> ro.path)"
            }
            "orgs" => {
                "SELECT EXISTS (SELECT 1 FROM organizations r JOIN organizations o ON o.id = $2 \
                  WHERE r.id = $1 AND o.path @> r.path)"
            }
            _ => {
                "SELECT EXISTS (SELECT 1 FROM crm_contacts r JOIN organizations ro ON ro.id = r.org_id \
                   JOIN organizations o ON o.id = $2 WHERE r.id = $1 AND o.path @> ro.path)"
            }
        };
        let under: bool = sqlx::query_scalar(sql)
            .bind(record)
            .bind(org_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;
        if under {
            Ok(())
        } else {
            Err(error("not_found", "there's no such record here"))
        }
    }

    /// Runs one of the marketing steps added in sc-333.
    #[allow(clippy::too_many_lines)] // one arm per step
    pub(crate) async fn marketing_action(
        &self,
        step_type: &str,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let ctx = RequestContext::system(Via::Workflow);
        let mut tx = self.marketing_tx(org_id).await?;
        let out = match step_type {
            "core.marketing.add_to_list" | "core.marketing.remove_from_list" => {
                let list =
                    id(input, "list_id")?.ok_or_else(|| error("input", "list_id is required"))?;
                Self::here(&mut tx, "lists", list, org_id).await?;
                let ids = contacts(input)?;
                if step_type == "core.marketing.add_to_list" {
                    let added = lists::add(&mut tx, &ctx, list, &ids)
                        .await
                        .map_err(marketing_error)?;
                    json!({ "added": added })
                } else {
                    let removed = lists::remove(&mut tx, &ctx, list, &ids)
                        .await
                        .map_err(marketing_error)?;
                    json!({ "removed": removed })
                }
            }
            "core.campaign.create" => {
                let target = match id(input, "org_id")? {
                    Some(o) => {
                        Self::here(&mut tx, "orgs", o, org_id).await.map_err(|_| {
                            error("not_found", "org_id isn't the run's organization or below")
                        })?;
                        o
                    }
                    None => org_id,
                };
                let provider: bool =
                    sqlx::query_scalar("SELECT kind = 'provider' FROM organizations WHERE id = $1")
                        .bind(target)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(internal)?;
                if !provider {
                    return Err(error(
                        "input",
                        "campaigns belong to a provider: run it at your MSP, or give its org_id",
                    ));
                }
                let mut fields = serde_json::Map::new();
                for (from, to) in [
                    ("name", "name"),
                    ("kind", "kind"),
                    ("status", "status"),
                    ("starts_on", "startsOn"),
                    ("ends_on", "endsOn"),
                    ("owner_id", "ownerId"),
                    ("description", "description"),
                    ("budget", "budget"),
                    ("expected_revenue", "expectedRevenue"),
                    ("currency", "currency"),
                ] {
                    match &input[from] {
                        Json::Null => {}
                        Json::String(s) if s.trim().is_empty() => {}
                        v => {
                            fields.insert(to.into(), v.clone());
                        }
                    }
                }
                let campaign: CampaignInput = serde_json::from_value(Json::Object(fields))
                    .map_err(|e| error("input", e.to_string()))?;
                json!(
                    campaigns::create(&mut tx, &ctx, target, &campaign)
                        .await
                        .map_err(marketing_error)?
                )
            }
            "core.campaign.update_status" => {
                let campaign = id(input, "campaign_id")?
                    .ok_or_else(|| error("input", "campaign_id is required"))?;
                Self::here(&mut tx, "campaigns", campaign, org_id).await?;
                let status: Status =
                    choice(input, "status", "planned, active, completed or cancelled")?
                        .ok_or_else(|| error("input", "status is required"))?;
                let c = campaigns::get(&mut tx, campaign)
                    .await
                    .map_err(marketing_error)?;
                if c.status == status {
                    json!(c)
                } else {
                    let changed = CampaignInput {
                        name: c.name,
                        kind: c.kind,
                        status,
                        starts_on: c.starts_on,
                        ends_on: c.ends_on,
                        owner_id: c.owner_id,
                        description: c.description,
                        budget: c.budget,
                        actual_cost: c.actual_cost,
                        expected_revenue: c.expected_revenue,
                        currency: c.currency,
                        version: Some(c.version),
                    };
                    json!(
                        campaigns::update(&mut tx, &ctx, campaign, &changed)
                            .await
                            .map_err(marketing_error)?
                    )
                }
            }
            "core.marketing.schedule_email" => {
                let at = match text(input, "at") {
                    None => None,
                    Some(s) => Some(
                        OffsetDateTime::parse(&s, &time::format_description::well_known::Rfc3339)
                            .map_err(|_| {
                            error("input", "at is a date and time, e.g. 2027-01-04T09:00:00Z")
                        })?,
                    ),
                };
                let draft = if let Some(existing) = id(input, "email_id")? {
                    Self::here(&mut tx, "emails", existing, org_id).await?;
                    existing
                } else {
                    {
                        let campaign = id(input, "campaign_id")?.ok_or_else(|| {
                            error(
                                "input",
                                "give campaign_id (and subject and body), or email_id",
                            )
                        })?;
                        Self::here(&mut tx, "campaigns", campaign, org_id).await?;
                        let statuses: Vec<MemberStatus> = match &input["statuses"] {
                            Json::Null => Vec::new(),
                            v => serde_json::from_value(v.clone()).map_err(|_| {
                                error("input", "statuses is a list of member statuses, such as sent or registered")
                            })?,
                        };
                        let made = email::create(
                            &mut tx,
                            &ctx,
                            campaign,
                            &EmailInput {
                                subject: text(input, "subject").unwrap_or_default(),
                                body: text(input, "body").unwrap_or_default(),
                                statuses,
                                version: None,
                            },
                        )
                        .await
                        .map_err(marketing_error)?;
                        made.id
                    }
                };
                json!(
                    email::schedule(&mut tx, &ctx, draft, at)
                        .await
                        .map_err(marketing_error)?
                )
            }
            "core.marketing.email_recipients" => {
                let mail =
                    id(input, "email_id")?.ok_or_else(|| error("input", "email_id is required"))?;
                Self::here(&mut tx, "emails", mail, org_id).await?;
                let flag = |key: &str| match &input[key] {
                    Json::Bool(b) => Some(*b),
                    Json::String(s) if s == "true" => Some(true),
                    Json::String(s) if s == "false" => Some(false),
                    _ => None,
                };
                let (opened, clicked) = (flag("opened"), flag("clicked"));
                let sent_only = flag("sent_only").unwrap_or(true);
                let picked: Vec<Uuid> = email::recipients(&mut tx, mail)
                    .await
                    .map_err(marketing_error)?
                    .into_iter()
                    .filter(|r| !sent_only || r.sent_at.is_some())
                    .filter(|r| opened.is_none_or(|o| r.opened_at.is_some() == o))
                    .filter(|r| clicked.is_none_or(|c| r.clicked_at.is_some() == c))
                    .map(|r| r.contact_id)
                    .collect();
                json!({ "total": picked.len(), "contact_ids": picked })
            }
            "core.marketing.opt_out" => {
                let ids = contacts(input)?;
                if ids.len() > 1000 {
                    return Err(error("input", "at most 1000 contacts at a time"));
                }
                let note = text(input, "note").map(|n| n.chars().take(500).collect::<String>());
                let mut changed = 0;
                for contact in &ids {
                    Self::here(&mut tx, "contacts", *contact, org_id).await?;
                    let before = consent::get(&mut tx, *contact)
                        .await
                        .map_err(marketing_error)?;
                    if before.status == Some(ConsentStatus::OptedOut) {
                        continue;
                    }
                    // Only ever opted out: a workflow can't opt anyone in.
                    consent::set(
                        &mut tx,
                        &ctx,
                        *contact,
                        &ConsentInput {
                            status: Some(ConsentStatus::OptedOut),
                            source: Some(ConsentSource::Workflow),
                            note: note.clone(),
                        },
                    )
                    .await
                    .map_err(marketing_error)?;
                    changed += 1;
                }
                json!({ "opted_out": changed, "already": ids.len() - changed })
            }
            other => {
                return Err(error(
                    "unsupported",
                    format!("{other} isn't a marketing step"),
                ));
            }
        };
        tx.commit().await.map_err(internal)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_contacts_and_choices() {
        let a = Uuid::nil();
        assert_eq!(
            contacts(&json!({ "contact_ids": [a, a] })).unwrap(),
            vec![a]
        );
        assert!(contacts(&json!({})).is_err());
        assert_eq!(
            choice::<Status>(&json!({ "status": "active" }), "status", "").unwrap(),
            Some(Status::Active)
        );
        assert!(
            choice::<huxley_marketing::campaigns::Kind>(&json!({ "kind": "radio" }), "kind", "")
                .is_err()
        );
    }
}
