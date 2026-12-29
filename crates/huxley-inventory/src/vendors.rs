//! The vendors directory (ADR-132): the companies a provider buys from and
//! that it and its clients depend on. Purchase orders and vendor risk
//! assessments (the grc module) point at a directory vendor, and clients
//! can be marked as using one.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{InventoryError, InventoryResult, required, text};

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Vendor {
    pub id: Uuid,
    /// The provider organization it belongs to.
    pub org_id: Uuid,
    pub name: String,
    pub account_number: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub website: Option<String>,
    pub address: Option<String>,
    pub currency: String,
    pub payment_terms: Option<String>,
    pub notes: Option<String>,
    pub active: bool,
    /// Purchase orders not yet received or cancelled.
    pub open_orders: i64,
    /// Clients marked as using it (that you can see).
    pub clients: i64,
    /// Vendor risk assessments of it (that you can see).
    pub assessments: i64,
    /// The highest criticality among its active risk assessments: `low`,
    /// `medium`, `high` or `critical`.
    pub criticality: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VendorInput {
    pub name: String,
    #[serde(default)]
    pub account_number: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default = "usd")]
    pub currency: String,
    #[serde(default)]
    pub payment_terms: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default = "yes")]
    pub active: bool,
}

fn usd() -> String {
    "USD".into()
}

const fn yes() -> bool {
    true
}

const SELECT: &str = "SELECT v.id, v.org_id, v.name, v.account_number, v.email, v.phone, v.website, v.address, \
        v.currency, v.payment_terms, v.notes, v.active, \
        (SELECT count(*) FROM procurement_orders o WHERE o.vendor_id = v.id \
           AND o.status NOT IN ('received', 'cancelled')) AS open_orders, \
        (SELECT count(*) FROM vendor_clients c WHERE c.vendor_id = v.id) AS clients, \
        (SELECT count(*) FROM grc_vendors g WHERE g.vendor_id = v.id) AS assessments, \
        (SELECT g.criticality FROM grc_vendors g WHERE g.vendor_id = v.id AND g.status = 'active' \
          ORDER BY CASE g.criticality WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END \
          LIMIT 1) AS criticality, v.created_at \
   FROM vendors v";

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct VendorFilter {
    /// Name contains.
    pub q: Option<String>,
    /// Include vendors no longer used.
    #[serde(default)]
    pub all: bool,
    /// Only vendors this client uses.
    pub client_id: Option<Uuid>,
}

pub async fn list(conn: &mut PgConnection, filter: &VendorFilter) -> InventoryResult<Vec<Vendor>> {
    let q = filter
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(|q| {
            format!(
                "%{}%",
                q.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
        });
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::text IS NULL OR v.name ILIKE $1) AND ($2 OR v.active) \
           AND ($3::uuid IS NULL OR EXISTS (SELECT 1 FROM vendor_clients c \
                                            WHERE c.vendor_id = v.id AND c.org_id = $3)) \
         ORDER BY lower(v.name) LIMIT 1000"
    )))
    .bind(q)
    .bind(filter.all)
    .bind(filter.client_id)
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> InventoryResult<Vendor> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE v.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(InventoryError::NotFound)
}

/// The vendor's provider organization.
pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> InventoryResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM vendors WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

/// The provider organization at or above `org`.
pub async fn provider_of(conn: &mut PgConnection, org: Uuid) -> InventoryResult<Option<Uuid>> {
    Ok(sqlx::query_scalar("SELECT huxley_provider_of($1)")
        .bind(org)
        .fetch_one(conn)
        .await?)
}

struct Checked {
    name: String,
    account: Option<String>,
    email: Option<String>,
    phone: Option<String>,
    website: Option<String>,
    address: Option<String>,
    currency: String,
    terms: Option<String>,
    notes: Option<String>,
}

async fn check(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Option<Uuid>,
    input: &VendorInput,
) -> InventoryResult<Checked> {
    let name = required("name", &input.name, 200)?;
    let email = text("email", input.email.as_deref(), 320)?;
    if email.as_deref().is_some_and(|e| !e.contains('@')) {
        return Err(InventoryError::invalid("email", "not an email address"));
    }
    let currency = input.currency.trim().to_ascii_uppercase();
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(InventoryError::invalid(
            "currency",
            "a three-letter code, e.g. USD",
        ));
    }
    if taken(&mut *conn, org_id, &name, id).await? {
        return Err(InventoryError::invalid(
            "name",
            "there's already a vendor by that name",
        ));
    }
    Ok(Checked {
        name,
        account: text("accountNumber", input.account_number.as_deref(), 100)?,
        email,
        phone: text("phone", input.phone.as_deref(), 50)?,
        website: text("website", input.website.as_deref(), 500)?,
        address: text("address", input.address.as_deref(), 1000)?,
        currency,
        terms: text("paymentTerms", input.payment_terms.as_deref(), 200)?,
        notes: text("notes", input.notes.as_deref(), 4000)?,
    })
}

/// Whether the provider has another vendor by that name (ignoring case),
/// whether or not the caller can see it.
async fn taken(
    conn: &mut PgConnection,
    org_id: Uuid,
    name: &str,
    id: Option<Uuid>,
) -> InventoryResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM vendors WHERE org_id = $1 AND lower(name) = lower($2) \
            AND id IS DISTINCT FROM $3)",
    )
    .bind(org_id)
    .bind(name)
    .bind(id)
    .fetch_one(conn)
    .await?)
}

/// Raises a vendor event for workflows (sc-333), at the vendor's provider.
async fn announce(
    conn: &mut PgConnection,
    event: &'static str,
    v: &Vendor,
    extra: serde_json::Value,
) -> InventoryResult<()> {
    let mut payload = json!({
        "vendorId": v.id, "name": v.name, "active": v.active, "email": v.email,
        "website": v.website, "accountNumber": v.account_number,
        "link": format!("/vendors/{}", v.id),
    });
    if let (Some(p), serde_json::Value::Object(more)) = (payload.as_object_mut(), extra) {
        p.extend(more);
    }
    huxley_db::outbox::emit(
        conn,
        huxley_db::outbox::DomainEvent {
            event_type: event,
            org_id: Some(v.org_id),
            subject_type: "vendor",
            subject_id: v.id,
            payload,
        },
    )
    .await?;
    Ok(())
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &VendorInput,
) -> InventoryResult<Vendor> {
    if provider_of(&mut *conn, org_id).await? != Some(org_id) {
        return Err(InventoryError::invalid(
            "orgId",
            "vendors belong to a provider organization; mark clients as using them instead",
        ));
    }
    let c = check(&mut *conn, org_id, None, input).await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO vendors (id, org_id, name, account_number, email, phone, website, address, \
            currency, payment_terms, notes, active) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id)
    .bind(org_id)
    .bind(&c.name)
    .bind(&c.account)
    .bind(&c.email)
    .bind(&c.phone)
    .bind(&c.website)
    .bind(&c.address)
    .bind(&c.currency)
    .bind(&c.terms)
    .bind(&c.notes)
    .bind(input.active)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("vendor.created")
            .org(org_id)
            .target("vendor", id)
            .details(json!({ "name": c.name })),
    )
    .await?;
    let v = get(&mut *conn, id).await?;
    announce(conn, "vendor.created", &v, json!({})).await?;
    Ok(v)
}

/// The provider's vendor by this name (ignoring case), added to the
/// directory (with `website`) when there's none. Run in system scope: the
/// caller may only see the client it's adding the vendor for.
pub async fn find_or_add(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    provider: Uuid,
    name: &str,
    website: Option<&str>,
) -> InventoryResult<Uuid> {
    let name = required("name", name, 200)?;
    let found: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM vendors WHERE org_id = $1 AND lower(name) = lower($2)")
            .bind(provider)
            .bind(&name)
            .fetch_optional(&mut *conn)
            .await?;
    if let Some(id) = found {
        return Ok(id);
    }
    let v = create(
        conn,
        ctx,
        provider,
        &VendorInput {
            name,
            account_number: None,
            email: None,
            phone: None,
            website: website.map(str::to_owned),
            address: None,
            currency: usd(),
            payment_terms: None,
            notes: None,
            active: true,
        },
    )
    .await?;
    Ok(v.id)
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &VendorInput,
) -> InventoryResult<Vendor> {
    let current = get(&mut *conn, id).await?;
    let c = check(&mut *conn, current.org_id, Some(id), input).await?;
    sqlx::query(
        "UPDATE vendors SET name = $2, account_number = $3, email = $4, phone = $5, website = $6, \
            address = $7, currency = $8, payment_terms = $9, notes = $10, active = $11, updated_at = now() \
          WHERE id = $1",
    )
    .bind(id)
    .bind(&c.name)
    .bind(&c.account)
    .bind(&c.email)
    .bind(&c.phone)
    .bind(&c.website)
    .bind(&c.address)
    .bind(&c.currency)
    .bind(&c.terms)
    .bind(&c.notes)
    .bind(input.active)
    .execute(&mut *conn)
    .await?;
    let mut changes = Vec::new();
    for (field, was, now) in [
        ("name", Some(current.name.as_str()), Some(c.name.as_str())),
        (
            "accountNumber",
            current.account_number.as_deref(),
            c.account.as_deref(),
        ),
        ("email", current.email.as_deref(), c.email.as_deref()),
        ("phone", current.phone.as_deref(), c.phone.as_deref()),
        ("website", current.website.as_deref(), c.website.as_deref()),
        ("address", current.address.as_deref(), c.address.as_deref()),
        (
            "currency",
            Some(current.currency.as_str()),
            Some(c.currency.as_str()),
        ),
        (
            "paymentTerms",
            current.payment_terms.as_deref(),
            c.terms.as_deref(),
        ),
        ("notes", current.notes.as_deref(), c.notes.as_deref()),
    ] {
        if was != now {
            changes.push(json!({ "field": field, "from": was, "to": now }));
        }
    }
    if current.active != input.active {
        changes.push(json!({ "field": "active", "from": current.active, "to": input.active }));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("vendor.updated")
            .org(current.org_id)
            .target("vendor", id)
            .details(json!({ "name": c.name, "active": input.active, "changes": changes })),
    )
    .await?;
    let v = get(&mut *conn, id).await?;
    if !changes.is_empty() {
        announce(conn, "vendor.updated", &v, json!({ "changes": changes })).await?;
    }
    Ok(v)
}

/// Removes a vendor with no purchase orders or risk assessments (turn
/// others off instead). Run where the provider is in scope.
pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> InventoryResult<()> {
    let current = get(&mut *conn, id).await?;
    let (orders, assessed, products): (bool, bool, bool) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM procurement_orders WHERE vendor_id = $1), \
                EXISTS (SELECT 1 FROM grc_vendors WHERE vendor_id = $1), \
                EXISTS (SELECT 1 FROM catalog_products WHERE vendor_id = $1)",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    if orders {
        return Err(InventoryError::Conflict(
            "it has purchase orders; turn it off instead".into(),
        ));
    }
    if assessed {
        return Err(InventoryError::Conflict(
            "it has vendor risk assessments; turn it off instead".into(),
        ));
    }
    if products {
        return Err(InventoryError::Conflict(
            "catalog products are bought from it; pick another vendor for them, or turn it off instead"
                .into(),
        ));
    }
    sqlx::query("DELETE FROM vendors WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("vendor.deleted")
            .org(current.org_id)
            .target("vendor", id)
            .details(json!({ "name": current.name })),
    )
    .await?;
    Ok(())
}

/// A client marked as using a vendor.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct VendorClient {
    pub org_id: Uuid,
    pub org_name: String,
    /// The client's vendor risk assessment of it, if there is one.
    pub assessment_id: Option<Uuid>,
    /// The client's purchase orders to it.
    pub orders: i64,
    /// The client's catalog products bought from it.
    pub products: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// The clients (that the caller can see) using a vendor.
pub async fn clients(conn: &mut PgConnection, vendor: Uuid) -> InventoryResult<Vec<VendorClient>> {
    Ok(sqlx::query_as(
        "SELECT c.org_id, o.name AS org_name, \
            (SELECT g.id FROM grc_vendors g WHERE g.vendor_id = c.vendor_id AND g.org_id = c.org_id) AS assessment_id, \
            (SELECT count(*) FROM procurement_orders p WHERE p.vendor_id = c.vendor_id AND p.org_id = c.org_id) AS orders, \
            (SELECT count(*) FROM catalog_products p WHERE p.vendor_id = c.vendor_id AND p.org_id = c.org_id) AS products, \
            c.created_at \
         FROM vendor_clients c JOIN organizations o ON o.id = c.org_id \
         WHERE c.vendor_id = $1 ORDER BY lower(o.name)",
    )
    .bind(vendor)
    .fetch_all(conn)
    .await?)
}

/// Marks `org` (an organization below the vendor's provider) as using the
/// vendor.
pub async fn add_client(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    vendor: Uuid,
    org: Uuid,
) -> InventoryResult<Vec<VendorClient>> {
    let current = get(&mut *conn, vendor).await?;
    if org == current.org_id || provider_of(&mut *conn, org).await? != Some(current.org_id) {
        return Err(InventoryError::invalid(
            "orgId",
            "a client of the vendor's provider",
        ));
    }
    let added = sqlx::query(
        "INSERT INTO vendor_clients (vendor_id, org_id, created_by) VALUES ($1, $2, $3) \
         ON CONFLICT DO NOTHING",
    )
    .bind(vendor)
    .bind(org)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if added > 0 {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("vendor.client_added")
                .org(current.org_id)
                .target("vendor", vendor)
                .details(json!({ "name": current.name, "clientId": org })),
        )
        .await?;
        announce(
            &mut *conn,
            "vendor.client_added",
            &current,
            json!({ "clientId": org, "automatic": false }),
        )
        .await?;
    }
    clients(conn, vendor).await
}

/// No longer marks `org` as using the vendor. Refused while the client has
/// a risk assessment of it, purchase orders to it or catalog products
/// bought from it: they need the client to see the vendor.
pub async fn remove_client(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    vendor: Uuid,
    org: Uuid,
) -> InventoryResult<()> {
    let current = get(&mut *conn, vendor).await?;
    let (assessed, ordered, products): (bool, bool, bool) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM grc_vendors WHERE vendor_id = $1 AND org_id = $2), \
                EXISTS (SELECT 1 FROM procurement_orders WHERE vendor_id = $1 AND org_id = $2), \
                EXISTS (SELECT 1 FROM catalog_products WHERE vendor_id = $1 AND org_id = $2)",
    )
    .bind(vendor)
    .bind(org)
    .fetch_one(&mut *conn)
    .await?;
    if assessed {
        return Err(InventoryError::Conflict(
            "the client has a vendor risk assessment of it".into(),
        ));
    }
    if ordered {
        return Err(InventoryError::Conflict(
            "the client has purchase orders to it".into(),
        ));
    }
    if products {
        return Err(InventoryError::Conflict(
            "the client has catalog products bought from it".into(),
        ));
    }
    let removed = sqlx::query("DELETE FROM vendor_clients WHERE vendor_id = $1 AND org_id = $2")
        .bind(vendor)
        .bind(org)
        .execute(&mut *conn)
        .await?
        .rows_affected();
    if removed == 0 {
        return Err(InventoryError::NotFound);
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("vendor.client_removed")
            .org(current.org_id)
            .target("vendor", vendor)
            .details(json!({ "name": current.name, "clientId": org })),
    )
    .await?;
    Ok(())
}

/// Marks `org` as using the vendor unless it's the vendor's provider: an
/// order, risk assessment or catalog product there needs the organization
/// to see it.
pub async fn ensure_client(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    vendor: Uuid,
    org: Uuid,
) -> InventoryResult<()> {
    let added: Option<(Uuid, String)> = sqlx::query_as(
        "INSERT INTO vendor_clients (vendor_id, org_id, created_by) \
         SELECT v.id, $2, $3 FROM vendors v WHERE v.id = $1 AND v.org_id <> $2 \
         ON CONFLICT DO NOTHING \
         RETURNING (SELECT v.org_id FROM vendors v WHERE v.id = $1), \
                   (SELECT v.name FROM vendors v WHERE v.id = $1)",
    )
    .bind(vendor)
    .bind(org)
    .bind(ctx.actor.id())
    .fetch_optional(&mut *conn)
    .await?;
    if let Some((provider, name)) = added {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("vendor.client_added")
                .org(provider)
                .target("vendor", vendor)
                .details(json!({ "name": name, "clientId": org, "automatic": true })),
        )
        .await?;
        // Raised in the caller's scope, which may not see the vendor row
        // (only its client): the payload is built from what we have.
        huxley_db::outbox::emit(
            conn,
            huxley_db::outbox::DomainEvent {
                event_type: "vendor.client_added",
                org_id: Some(provider),
                subject_type: "vendor",
                subject_id: vendor,
                payload: json!({
                    "vendorId": vendor, "name": name, "clientId": org, "automatic": true,
                    "link": format!("/vendors/{vendor}"),
                }),
            },
        )
        .await?;
    }
    Ok(())
}
