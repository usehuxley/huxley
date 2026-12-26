//! `core.sales_order.from_quote`: the sales order of an accepted quote.
//! Accepting a quote used to make it in code; the built-in Sales
//! fulfilment pack does now, on `sales.quote.accepted`, so an MSP can put
//! a deposit, a hand-off or an approval first (ADR-011, sc-333).

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_sales::SalesError;
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::triage::{id, internal};
use crate::walk::error;

impl Engine {
    /// Makes the sales order for an accepted quote at the run's
    /// organization or below, or returns the one it has. Output: the order.
    pub(crate) async fn sales_order_from_quote(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let quote = id(input, "quote_id")?.ok_or_else(|| error("input", "quote_id is required"))?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let quote_org = huxley_sales::quotes::org_of(&mut tx, quote)
            .await
            .map_err(internal)?
            .ok_or_else(|| error("not_found", "there's no such quote here"))?;
        // Module settings live on the top organization, outside a client
        // run's scope: check them in system scope.
        let mut system = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut system, huxley_sales::MODULE, quote_org)
            .await
            .map_err(internal)?;
        system.commit().await.map_err(internal)?;
        if !on {
            return Err(error("module_disabled", "Sales is turned off"));
        }
        let ctx = RequestContext::system(Via::Workflow);
        let map = |e: SalesError| match e {
            SalesError::NotFound => error("not_found", "there's no such quote here"),
            SalesError::Conflict(m) => error("conflict", m),
            other => internal(other),
        };
        let order = huxley_sales::orders::from_quote(&mut tx, &ctx, quote)
            .await
            .map_err(map)?;
        let order = huxley_sales::orders::get(&mut tx, order)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(order))
    }
}
