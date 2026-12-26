//! The marketing steps (ADR-146, sc-330): `core.marketing.add_to_campaign`
//! puts contacts in a campaign (optionally at a status), and
//! `core.marketing.set_member_status` records how members responded.
//! Both act on campaigns in the run's organization or below.

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_marketing::MarketingError;
use huxley_marketing::members::{self, AddMembers, MemberStatus, SetStatus};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::Engine;
use crate::triage::{id, internal};
use crate::walk::error;

pub(crate) fn marketing_error(e: MarketingError) -> Json {
    match e {
        MarketingError::NotFound => error("not_found", "not found here"),
        MarketingError::Invalid(field, message) => error("input", format!("{field}: {message}")),
        MarketingError::VersionConflict => {
            error("conflict", "it changed while the step ran; retry it")
        }
        MarketingError::Conflict(message) => error("conflict", message),
        MarketingError::Sqlx(e) => internal(e),
        MarketingError::Db(e) => internal(e),
    }
}

/// Contact ids: one id, or a list of them (empty entries are skipped).
fn contact_ids(input: &Json) -> Result<Vec<Uuid>, Json> {
    let bad = || error("input", "contact_ids is a contact id or a list of them");
    let parse = |v: &Json| -> Result<Option<Uuid>, Json> {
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
                out.extend(parse(v)?);
            }
        }
        v => out.extend(parse(v)?),
    }
    Ok(out)
}

fn status(input: &Json) -> Result<Option<MemberStatus>, Json> {
    match &input["status"] {
        Json::Null => Ok(None),
        Json::String(s) if s.trim().is_empty() => Ok(None),
        v => serde_json::from_value(v.clone()).map(Some).map_err(|_| {
            error(
                "input",
                "status is targeted, sent, responded, registered, attended, no_show, converted, unsubscribed or bounced",
            )
        }),
    }
}

impl Engine {
    /// The campaign, checked: Marketing is on and the campaign is in the
    /// run's organization or below.
    async fn campaign_here(
        &self,
        tx: &mut PgConnection,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Uuid, Json> {
        let on = huxley_modules::is_active_at(&mut *tx, huxley_marketing::MODULE, org_id)
            .await
            .map_err(internal)?;
        if !on {
            return Err(error("module_disabled", "Marketing is turned off"));
        }
        let campaign =
            id(input, "campaign_id")?.ok_or_else(|| error("input", "campaign_id is required"))?;
        let under: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM marketing_campaigns c JOIN organizations co ON co.id = c.org_id \
               JOIN organizations o ON o.id = $2 WHERE c.id = $1 AND o.path @> co.path)",
        )
        .bind(campaign)
        .bind(org_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(internal)?;
        if !under {
            return Err(error("not_found", "no such campaign here"));
        }
        Ok(campaign)
    }

    /// `core.marketing.add_to_campaign`: adds contacts (or a list's
    /// contacts) to a campaign; with `status`, sets it on them too.
    /// Output: `{ added, already, changed }`.
    pub(crate) async fn marketing_add_to_campaign(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let campaign = self.campaign_here(&mut tx, org_id, input).await?;
        let ids = contact_ids(input)?;
        let list_id = id(input, "list_id")?;
        let status = status(input)?;
        let ctx = RequestContext::system(Via::Workflow);
        let added = members::add(
            &mut tx,
            &ctx,
            campaign,
            &AddMembers {
                contact_ids: ids.clone(),
                list_id,
            },
        )
        .await
        .map_err(marketing_error)?;
        let mut changed = 0;
        if let Some(status) = status.filter(|s| *s != MemberStatus::Targeted) {
            let mut all = ids;
            if let Some(list) = list_id {
                all.extend(
                    huxley_marketing::lists::all_ids(&mut tx, list)
                        .await
                        .map_err(marketing_error)?,
                );
            }
            changed = members::set_status(
                &mut tx,
                &ctx,
                campaign,
                &SetStatus {
                    contact_ids: all,
                    status,
                    note: input["note"].as_str().map(str::to_owned),
                },
            )
            .await
            .map_err(marketing_error)?;
        }
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "added": added.added, "already": added.already, "changed": changed }))
    }

    /// `core.marketing.set_member_status`: sets campaign members' status
    /// (and note). Contacts who aren't members are skipped. Output:
    /// `{ changed }`.
    pub(crate) async fn marketing_set_member_status(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let campaign = self.campaign_here(&mut tx, org_id, input).await?;
        let ids = contact_ids(input)?;
        if ids.is_empty() {
            return Err(error("input", "contact_ids is required"));
        }
        let status = status(input)?.ok_or_else(|| error("input", "status is required"))?;
        let ctx = RequestContext::system(Via::Workflow);
        let changed = members::set_status(
            &mut tx,
            &ctx,
            campaign,
            &SetStatus {
                contact_ids: ids,
                status,
                note: input["note"].as_str().map(str::to_owned),
            },
        )
        .await
        .map_err(marketing_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "changed": changed }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_contact_ids() {
        let a = Uuid::nil();
        assert_eq!(
            contact_ids(&json!({ "contact_ids": a.to_string() })).unwrap(),
            vec![a]
        );
        assert_eq!(
            contact_ids(&json!({ "contact_ids": [a.to_string(), ""] })).unwrap(),
            vec![a]
        );
        assert_eq!(contact_ids(&json!({})).unwrap(), Vec::<Uuid>::new());
        assert!(contact_ids(&json!({ "contact_ids": "nope" })).is_err());
        assert_eq!(
            status(&json!({ "status": "attended" })).unwrap(),
            Some(MemberStatus::Attended)
        );
        assert!(status(&json!({ "status": "lost" })).is_err());
    }
}
