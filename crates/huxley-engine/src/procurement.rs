//! The `inventory` module's purchasing steps (sc-333, ADR-011): deciding a
//! submitted purchase order (`core.purchase_order.decide`, after the
//! Purchase approvals pack's approval step) and drafting orders for what's
//! running low (`core.purchase_order.reorder`).

use huxley_core::{Actor, RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_inventory::InventoryError;
use huxley_inventory::orders::{self, Status, Step, StepInput};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::approval::step_decision;
use crate::triage::{id, internal};
use crate::walk::error;

fn inventory_error(e: InventoryError) -> Json {
    match e {
        InventoryError::NotFound => error("not_found", "no such purchase order here"),
        InventoryError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        InventoryError::Conflict(m) => error("conflict", m),
        other => internal(other),
    }
}

impl Engine {
    async fn purchasing_on(&self, org_id: Uuid) -> Result<(), Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, huxley_inventory::MODULE, org_id)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        if on {
            Ok(())
        } else {
            Err(error("module_disabled", "Inventory is turned off"))
        }
    }

    /// `core.purchase_order.decide`: approves a submitted purchase order
    /// (in the run's organization or below) or sends it back to draft.
    /// Decided through an approval step, the approver must hold
    /// `procurement:approve` at the order's organization, and may not
    /// approve their own order where the organization forbids it: the same
    /// rules as the Approve button. Output: the order.
    pub(crate) async fn purchase_order_decide(
        &self,
        org_id: Uuid,
        run: (Uuid, &str),
        input: &Json,
    ) -> Result<Json, Json> {
        self.purchasing_on(org_id).await?;
        let order = id(input, "purchase_order_id")?
            .ok_or_else(|| error("input", "purchase_order_id is required"))?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let decision = step_decision(&mut tx, run, input).await?;
        let o = orders::get(&mut tx, order).await.map_err(inventory_error)?;
        if !subtree.contains(&o.org_id) {
            return Err(error("not_found", "no such purchase order here"));
        }
        if o.status != Status::Submitted {
            return Err(error(
                "conflict",
                format!(
                    "PO-{} isn't waiting for approval (it's {})",
                    o.number,
                    json!(o.status)
                        .as_str()
                        .unwrap_or_default()
                        .replace('_', " ")
                ),
            ));
        }
        let name = decision.name.clone().unwrap_or_default();
        if decision.portal.is_some() {
            return Err(error(
                "forbidden",
                "client contacts don't approve purchase orders",
            ));
        }
        if let Some(user) = decision.user {
            let holders = huxley_authz::holders(
                &mut tx,
                huxley_authz::permissions::PROCUREMENT_APPROVE,
                o.org_id,
            )
            .await
            .map_err(internal)?;
            if !holders.contains(&user) {
                return Err(error(
                    "forbidden",
                    format!("{name} can't approve purchase orders here (procurement:approve)"),
                ));
            }
        }
        let ctx = RequestContext::system(Via::Workflow)
            .with_actor(decision.user.map_or(Actor::System, Actor::User));
        let comment = if decision.approved() {
            decision.comment.clone()
        } else {
            Some(decision.comment.clone().unwrap_or_else(|| {
                if decision.automatic() {
                    "Sent back by the approval workflow.".to_owned()
                } else {
                    format!("Sent back by {name}.")
                }
            }))
        };
        let after = orders::step(
            &mut tx,
            &ctx,
            order,
            &StepInput {
                step: if decision.approved() {
                    Step::Approve
                } else {
                    Step::Reject
                },
                version: o.version,
                comment,
            },
        )
        .await
        .map_err(inventory_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(after))
    }

    /// `core.purchase_order.reorder`: drafts a purchase order per vendor
    /// for what's at or under its reorder point at an organization's
    /// locations (`org_id`, the run's organization or one below it;
    /// default the run's), as Reorder Low Stock does. Output: `{ orders,
    /// noVendor }`, the drafts and what couldn't be ordered and why.
    pub(crate) async fn purchase_order_reorder(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let target = id(input, "org_id")?.unwrap_or(org_id);
        if !self.subtree(org_id).await?.contains(&target) {
            return Err(error(
                "input",
                "org_id is the run's organization or one below it",
            ));
        }
        self.purchasing_on(target).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let out = orders::draft_reorders(&mut tx, &ctx, target)
            .await
            .map_err(inventory_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(out))
    }
}
