//! Vendor and secret-request steps (sc-333 slice 6e, ADR-011): finding and
//! keeping vendors in the directory (imports from accounting, say), and
//! asking a client for a credential.
//!
//! `core.secret_request.create` only makes the request: no step reads what
//! the client sends or saves it into the vault. That stays with staff.

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_inventory::InventoryError;
use huxley_inventory::vendors::{self, VendorFilter, VendorInput};
use huxley_secret_links::{self as links, LinkError, requests};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::hooks::{given, merged, parse};
use crate::triage::{id, internal};
use crate::walk::error;

/// A vendor's fields a step can set.
const VENDOR_KEYS: &[&str] = &[
    "name",
    "account_number",
    "email",
    "phone",
    "website",
    "address",
    "currency",
    "payment_terms",
    "notes",
    "active",
];

/// The same, as [`VendorInput`] has them.
const VENDOR_FIELDS: &[&str] = &[
    "name",
    "accountNumber",
    "email",
    "phone",
    "website",
    "address",
    "currency",
    "paymentTerms",
    "notes",
    "active",
];

fn vendor_error(e: InventoryError) -> Json {
    match e {
        InventoryError::NotFound => error("not_found", "no such vendor here"),
        InventoryError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        InventoryError::Conflict(m) => error("conflict", m),
        other => internal(other),
    }
}

fn text(input: &Json, key: &str) -> Option<String> {
    input[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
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
    /// The vendors directory is there while Inventory or Compliance is on
    /// at `org_id`.
    async fn require_vendors(&self, org_id: Uuid) -> Result<(), Json> {
        if self.module_on(huxley_inventory::MODULE, org_id).await?
            || self.module_on(huxley_grc::MODULE, org_id).await?
        {
            Ok(())
        } else {
            Err(error(
                "module_disabled",
                "The vendors directory needs Inventory or Compliance turned on",
            ))
        }
    }

    /// `core.vendor.find`: vendors the run's organization can see (at a
    /// provider, its directory; at a client, those it uses), by exact
    /// `name` (ignoring case) or by `q` (name contains), optionally only
    /// those `client_id` uses, and with `include_inactive`. Output: `{
    /// vendors, vendor }` (`vendor`: the first, or null).
    pub(crate) async fn vendor_find(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        self.require_vendors(org_id).await?;
        let name = text(input, "name");
        let filter = VendorFilter {
            q: name.clone().or_else(|| text(input, "q")),
            all: flag(input, "include_inactive")?.unwrap_or(false),
            client_id: id(input, "client_id")?,
        };
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let mut found = vendors::list(&mut tx, &filter)
            .await
            .map_err(vendor_error)?;
        tx.commit().await.map_err(internal)?;
        if let Some(name) = &name {
            found.retain(|v| v.name.to_lowercase() == name.to_lowercase());
        }
        found.truncate(100);
        let vendors: Vec<Json> = found.iter().map(|v| json!(v)).collect();
        Ok(json!({ "vendor": vendors.first().cloned().unwrap_or(Json::Null), "vendors": vendors }))
    }

    /// `core.vendor.upsert`: the run's provider organization's vendor by
    /// `name` (ignoring case), changed with what's given, or added. A
    /// client run can't: the directory is the provider's. With `client_id`
    /// (a client at the run's organization or below), marks it as using
    /// the vendor. Output: `{ vendor, created }`.
    pub(crate) async fn vendor_upsert(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        self.require_vendors(org_id).await?;
        let name = text(input, "name").ok_or_else(|| error("input", "name is required"))?;
        let subtree = self.subtree(org_id).await?;
        let client = id(input, "client_id")?;
        if client.is_some_and(|c| c == org_id || !subtree.contains(&c)) {
            return Err(error(
                "input",
                "client_id is a client below the run's organization",
            ));
        }
        let ctx = RequestContext::system(Via::Workflow);
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        if vendors::provider_of(&mut tx, org_id)
            .await
            .map_err(vendor_error)?
            != Some(org_id)
        {
            return Err(error(
                "input",
                "vendors belong to a provider organization: run this there",
            ));
        }
        let existing: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM vendors WHERE org_id = $1 AND lower(name) = lower($2)",
        )
        .bind(org_id)
        .bind(&name)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?;
        let (vendor, created) = if let Some(vendor) = existing {
            let current = vendors::get(&mut tx, vendor).await.map_err(vendor_error)?;
            let fields = merged(&json!(current), VENDOR_FIELDS, input, VENDOR_KEYS);
            let wanted: VendorInput = parse(fields)?;
            let updated = vendors::update(&mut tx, &ctx, vendor, &wanted)
                .await
                .map_err(vendor_error)?;
            (updated, false)
        } else {
            let wanted: VendorInput = parse(given(input, VENDOR_KEYS))?;
            let added = vendors::create(&mut tx, &ctx, org_id, &wanted)
                .await
                .map_err(vendor_error)?;
            (added, true)
        };
        if let Some(client) = client {
            vendors::add_client(&mut tx, &ctx, vendor.id, client)
                .await
                .map_err(vendor_error)?;
        }
        let vendor = vendors::get(&mut tx, vendor.id)
            .await
            .map_err(vendor_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "vendor": vendor, "created": created }))
    }

    /// `core.secret_request.create`: asks the run's organization (or
    /// `org_id` below it) for a secret through a one-time link in the
    /// client portal. Output: `{ id, url, expires_at }`, the link to send
    /// them (sealed in the run's history, like a secret link's). What they
    /// send never reaches the workflow: staff open it, or save it to the
    /// vault, from the request.
    pub(crate) async fn secret_request_create(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let subtree = self.subtree(org_id).await?;
        let target = id(input, "org_id")?.unwrap_or(org_id);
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
                "secret requests open in the client portal: set its address (http.portal_public_url) or the organization's portal domain",
            )
        })?;
        let hours = match text(input, "expires_in") {
            None => None,
            Some(d) => {
                let parsed = huxley_hwf::duration::parse(&d)
                    .ok_or_else(|| error("input", "expires_in is a duration, e.g. 72h"))?;
                Some(
                    i32::try_from(parsed.as_secs().div_ceil(3600))
                        .unwrap_or(i32::MAX)
                        .max(1),
                )
            }
        };
        let new = requests::NewRequest {
            org_id: target,
            label: text(input, "label"),
            message: text(input, "message"),
            allow_file: flag(input, "allow_file")?.unwrap_or(false),
            contact_id: id(input, "contact_id")?,
            ticket_id: id(input, "ticket_id")?,
            // Saving an answer into the vault is for staff, never a
            // workflow (sc-333).
            vault_item_id: None,
            expires_in_hours: hours,
        };
        let ctx = RequestContext::system(Via::Workflow);
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let created = requests::create(&mut tx, &ctx, &self.crypto, &new)
            .await
            .map_err(|e| match e {
                LinkError::Invalid { field, message } => {
                    error("input", format!("{field}: {message}"))
                }
                other => internal(other),
            })?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({
            "id": created.request.id,
            "url": requests::url(&base, &created.token),
            "expires_at": created.request.expires_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
        }))
    }
}
