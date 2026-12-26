//! The storefront (ADR-147): what clients may ask to have quoted from the
//! portal, and what they asked for.
//!
//! - **Categories** (with subcategories, two levels) and **items**, kept
//!   instance-wide like stages. An item is a catalog product (whose name,
//!   description, unit, billing and price fill what the item leaves out)
//!   or a generic item with an optional estimated price or price range.
//! - **Prices** show when the item says so, or when it inherits and the
//!   storefront shows prices. Costs never leave the catalog.
//! - An item may be limited to some clients (and their sub-organizations).
//! - A **request** keeps its lines as the items were and becomes an
//!   opportunity for the client: source `Storefront`, the requester as its
//!   contact, the estimate as its value, owned by the client's account
//!   manager (else the storefront's default owner), who is told, as is the
//!   storefront's team. Raises `sales.storefront.requested`.
//! - A request's **status** follows its opportunity and quotes:
//!   requested, quoted, accepted or closed; before that it may be pending
//!   approval or rejected (by a client approver), and the client may
//!   cancel it.
//! - Products are priced from the client's price book (sc-327).
//! - With **approval** on, a client user's request (over the threshold)
//!   waits for a client approver before it reaches sales (sc-327).
//! - Until it's quoted, the client can change or cancel a request.

use std::collections::HashSet;
use std::fmt::Write as _;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use huxley_notify::{Notice, kinds};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::opportunities::{self, OpportunityInput};
use crate::price_books::{self, Pricing};
use crate::quotes::{self, Billing, LineInput, Quote, QuoteInput};
use crate::{SalesError, SalesResult, currency, plain, plain_opt, required, text};

/// The module's key in the registry.
pub const MODULE: &str = "storefront";

/// The opportunity's source for requests.
pub const SOURCE: &str = "Storefront";

/// Whether an item's estimated price shows.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema, sqlx::Type,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = StorefrontShowPrice)]
pub enum ShowPrice {
    /// As the storefront's setting.
    #[default]
    Inherit,
    Show,
    Hide,
}

// ---- settings ----

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = StorefrontSettings)]
#[allow(clippy::struct_excessive_bools)] // independent switches on one settings page
pub struct Settings {
    /// Estimated prices show unless an item says otherwise.
    pub show_prices: bool,
    /// Generic items' prices and the opportunities' currency.
    pub currency: String,
    /// Offered to every client; else only to `client_ids`.
    pub all_clients: bool,
    /// The clients it's offered to (and their sub-organizations) when not all are.
    #[sqlx(skip)]
    pub clients: Vec<ClientRef>,
    /// Client users may request too (approvers and admins always may).
    pub everyone_requests: bool,
    /// Clients may describe something that isn't listed.
    pub allow_custom: bool,
    /// Shown at the top of the portal's storefront.
    pub intro: String,
    /// Owns the opportunity when the client has no account manager.
    pub default_owner_id: Option<Uuid>,
    pub default_owner_name: Option<String>,
    /// Told about every request.
    pub notify_team_id: Option<Uuid>,
    pub notify_team_name: Option<String>,
    /// Client users' requests go to a client approver before sales.
    pub approval: bool,
    /// Only requests whose first-year estimate (one-time plus 12 months of
    /// recurring) is at least this need approval; none: every request.
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>)]
    pub approval_threshold: Option<Decimal>,
    pub version: i32,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = StorefrontClient)]
pub struct ClientRef {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = StorefrontSettingsInput)]
#[allow(clippy::struct_excessive_bools)] // independent switches on one settings page
pub struct SettingsInput {
    pub show_prices: bool,
    pub currency: String,
    #[serde(default = "yes")]
    pub all_clients: bool,
    /// Used when not offered to all clients.
    #[serde(default)]
    pub client_ids: Vec<Uuid>,
    pub everyone_requests: bool,
    pub allow_custom: bool,
    #[serde(default)]
    pub intro: String,
    #[serde(default)]
    pub default_owner_id: Option<Uuid>,
    #[serde(default)]
    pub notify_team_id: Option<Uuid>,
    /// Client users' requests go to a client approver before sales.
    #[serde(default)]
    pub approval: bool,
    /// Only requests worth at least this (first year) need approval; none: all.
    #[serde(default, deserialize_with = "crate::money_opt")]
    #[schema(value_type = Option<String>)]
    pub approval_threshold: Option<Decimal>,
    /// The version you read.
    pub version: i32,
}

pub async fn settings(conn: &mut PgConnection) -> SalesResult<Settings> {
    let mut s: Settings = sqlx::query_as(
        "SELECT s.show_prices, s.currency, s.all_clients, s.everyone_requests, s.allow_custom, s.intro, \
                s.default_owner_id, u.display_name AS default_owner_name, \
                s.notify_team_id, t.name AS notify_team_name, s.approval, s.approval_threshold, s.version \
           FROM storefront_settings s \
           LEFT JOIN users u ON u.id = s.default_owner_id \
           LEFT JOIN teams t ON t.id = s.notify_team_id",
    )
    .fetch_one(&mut *conn)
    .await?;
    s.clients = sqlx::query_as(
        "SELECT o.id, o.name FROM storefront_clients c JOIN organizations o ON o.id = c.org_id \
          ORDER BY lower(o.name)",
    )
    .fetch_all(conn)
    .await?;
    Ok(s)
}

/// Whether the storefront is offered to the client `org_id` (the module
/// being on is the caller's to check).
pub async fn offered_to(conn: &mut PgConnection, org_id: Uuid) -> SalesResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT (SELECT all_clients FROM storefront_settings) OR EXISTS ( \
            SELECT 1 FROM storefront_clients c JOIN organizations o ON o.id = c.org_id \
             WHERE o.path @> (SELECT path FROM organizations WHERE id = $1))",
    )
    .bind(org_id)
    .fetch_one(conn)
    .await?)
}

async fn check_clients(conn: &mut PgConnection, field: &str, ids: &[Uuid]) -> SalesResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let found: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM organizations WHERE id = ANY($1) AND kind = 'client' AND status = 'active'",
    )
    .bind(ids)
    .fetch_one(conn)
    .await?;
    let unique: HashSet<_> = ids.iter().collect();
    if usize::try_from(found).unwrap_or(0) == unique.len() {
        Ok(())
    } else {
        Err(SalesError::invalid(field, "not all of them are clients"))
    }
}

pub async fn set_settings(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &SettingsInput,
) -> SalesResult<Settings> {
    let currency = currency(&input.currency)?;
    if input.intro.chars().count() > 4000 {
        return Err(SalesError::invalid("intro", "at most 4000 characters"));
    }
    if let Some(user) = input.default_owner_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM users WHERE id = $1 AND kind = 'human' AND status = 'active')",
        )
        .bind(user)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(SalesError::invalid("defaultOwnerId", "not an active user"));
        }
    }
    if let Some(team) = input.notify_team_id {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM teams WHERE id = $1)")
            .bind(team)
            .fetch_one(&mut *conn)
            .await?;
        if !ok {
            return Err(SalesError::invalid("notifyTeamId", "not a team"));
        }
    }
    check_clients(&mut *conn, "clientIds", &input.client_ids).await?;
    if input.approval_threshold.is_some_and(|t| t < Decimal::ZERO) {
        return Err(SalesError::invalid(
            "approvalThreshold",
            "can't be negative",
        ));
    }
    let done = sqlx::query(
        "UPDATE storefront_settings SET show_prices = $2, currency = $3, everyone_requests = $4, \
            allow_custom = $5, intro = $6, default_owner_id = $7, notify_team_id = $8, all_clients = $9, \
            approval = $10, approval_threshold = $11, \
            version = version + 1, updated_at = now() WHERE version = $1",
    )
    .bind(input.version)
    .bind(input.show_prices)
    .bind(&currency)
    .bind(input.everyone_requests)
    .bind(input.allow_custom)
    .bind(input.intro.trim())
    .bind(input.default_owner_id)
    .bind(input.notify_team_id)
    .bind(input.all_clients)
    .bind(input.approval)
    .bind(input.approval_threshold)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(SalesError::VersionConflict);
    }
    sqlx::query("DELETE FROM storefront_clients")
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO storefront_clients (org_id) SELECT DISTINCT o FROM unnest($1::uuid[]) AS o",
    )
    .bind(&input.client_ids)
    .execute(&mut *conn)
    .await?;
    let s = settings(&mut *conn).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("storefront.settings_changed").details(json!({
            "showPrices": s.show_prices, "currency": s.currency,
            "everyoneRequests": s.everyone_requests, "allowCustom": s.allow_custom,
            "allClients": s.all_clients, "clientIds": input.client_ids,
            "defaultOwnerId": s.default_owner_id, "notifyTeamId": s.notify_team_id,
            "approval": s.approval,
            "approvalThreshold": s.approval_threshold.map(|t| t.normalize().to_string()),
        })),
    )
    .await?;
    Ok(s)
}

// ---- categories ----

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = StorefrontCategory)]
pub struct Category {
    pub id: Uuid,
    /// The category it's a subcategory of.
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub description: String,
    pub position: i32,
    /// Items directly in it.
    #[schema(required = false)]
    pub items: i64,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = StorefrontCategoryInput)]
pub struct CategoryInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Makes it a subcategory of a top-level category.
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    /// Where it goes among its siblings (default: last).
    #[serde(default)]
    pub position: Option<i32>,
}

/// Every category, top-level ones first by position, each followed by
/// nothing in particular: callers build the tree from `parentId`.
pub async fn categories(conn: &mut PgConnection) -> SalesResult<Vec<Category>> {
    Ok(sqlx::query_as(
        "SELECT c.id, c.parent_id, c.name, c.description, c.position, \
                (SELECT count(*) FROM storefront_items i WHERE i.category_id = c.id) AS items \
           FROM storefront_categories c \
          ORDER BY c.parent_id IS NOT NULL, c.position, lower(c.name)",
    )
    .fetch_all(conn)
    .await?)
}

async fn category(conn: &mut PgConnection, id: Uuid) -> SalesResult<Category> {
    sqlx::query_as(
        "SELECT c.id, c.parent_id, c.name, c.description, c.position, \
                (SELECT count(*) FROM storefront_items i WHERE i.category_id = c.id) AS items \
           FROM storefront_categories c WHERE c.id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(SalesError::NotFound)
}

fn category_taken(name: &str) -> impl FnOnce(sqlx::Error) -> SalesError + '_ {
    move |e| match huxley_db::violated_constraint(&e) {
        Some("storefront_categories_name") => {
            SalesError::invalid("name", format!("{name} is already here"))
        }
        _ => e.into(),
    }
}

async fn check_category(
    conn: &mut PgConnection,
    id: Option<Uuid>,
    input: &CategoryInput,
) -> SalesResult<(String, String)> {
    let name = required("name", &input.name, 100)?;
    let description = text("description", Some(&input.description), 2000)?.unwrap_or_default();
    if let Some(parent) = input.parent_id {
        if Some(parent) == id {
            return Err(SalesError::invalid("parentId", "not itself"));
        }
        let p = category(&mut *conn, parent)
            .await
            .map_err(|_| SalesError::invalid("parentId", "not a category"))?;
        if p.parent_id.is_some() {
            return Err(SalesError::invalid(
                "parentId",
                "subcategories go under a top-level category",
            ));
        }
        if let Some(id) = id {
            let has_children: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM storefront_categories WHERE parent_id = $1)",
            )
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
            if has_children {
                return Err(SalesError::invalid(
                    "parentId",
                    "it has subcategories, so it stays top-level",
                ));
            }
        }
    }
    Ok((name, description))
}

pub async fn create_category(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &CategoryInput,
) -> SalesResult<Category> {
    let (name, description) = check_category(&mut *conn, None, input).await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO storefront_categories (id, parent_id, name, description, position) \
         VALUES ($1, $2, $3, $4, coalesce($5, (SELECT coalesce(max(position), 0) + 1 \
                 FROM storefront_categories WHERE parent_id IS NOT DISTINCT FROM $2)))",
    )
    .bind(id)
    .bind(input.parent_id)
    .bind(&name)
    .bind(&description)
    .bind(input.position)
    .execute(&mut *conn)
    .await
    .map_err(category_taken(&name))?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("storefront.category_created")
            .target("storefront_category", id)
            .details(json!({ "name": name, "parentId": input.parent_id })),
    )
    .await?;
    category(conn, id).await
}

pub async fn update_category(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &CategoryInput,
) -> SalesResult<Category> {
    let before = category(&mut *conn, id).await?;
    let (name, description) = check_category(&mut *conn, Some(id), input).await?;
    sqlx::query(
        "UPDATE storefront_categories SET parent_id = $2, name = $3, description = $4, \
            position = coalesce($5, position) WHERE id = $1",
    )
    .bind(id)
    .bind(input.parent_id)
    .bind(&name)
    .bind(&description)
    .bind(input.position)
    .execute(&mut *conn)
    .await
    .map_err(category_taken(&name))?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("storefront.category_updated")
            .target("storefront_category", id)
            .details(json!({ "before": before.name, "after": name, "parentId": input.parent_id })),
    )
    .await?;
    category(conn, id).await
}

/// Deletes an empty category (no items or subcategories).
pub async fn delete_category(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> SalesResult<()> {
    let c = category(&mut *conn, id).await?;
    let children: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM storefront_categories WHERE parent_id = $1)",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    if children || c.items > 0 {
        return Err(SalesError::Conflict(
            "Move its items and subcategories elsewhere first.".into(),
        ));
    }
    sqlx::query("DELETE FROM storefront_categories WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("storefront.category_deleted")
            .target("storefront_category", id)
            .details(json!({ "name": c.name })),
    )
    .await?;
    Ok(())
}

// ---- items ----

/// The catalog product an item is.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = StorefrontProduct)]
pub struct ProductRef {
    pub id: Uuid,
    pub sku: String,
    pub name: String,
    pub active: bool,
    pub currency: String,
}

/// What the client sees of an item: its own values, else its product's.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = StorefrontDisplay)]
pub struct Display {
    pub name: String,
    pub description: String,
    pub unit: String,
    pub billing: Billing,
    /// The estimate (the low end of a range), when there is one.
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>)]
    pub price: Option<Decimal>,
    /// The high end of a range.
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>)]
    pub price_max: Option<Decimal>,
    pub currency: String,
    /// Whether the client sees the price.
    pub price_shown: bool,
    /// Whether it would show, were there a price.
    #[serde(skip)]
    pub(crate) shows: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = StorefrontItem)]
pub struct Item {
    pub id: Uuid,
    pub category_id: Option<Uuid>,
    pub product: Option<ProductRef>,
    /// The item's own values (none: the product's).
    pub name: Option<String>,
    pub description: String,
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>)]
    pub price: Option<Decimal>,
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>)]
    pub price_max: Option<Decimal>,
    pub currency: Option<String>,
    pub billing: Option<Billing>,
    pub unit: Option<String>,
    pub show_price: ShowPrice,
    pub has_image: bool,
    /// The image's malware scan (ADR-094): `pending`, `clean`, `infected`
    /// or `failed`; none when it was uploaded with scanning off.
    pub image_scan: Option<String>,
    pub active: bool,
    pub position: i32,
    /// Shown only to these clients (and their sub-organizations); empty
    /// for everyone.
    pub org_ids: Vec<Uuid>,
    /// As the client sees it.
    pub display: Display,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = StorefrontItemInput)]
pub struct ItemInput {
    #[serde(default)]
    pub category_id: Option<Uuid>,
    /// A catalog product; leave out for a generic item (which needs a name).
    #[serde(default)]
    pub product_id: Option<Uuid>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: String,
    /// The estimate, or the low end of a range.
    #[serde(default, deserialize_with = "crate::money_opt")]
    #[schema(value_type = Option<String>)]
    pub price: Option<Decimal>,
    #[serde(default, deserialize_with = "crate::money_opt")]
    #[schema(value_type = Option<String>)]
    pub price_max: Option<Decimal>,
    /// Defaults to the storefront's.
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub billing: Option<Billing>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub show_price: ShowPrice,
    #[serde(default = "yes")]
    pub active: bool,
    #[serde(default)]
    pub position: Option<i32>,
    /// Only these clients see it (empty: everyone).
    #[serde(default)]
    pub org_ids: Vec<Uuid>,
    /// The version you read (updates only).
    #[serde(default)]
    pub version: Option<i32>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ItemFilter {
    pub category_id: Option<Uuid>,
    /// In the item's or its product's name or SKU.
    pub q: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    id: Uuid,
    category_id: Option<Uuid>,
    product_id: Option<Uuid>,
    name: Option<String>,
    description: String,
    price: Option<Decimal>,
    price_max: Option<Decimal>,
    currency: Option<String>,
    billing: Option<Billing>,
    unit: Option<String>,
    show_price: ShowPrice,
    image_type: Option<String>,
    image_scan: Option<String>,
    active: bool,
    position: i32,
    version: i32,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    p_sku: Option<String>,
    p_name: Option<String>,
    p_description: Option<String>,
    p_unit: Option<String>,
    p_billing: Option<Billing>,
    p_price: Option<Decimal>,
    p_currency: Option<String>,
    p_active: Option<bool>,
    org_ids: Vec<Uuid>,
}

const ITEM_SELECT: &str = "SELECT i.id, i.category_id, i.product_id, i.name, i.description, \
        i.price, i.price_max, i.currency, i.billing, i.unit, i.show_price, i.image_type, fs.status AS image_scan, i.active, \
        i.position, i.version, i.created_at, i.updated_at, \
        p.sku AS p_sku, p.name AS p_name, p.description AS p_description, p.unit AS p_unit, \
        p.billing AS p_billing, \
        coalesce(p.price, (SELECT sum(c.price * b.quantity) FROM catalog_bundle_items b \
                            JOIN catalog_products c ON c.id = b.product_id WHERE b.bundle_id = p.id)) AS p_price, \
        p.currency AS p_currency, p.active AS p_active, \
        coalesce((SELECT array_agg(io.org_id ORDER BY io.org_id) FROM storefront_item_orgs io \
                   WHERE io.item_id = i.id), '{}') AS org_ids \
   FROM storefront_items i \
   LEFT JOIN catalog_products p ON p.id = i.product_id \
   LEFT JOIN storefront_categories cat ON cat.id = i.category_id \
   LEFT JOIN file_scans fs ON fs.storage_key = i.image_key";

/// Shown to the client `$1`: active, its product (if any) active, and not
/// limited to other clients.
const VISIBLE_TO: &str = "i.active AND (i.product_id IS NULL OR p.active) \
    AND (i.product_id IS NOT NULL OR i.name IS NOT NULL) \
    AND (NOT EXISTS (SELECT 1 FROM storefront_item_orgs io WHERE io.item_id = i.id) \
         OR EXISTS (SELECT 1 FROM storefront_item_orgs io JOIN organizations o ON o.id = io.org_id \
                     WHERE io.item_id = i.id \
                       AND o.path @> (SELECT path FROM organizations WHERE id = $1)))";

const ITEM_ORDER: &str = "ORDER BY cat.parent_id IS NOT NULL, cat.position NULLS LAST, i.position, lower(coalesce(i.name, p.name))";

impl ItemRow {
    fn into_item(self, s: &Settings) -> Item {
        let product = self.product_id.map(|id| ProductRef {
            id,
            sku: self.p_sku.clone().unwrap_or_default(),
            name: self.p_name.clone().unwrap_or_default(),
            active: self.p_active.unwrap_or(false),
            currency: self
                .p_currency
                .clone()
                .unwrap_or_else(|| s.currency.clone()),
        });
        let (price, price_max, currency) = if self.price.is_some() {
            (
                self.price,
                self.price_max,
                self.currency.clone().unwrap_or_else(|| s.currency.clone()),
            )
        } else if self.product_id.is_some() {
            (
                self.p_price,
                None,
                self.p_currency
                    .clone()
                    .unwrap_or_else(|| s.currency.clone()),
            )
        } else {
            (
                None,
                None,
                self.currency.clone().unwrap_or_else(|| s.currency.clone()),
            )
        };
        let shows = match self.show_price {
            ShowPrice::Show => true,
            ShowPrice::Hide => false,
            ShowPrice::Inherit => s.show_prices,
        };
        let display = Display {
            name: self
                .name
                .clone()
                .or(self.p_name)
                .unwrap_or_else(|| "Removed product".into()),
            description: if self.description.is_empty() {
                self.p_description.unwrap_or_default()
            } else {
                self.description.clone()
            },
            unit: self
                .unit
                .clone()
                .or(self.p_unit)
                .unwrap_or_else(|| "each".into()),
            billing: self.billing.or(self.p_billing).unwrap_or_default(),
            price,
            price_max,
            currency,
            price_shown: shows && price.is_some(),
            shows,
        };
        Item {
            id: self.id,
            category_id: self.category_id,
            product,
            name: self.name,
            description: self.description,
            price: self.price,
            price_max: self.price_max,
            currency: self.currency,
            billing: self.billing,
            unit: self.unit,
            show_price: self.show_price,
            has_image: self.image_type.is_some(),
            image_scan: self.image_scan,
            active: self.active,
            position: self.position,
            org_ids: self.org_ids,
            display,
            version: self.version,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

/// Every item, in category order (staff).
pub async fn items(conn: &mut PgConnection, filter: &ItemFilter) -> SalesResult<Vec<Item>> {
    let s = settings(&mut *conn).await?;
    let q = filter.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
    let rows: Vec<ItemRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ITEM_SELECT} WHERE ($1::uuid IS NULL OR i.category_id = $1) \
            AND ($2::text IS NULL OR i.name ILIKE '%' || $2 || '%' OR p.name ILIKE '%' || $2 || '%' \
                 OR p.sku ILIKE '%' || $2 || '%') {ITEM_ORDER} LIMIT 2000"
    )))
    .bind(filter.category_id)
    .bind(q)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.into_iter().map(|r| r.into_item(&s)).collect())
}

pub async fn item(conn: &mut PgConnection, id: Uuid) -> SalesResult<Item> {
    let s = settings(&mut *conn).await?;
    let row: ItemRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ITEM_SELECT} WHERE i.id = $1"
    )))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(SalesError::NotFound)?;
    Ok(row.into_item(&s))
}

struct CheckedItem {
    name: Option<String>,
    description: String,
    currency: Option<String>,
    unit: Option<String>,
}

async fn check_item(conn: &mut PgConnection, input: &ItemInput) -> SalesResult<CheckedItem> {
    let name = text("name", input.name.as_deref(), 200)?;
    if input.product_id.is_none() && name.is_none() {
        return Err(SalesError::invalid(
            "name",
            "required for an item that isn't a product",
        ));
    }
    if let Some(product) = input.product_id {
        let ok: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM catalog_products WHERE id = $1)")
                .bind(product)
                .fetch_one(&mut *conn)
                .await?;
        if !ok {
            return Err(SalesError::invalid("productId", "not in the catalog"));
        }
    }
    if let Some(cat) = input.category_id {
        category(&mut *conn, cat)
            .await
            .map_err(|_| SalesError::invalid("categoryId", "not a category"))?;
    }
    if input.price.is_some_and(|p| p < Decimal::ZERO) {
        return Err(SalesError::invalid("price", "can't be negative"));
    }
    match (input.price, input.price_max) {
        (None, Some(_)) => {
            return Err(SalesError::invalid(
                "priceMax",
                "give the low end of the range as the price",
            ));
        }
        (Some(lo), Some(hi)) if hi < lo => {
            return Err(SalesError::invalid("priceMax", "at least the price"));
        }
        _ => {}
    }
    let description = text("description", Some(&input.description), 4000)?.unwrap_or_default();
    let currency = input
        .currency
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(currency)
        .transpose()?;
    let unit = text("unit", input.unit.as_deref(), 32)?;
    check_clients(&mut *conn, "orgIds", &input.org_ids).await?;
    Ok(CheckedItem {
        name,
        description,
        currency,
        unit,
    })
}

async fn set_item_orgs(conn: &mut PgConnection, id: Uuid, orgs: &[Uuid]) -> SalesResult<()> {
    sqlx::query("DELETE FROM storefront_item_orgs WHERE item_id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO storefront_item_orgs (item_id, org_id) \
         SELECT $1, o FROM unnest($2::uuid[]) AS o ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(orgs)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn create_item(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &ItemInput,
) -> SalesResult<Item> {
    let c = check_item(&mut *conn, input).await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO storefront_items (id, category_id, product_id, name, description, price, price_max, \
            currency, billing, unit, show_price, active, position, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, \
                 coalesce($13, (SELECT coalesce(max(position), 0) + 1 FROM storefront_items \
                                 WHERE category_id IS NOT DISTINCT FROM $2)), $14)",
    )
    .bind(id)
    .bind(input.category_id)
    .bind(input.product_id)
    .bind(&c.name)
    .bind(&c.description)
    .bind(input.price)
    .bind(input.price_max)
    .bind(&c.currency)
    .bind(input.billing)
    .bind(&c.unit)
    .bind(input.show_price)
    .bind(input.active)
    .bind(input.position)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    set_item_orgs(&mut *conn, id, &input.org_ids).await?;
    let i = item(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("storefront.item_created")
            .target("storefront_item", id)
            .details(json!({ "name": i.display.name, "productId": input.product_id })),
    )
    .await?;
    Ok(i)
}

pub async fn update_item(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ItemInput,
) -> SalesResult<Item> {
    let before = item(&mut *conn, id).await?;
    let c = check_item(&mut *conn, input).await?;
    let version = input
        .version
        .ok_or_else(|| SalesError::invalid("version", "send the version you read"))?;
    let done = sqlx::query(
        "UPDATE storefront_items SET category_id = $3, product_id = $4, name = $5, description = $6, \
            price = $7, price_max = $8, currency = $9, billing = $10, unit = $11, show_price = $12, \
            active = $13, position = coalesce($14, position), version = version + 1, updated_at = now() \
          WHERE id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .bind(input.category_id)
    .bind(input.product_id)
    .bind(&c.name)
    .bind(&c.description)
    .bind(input.price)
    .bind(input.price_max)
    .bind(&c.currency)
    .bind(input.billing)
    .bind(&c.unit)
    .bind(input.show_price)
    .bind(input.active)
    .bind(input.position)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(SalesError::VersionConflict);
    }
    set_item_orgs(&mut *conn, id, &input.org_ids).await?;
    let i = item(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("storefront.item_updated")
            .target("storefront_item", id)
            .details(json!({
                "before": { "name": before.display.name, "price": before.price.map(|p| p.normalize().to_string()),
                            "active": before.active },
                "after": { "name": i.display.name, "price": i.price.map(|p| p.normalize().to_string()),
                           "active": i.active },
            })),
    )
    .await?;
    Ok(i)
}

/// Deletes an item; requests keep their lines. Returns its image's storage
/// key, for the caller to remove.
pub async fn delete_item(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> SalesResult<Option<String>> {
    let i = item(&mut *conn, id).await?;
    let key: Option<String> =
        sqlx::query_scalar("DELETE FROM storefront_items WHERE id = $1 RETURNING image_key")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("storefront.item_deleted")
            .target("storefront_item", id)
            .details(json!({ "name": i.display.name })),
    )
    .await?;
    Ok(key)
}

/// The image types an item may have.
pub fn image_type(content_type: &str, data: &[u8]) -> Option<&'static str> {
    // Trust the bytes, not the header.
    let sniffed = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if data.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        "image/gif"
    } else if data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        "image/webp"
    } else {
        return None;
    };
    let claimed = content_type.split(';').next().unwrap_or("").trim();
    (claimed.is_empty() || claimed == "application/octet-stream" || claimed == sniffed)
        .then_some(sniffed)
}

/// Keeps `key` (already stored) as the item's image. Returns the key it
/// replaces, for the caller to remove.
pub async fn set_image(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    key: Option<&str>,
    kind: Option<&str>,
) -> SalesResult<Option<String>> {
    let old: Option<Option<String>> = sqlx::query_scalar(
        "UPDATE storefront_items i SET image_key = $2, image_type = $3, version = version + 1, \
            updated_at = now() FROM (SELECT image_key FROM storefront_items WHERE id = $1) old \
          WHERE i.id = $1 RETURNING old.image_key",
    )
    .bind(id)
    .bind(key)
    .bind(kind)
    .fetch_optional(&mut *conn)
    .await?;
    let old = old.ok_or(SalesError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(if key.is_some() {
            "storefront.item_image_set"
        } else {
            "storefront.item_image_removed"
        })
        .target("storefront_item", id),
    )
    .await?;
    Ok(old)
}

/// The item an image (by its storage key) belongs to.
pub async fn item_with_image(conn: &mut PgConnection, key: &str) -> SalesResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM storefront_items WHERE image_key = $1")
            .bind(key)
            .fetch_optional(conn)
            .await?,
    )
}

/// The item's image: its storage key and type.
pub async fn image_of(conn: &mut PgConnection, id: Uuid) -> SalesResult<(String, String)> {
    let row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT image_key, image_type FROM storefront_items WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?;
    match row {
        Some((Some(key), Some(kind))) => Ok((key, kind)),
        _ => Err(SalesError::NotFound),
    }
}

// ---- the portal's view ----

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalStorefrontItem {
    pub id: Uuid,
    pub category_id: Option<Uuid>,
    pub name: String,
    pub description: String,
    /// The catalog SKU, for products.
    pub sku: Option<String>,
    pub unit: String,
    pub billing: Billing,
    /// The estimate, when shown.
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>)]
    pub price: Option<Decimal>,
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>)]
    pub price_max: Option<Decimal>,
    pub currency: String,
    pub has_image: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalStorefrontCategory {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalStorefront {
    pub intro: String,
    /// Whether they may send a request.
    pub can_request: bool,
    /// Whether they may describe something that isn't listed.
    pub allow_custom: bool,
    /// Categories with something to show, top-level first.
    pub categories: Vec<PortalStorefrontCategory>,
    pub items: Vec<PortalStorefrontItem>,
}

fn portal_item(i: Item) -> PortalStorefrontItem {
    let shown = i.display.price_shown;
    PortalStorefrontItem {
        id: i.id,
        category_id: i.category_id,
        name: i.display.name,
        description: i.display.description,
        sku: i.product.map(|p| p.sku),
        unit: i.display.unit,
        billing: i.display.billing,
        price: i.display.price.filter(|_| shown),
        price_max: i.display.price_max.filter(|_| shown),
        currency: i.display.currency,
        // Only scanned-clean images (or ones from before scanning was on).
        has_image: i.has_image && i.image_scan.as_deref().is_none_or(|s| s == "clean"),
    }
}

/// A product item as the client is priced (sc-327): its price book's own
/// price for the product, else the book's discount off the list price
/// (when the item has no estimate of its own).
fn client_priced(mut i: Item, pricing: &Pricing) -> Item {
    if let Some(p) = &i.product {
        if let Some(price) = pricing.prices.get(&p.id) {
            i.display.price = Some(*price);
            i.display.price_max = None;
            i.display.currency.clone_from(&p.currency);
        } else if i.price.is_none() {
            i.display.price = i.display.price.map(|v| pricing.discounted(v));
        }
        i.display.price_shown = i.display.shows && i.display.price.is_some();
    }
    i
}

/// The items `org_id` may see, as `Item`s (with what's hidden still set),
/// priced for it.
async fn visible_items(conn: &mut PgConnection, org_id: Uuid) -> SalesResult<Vec<Item>> {
    let s = settings(&mut *conn).await?;
    let pricing = price_books::for_client(&mut *conn, org_id).await?;
    let rows: Vec<ItemRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ITEM_SELECT} WHERE {VISIBLE_TO} {ITEM_ORDER}"
    )))
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| client_priced(r.into_item(&s), &pricing))
        .collect())
}

/// What the client `org_id` sees. `can_request` is the caller's answer for
/// the account (see [`may_request`]).
pub async fn portal(
    conn: &mut PgConnection,
    org_id: Uuid,
    can_request: bool,
) -> SalesResult<PortalStorefront> {
    let s = settings(&mut *conn).await?;
    let items = visible_items(&mut *conn, org_id).await?;
    let all = categories(&mut *conn).await?;
    let used: HashSet<Uuid> = items.iter().filter_map(|i| i.category_id).collect();
    let parents: HashSet<Uuid> = all
        .iter()
        .filter(|c| used.contains(&c.id))
        .filter_map(|c| c.parent_id)
        .collect();
    let categories = all
        .into_iter()
        .filter(|c| used.contains(&c.id) || parents.contains(&c.id))
        .map(|c| PortalStorefrontCategory {
            id: c.id,
            parent_id: c.parent_id,
            name: c.name,
            description: c.description,
        })
        .collect();
    Ok(PortalStorefront {
        intro: s.intro,
        can_request,
        allow_custom: s.allow_custom,
        categories,
        items: items.into_iter().map(portal_item).collect(),
    })
}

/// Whether an account may request: approvers and admins always (the
/// caller says), anyone when the storefront lets everyone.
pub async fn may_request(conn: &mut PgConnection, approver: bool) -> SalesResult<bool> {
    Ok(approver || settings(conn).await?.everyone_requests)
}

/// Whether the client may see the item's image.
pub async fn portal_image(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> SalesResult<(String, String)> {
    let visible: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT EXISTS (SELECT 1 FROM storefront_items i LEFT JOIN catalog_products p ON p.id = i.product_id \
          WHERE i.id = $2 AND {VISIBLE_TO})"
    )))
    .bind(org_id)
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    if !visible {
        return Err(SalesError::NotFound);
    }
    image_of(conn, id).await
}

// ---- requests ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = StorefrontRequestStatus)]
pub enum RequestStatus {
    /// Waiting for a client approver; sales hasn't seen it.
    PendingApproval,
    /// A client approver turned it down.
    Rejected,
    /// Asked for; nothing sent yet.
    Requested,
    /// A quote was sent.
    Quoted,
    /// A quote was accepted (or the opportunity won).
    Accepted,
    /// The opportunity was lost or removed.
    Closed,
    /// The client cancelled it.
    Cancelled,
}

impl RequestStatus {
    /// Whether the client may still change or cancel it: until it's quoted.
    pub fn open_to_changes(self) -> bool {
        matches!(self, Self::PendingApproval | Self::Requested)
    }
}

/// Where a request's approval stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = StorefrontApprovalStatus)]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = StorefrontRequestLineInput)]
pub struct RequestLineInput {
    pub item_id: Uuid,
    #[serde(deserialize_with = "crate::money")]
    #[schema(value_type = String)]
    pub quantity: Decimal,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = StorefrontRequestInput)]
pub struct RequestInput {
    #[serde(default)]
    pub lines: Vec<RequestLineInput>,
    /// Something that isn't listed, in their words.
    #[serde(default)]
    pub custom_request: String,
    #[serde(default)]
    pub note: String,
    /// The version you read (changes only).
    #[serde(default)]
    pub version: Option<i32>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = StorefrontRequestLine)]
pub struct RequestLine {
    pub id: Uuid,
    pub item_id: Option<Uuid>,
    pub product_id: Option<Uuid>,
    pub name: String,
    #[serde(serialize_with = "plain")]
    #[schema(value_type = String)]
    pub quantity: Decimal,
    pub unit: String,
    pub billing: Billing,
    pub note: String,
    /// The estimate per unit when asked (in the portal: only if it was shown).
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>)]
    pub price: Option<Decimal>,
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>)]
    pub price_max: Option<Decimal>,
    pub currency: Option<String>,
    /// Whether the client saw the estimate.
    pub price_shown: bool,
}

/// A quote made for a request.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = StorefrontRequestQuote)]
pub struct RequestQuote {
    pub id: Uuid,
    pub number: i64,
    pub title: String,
    pub status: quotes::Status,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = StorefrontRequest)]
pub struct Request {
    pub id: Uuid,
    /// The client.
    pub org_id: Uuid,
    pub org_name: String,
    pub number: i64,
    pub contact_id: Option<Uuid>,
    pub requester_name: String,
    pub opportunity_id: Option<Uuid>,
    /// Staff only.
    #[schema(required = false)]
    pub opportunity_number: Option<i64>,
    pub status: RequestStatus,
    pub custom_request: String,
    pub note: String,
    pub currency: String,
    /// The estimate: one-time, in `currency` (staff only).
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>, required = false)]
    pub amount: Option<Decimal>,
    /// The estimate: per month (staff only).
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>, required = false)]
    pub recurring: Option<Decimal>,
    /// None when it needed no approval.
    pub approval_status: Option<ApprovalStatus>,
    /// The client approver who decided.
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_note: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancelled_by_name: Option<String>,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    #[sqlx(skip)]
    pub lines: Vec<RequestLine>,
    /// Quotes made for it (in the portal: those sent that the viewer may see).
    #[sqlx(skip)]
    pub quotes: Vec<RequestQuote>,
    /// In the portal: the viewer may change or cancel it.
    #[sqlx(skip)]
    pub can_edit: bool,
    /// In the portal: the viewer may approve or reject it.
    #[sqlx(skip)]
    pub can_decide: bool,
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct RequestFilter {
    /// One client's.
    pub org_id: Option<Uuid>,
    pub opportunity_id: Option<Uuid>,
    pub status: Option<RequestStatus>,
    /// At most this many (default 200).
    pub limit: Option<i64>,
}

const REQUEST_SELECT: &str = "SELECT r.id, r.org_id, g.name AS org_name, r.number, r.contact_id, \
        r.requester_name, r.opportunity_id, o.number AS opportunity_number, \
        CASE WHEN r.cancelled_at IS NOT NULL THEN 'cancelled' \
             WHEN r.approval_status = 'pending' THEN 'pending_approval' \
             WHEN r.approval_status = 'rejected' THEN 'rejected' \
             WHEN o.id IS NULL THEN 'closed' \
             WHEN o.status = 'won' OR EXISTS (SELECT 1 FROM sales_quotes q \
                  WHERE q.opportunity_id = o.id AND q.status = 'accepted') THEN 'accepted' \
             WHEN o.status = 'lost' THEN 'closed' \
             WHEN EXISTS (SELECT 1 FROM sales_quotes q WHERE q.opportunity_id = o.id \
                  AND q.status <> 'draft') THEN 'quoted' \
             ELSE 'requested' END AS status, \
        r.custom_request, r.note, r.currency, r.amount, r.recurring, r.approval_status, \
        r.decided_by_name, r.decided_at, r.decision_note, r.cancelled_at, r.cancelled_by_name, \
        r.version, r.created_at, r.updated_at \
   FROM storefront_requests r \
   JOIN organizations g ON g.id = r.org_id \
   LEFT JOIN sales_opportunities o ON o.id = r.opportunity_id";

/// Who's looking from the portal.
#[derive(Debug, Clone, Copy)]
pub struct Viewer {
    pub org_id: Uuid,
    pub contact_id: Uuid,
    /// Sees the company's requests (and quotes), not only their own.
    pub all: bool,
    /// Approves the company's requests (approvers and admins).
    pub approver: bool,
}

async fn fill(conn: &mut PgConnection, r: &mut Request, viewer: Option<Viewer>) -> SalesResult<()> {
    r.lines = sqlx::query_as(
        "SELECT id, item_id, product_id, name, quantity, unit, billing, note, price, price_max, \
                currency, price_shown \
           FROM storefront_request_lines WHERE request_id = $1 ORDER BY position",
    )
    .bind(r.id)
    .fetch_all(&mut *conn)
    .await?;
    if let Some(opportunity) = r.opportunity_id {
        r.quotes = sqlx::query_as(
            "SELECT id, number, title, status FROM sales_quotes \
              WHERE opportunity_id = $1 AND ($2 OR (status <> 'draft' AND ($3 OR contact_id = $4))) \
              ORDER BY number",
        )
        .bind(opportunity)
        .bind(viewer.is_none())
        .bind(viewer.is_some_and(|v| v.all))
        .bind(viewer.map(|v| v.contact_id))
        .fetch_all(&mut *conn)
        .await?;
    }
    if let Some(v) = viewer {
        r.opportunity_number = None;
        // The estimate may include prices the client didn't see.
        r.amount = None;
        r.recurring = None;
        for l in &mut r.lines {
            if !l.price_shown {
                l.price = None;
                l.price_max = None;
            }
        }
        r.can_edit = r.status.open_to_changes();
        r.can_decide = r.status == RequestStatus::PendingApproval && v.approver;
    }
    Ok(())
}

/// Requests (staff), newest first.
pub async fn requests(
    conn: &mut PgConnection,
    filter: &RequestFilter,
) -> SalesResult<Vec<Request>> {
    let mut out: Vec<Request> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT * FROM ({REQUEST_SELECT}) x WHERE ($1::uuid IS NULL OR org_id = $1) \
            AND ($2::uuid IS NULL OR opportunity_id = $2) AND ($3::text IS NULL OR status = $3) \
          ORDER BY created_at DESC LIMIT $4"
    )))
    .bind(filter.org_id)
    .bind(filter.opportunity_id)
    .bind(filter.status)
    .bind(filter.limit.unwrap_or(200).clamp(1, 1000))
    .fetch_all(&mut *conn)
    .await?;
    for r in &mut out {
        fill(&mut *conn, r, None).await?;
    }
    Ok(out)
}

pub async fn request(conn: &mut PgConnection, id: Uuid) -> SalesResult<Request> {
    let mut r: Request = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{REQUEST_SELECT} WHERE r.id = $1"
    )))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(SalesError::NotFound)?;
    fill(&mut *conn, &mut r, None).await?;
    Ok(r)
}

pub async fn request_org(conn: &mut PgConnection, id: Uuid) -> SalesResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM storefront_requests WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

/// The viewer's requests (all the company's for approvers), newest first.
pub async fn portal_requests(conn: &mut PgConnection, who: Viewer) -> SalesResult<Vec<Request>> {
    let mut out: Vec<Request> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{REQUEST_SELECT} WHERE r.org_id = $1 AND ($2 OR r.contact_id = $3) \
          ORDER BY r.created_at DESC LIMIT 200"
    )))
    .bind(who.org_id)
    .bind(who.all)
    .bind(who.contact_id)
    .fetch_all(&mut *conn)
    .await?;
    for r in &mut out {
        fill(&mut *conn, r, Some(who)).await?;
    }
    Ok(out)
}

pub async fn portal_request(
    conn: &mut PgConnection,
    who: Viewer,
    id: Uuid,
) -> SalesResult<Request> {
    let mut r: Request = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{REQUEST_SELECT} WHERE r.id = $1 AND r.org_id = $2 AND ($3 OR r.contact_id = $4)"
    )))
    .bind(id)
    .bind(who.org_id)
    .bind(who.all)
    .bind(who.contact_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(SalesError::NotFound)?;
    fill(&mut *conn, &mut r, Some(who)).await?;
    Ok(r)
}

/// The requester, as the portal knows them.
#[derive(Debug, Clone)]
pub struct Requester {
    pub org_id: Uuid,
    pub contact_id: Uuid,
    pub name: String,
    /// They approve the company's requests, so theirs need no approval.
    pub approver: bool,
}

/// A portal account to email about a request.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Recipient {
    pub account_id: Uuid,
    pub email: String,
}

/// A request just sent, changed or decided, and whom to email about it.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub request: Request,
    /// The company's approvers, when it waits for one of them.
    pub approvers: Vec<Recipient>,
    /// The requester, when an approver decided.
    pub requester: Option<Recipient>,
}

/// The client's account manager: the first holder of that role on its
/// account team who's still active.
async fn account_manager(conn: &mut PgConnection, org_id: Uuid) -> SalesResult<Option<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT t.user_id FROM crm_account_team t \
           JOIN crm_team_roles r ON r.id = t.role_id \
           JOIN users u ON u.id = t.user_id \
          WHERE t.org_id = $1 AND lower(btrim(r.name)) = 'account manager' AND r.archived_at IS NULL \
            AND u.status = 'active' AND u.kind = 'human' \
          ORDER BY t.created_at, t.id LIMIT 1",
    )
    .bind(org_id)
    .fetch_optional(conn)
    .await?)
}

fn per_month(billing: Billing, amount: Decimal) -> Option<Decimal> {
    match billing {
        Billing::OneTime => None,
        Billing::Monthly => Some(amount),
        Billing::Quarterly => Some(amount / Decimal::from(3)),
        Billing::Annual => Some(amount / Decimal::from(12)),
    }
}

/// The first-year value of an estimate, as the pipeline counts it.
fn first_year(amount: Decimal, recurring: Decimal) -> Decimal {
    amount + recurring * Decimal::from(12)
}

fn opportunity_text(n: i64, lines: &[RequestLine], custom: &str, note: &str) -> (String, String) {
    let first = lines
        .first()
        .map_or_else(|| "custom request".into(), |l| l.name.clone());
    let more = match lines.len() {
        0 | 1 => String::new(),
        2 => " and 1 more".into(),
        n => format!(" and {} more", n - 1),
    };
    let mut name = format!("Storefront request {n}: {first}{more}");
    if name.chars().count() > 200 {
        name = name.chars().take(199).collect::<String>() + "…";
    }
    let mut description = String::new();
    for l in lines {
        let _ = write!(description, "- {} × {}", l.quantity.normalize(), l.name);
        if !l.note.is_empty() {
            let _ = write!(description, " ({})", l.note);
        }
        description.push('\n');
    }
    if !custom.is_empty() {
        let _ = writeln!(description, "\nNot listed: {custom}");
    }
    if !note.is_empty() {
        let _ = writeln!(description, "\nNote: {note}");
    }
    (name, description.chars().take(8000).collect())
}

/// A request's content, checked, with its estimate.
struct Prepared {
    lines: Vec<(Item, Decimal, String)>,
    custom: String,
    note: String,
    amount: Decimal,
    recurring: Decimal,
}

async fn prepare(
    conn: &mut PgConnection,
    s: &Settings,
    org_id: Uuid,
    input: &RequestInput,
) -> SalesResult<Prepared> {
    let custom = text("customRequest", Some(&input.custom_request), 4000)?.unwrap_or_default();
    if !custom.is_empty() && !s.allow_custom {
        return Err(SalesError::invalid(
            "customRequest",
            "only listed items can be requested",
        ));
    }
    let note = text("note", Some(&input.note), 4000)?.unwrap_or_default();
    if input.lines.is_empty() && custom.is_empty() {
        return Err(SalesError::invalid(
            "lines",
            "choose something, or describe what you need",
        ));
    }
    if input.lines.len() > 100 {
        return Err(SalesError::invalid("lines", "at most 100 at once"));
    }
    let visible = visible_items(&mut *conn, org_id).await?;
    let mut lines = Vec::with_capacity(input.lines.len());
    for (n, l) in input.lines.iter().enumerate() {
        let field = |f: &str| format!("lines/{n}/{f}");
        let item = visible
            .iter()
            .find(|i| i.id == l.item_id)
            .ok_or_else(|| SalesError::invalid(&field("itemId"), "not in the storefront"))?;
        if l.quantity <= Decimal::ZERO || l.quantity > Decimal::from(100_000) {
            return Err(SalesError::invalid(&field("quantity"), "1 to 100000"));
        }
        let line_note = text(&field("note"), Some(&l.note), 1000)?.unwrap_or_default();
        lines.push((item.clone(), l.quantity, line_note));
    }

    // The estimate, in the storefront's currency.
    let (mut amount, mut recurring) = (Decimal::ZERO, Decimal::ZERO);
    for (i, qty, _) in &lines {
        let Some(price) = i.display.price else {
            continue;
        };
        if i.display.currency != s.currency {
            continue;
        }
        let total = price * qty;
        match per_month(i.display.billing, total) {
            None => amount += total,
            Some(m) => recurring += m,
        }
    }
    Ok(Prepared {
        lines,
        custom,
        note,
        amount: amount.round_dp(4),
        recurring: recurring.round_dp(4),
    })
}

/// Replaces the request's lines with `lines`, as the items are now.
async fn put_lines(
    conn: &mut PgConnection,
    id: Uuid,
    org_id: Uuid,
    lines: &[(Item, Decimal, String)],
) -> SalesResult<()> {
    sqlx::query("DELETE FROM storefront_request_lines WHERE request_id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    for (position, (i, qty, line_note)) in lines.iter().enumerate() {
        sqlx::query(
            "INSERT INTO storefront_request_lines (id, request_id, org_id, position, item_id, product_id, \
                name, quantity, unit, billing, note, price, price_max, currency, price_shown) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
        )
        .bind(huxley_core::new_id())
        .bind(id)
        .bind(org_id)
        .bind(i32::try_from(position).unwrap_or(i32::MAX))
        .bind(i.id)
        .bind(i.product.as_ref().map(|p| p.id))
        .bind(i.display.name.chars().take(300).collect::<String>())
        .bind(qty)
        .bind(&i.display.unit)
        .bind(i.display.billing)
        .bind(line_note)
        .bind(i.display.price)
        .bind(i.display.price_max)
        .bind(&i.display.currency)
        .bind(i.display.price_shown)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// The company's active approvers (approvers and admins), but `except`.
async fn approvers(
    conn: &mut PgConnection,
    org_id: Uuid,
    except: Uuid,
) -> SalesResult<Vec<Recipient>> {
    Ok(sqlx::query_as(
        "SELECT id AS account_id, email FROM portal_accounts \
          WHERE org_id = $1 AND status = 'active' AND role IN ('client_approver', 'client_admin') \
            AND contact_id <> $2 ORDER BY created_at",
    )
    .bind(org_id)
    .bind(except)
    .fetch_all(conn)
    .await?)
}

/// The requester's portal account, to tell them of a decision.
async fn requester_account(
    conn: &mut PgConnection,
    org_id: Uuid,
    contact_id: Option<Uuid>,
) -> SalesResult<Option<Recipient>> {
    let Some(contact) = contact_id else {
        return Ok(None);
    };
    Ok(sqlx::query_as(
        "SELECT id AS account_id, email FROM portal_accounts \
          WHERE org_id = $1 AND contact_id = $2 AND status = 'active' LIMIT 1",
    )
    .bind(org_id)
    .bind(contact)
    .fetch_optional(conn)
    .await?)
}

fn notify_err(e: huxley_notify::NotifyError) -> SalesError {
    match e {
        huxley_notify::NotifyError::Db(e) => SalesError::Sqlx(e),
        other => SalesError::Conflict(other.to_string()),
    }
}

/// Tells the opportunity's owner and the storefront's team.
async fn tell_staff(
    conn: &mut PgConnection,
    owner: Option<Uuid>,
    team: Option<Uuid>,
    title: &str,
    body: &str,
    link: &str,
) -> SalesResult<()> {
    let mut to: Vec<Uuid> = owner.into_iter().collect();
    if let Some(team) = team {
        let members: Vec<Uuid> = sqlx::query_scalar(
            "SELECT user_id FROM team_members WHERE team_id = $1 AND user_id IS DISTINCT FROM $2",
        )
        .bind(team)
        .bind(owner)
        .fetch_all(&mut *conn)
        .await?;
        to.extend(members);
    }
    for user_id in to {
        huxley_notify::notify(
            &mut *conn,
            Notice {
                user_id,
                kind: kinds::STOREFRONT_REQUEST,
                title,
                body,
                link: Some(link),
            },
        )
        .await
        .map_err(notify_err)?;
    }
    Ok(())
}

/// The client asks for what's in `input`. The request is kept and, unless
/// it waits for a client approver (see [`Settings::approval`]), opens an
/// opportunity for it.
pub async fn submit(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    who: &Requester,
    input: &RequestInput,
) -> SalesResult<Outcome> {
    let s = settings(&mut *conn).await?;
    let p = prepare(&mut *conn, &s, who.org_id, input).await?;
    let id = huxley_core::new_id();
    let number: i64 = sqlx::query_scalar(
        "INSERT INTO storefront_requests (id, org_id, contact_id, requester_name, custom_request, note, \
            currency, amount, recurring) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING number",
    )
    .bind(id)
    .bind(who.org_id)
    .bind(who.contact_id)
    .bind(who.name.chars().take(200).collect::<String>())
    .bind(&p.custom)
    .bind(&p.note)
    .bind(&s.currency)
    .bind(p.amount)
    .bind(p.recurring)
    .fetch_one(&mut *conn)
    .await?;
    put_lines(&mut *conn, id, who.org_id, &p.lines).await?;

    // Approval first? Only for client users, over the threshold, and only
    // when someone at the company can approve.
    let wants_approval = s.approval
        && !who.approver
        && s.approval_threshold
            .is_none_or(|t| first_year(p.amount, p.recurring) >= t);
    let approvers = if wants_approval {
        approvers(&mut *conn, who.org_id, who.contact_id).await?
    } else {
        Vec::new()
    };
    let pending = !approvers.is_empty();
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("storefront.requested")
            .org(who.org_id)
            .target("storefront_request", id)
            .details(json!({
                "number": number, "requester": who.name, "contactId": who.contact_id,
                "lines": p.lines.len(), "approval": pending.then_some("pending"),
            })),
    )
    .await?;
    if pending {
        sqlx::query("UPDATE storefront_requests SET approval_status = 'pending' WHERE id = $1")
            .bind(id)
            .execute(&mut *conn)
            .await?;
        let r = request(&mut *conn, id).await?;
        emit_request(
            &mut *conn,
            "sales.storefront.approval_requested",
            &r,
            json!({}),
        )
        .await?;
        return Ok(Outcome {
            request: r,
            approvers,
            requester: None,
        });
    }
    let r = to_sales(&mut *conn, ctx, id).await?;
    Ok(Outcome {
        request: r,
        approvers: Vec::new(),
        requester: None,
    })
}

async fn emit_request(
    conn: &mut PgConnection,
    event_type: &'static str,
    r: &Request,
    extra: serde_json::Value,
) -> SalesResult<()> {
    let mut payload = json!({
        "requestId": r.id,
        "number": r.number,
        "orgId": r.org_id,
        "orgName": r.org_name,
        "contactId": r.contact_id,
        "requesterName": r.requester_name,
        "opportunityId": r.opportunity_id,
        "status": r.status,
        "customRequest": r.custom_request,
        "note": r.note,
        "currency": r.currency,
        "amount": r.amount.unwrap_or_default().normalize().to_string(),
        "recurring": r.recurring.unwrap_or_default().normalize().to_string(),
        "lines": r.lines.iter().map(|l| json!({
            "itemId": l.item_id, "productId": l.product_id, "name": l.name,
            "quantity": l.quantity.normalize().to_string(), "note": l.note,
        })).collect::<Vec<_>>(),
    });
    if let (Some(map), serde_json::Value::Object(more)) = (payload.as_object_mut(), extra) {
        map.extend(more);
    }
    outbox::emit(
        conn,
        DomainEvent {
            event_type,
            org_id: Some(r.org_id),
            subject_type: "storefront_request",
            subject_id: r.id,
            payload,
        },
    )
    .await?;
    Ok(())
}

/// Hands a request to sales: opens its opportunity, raises
/// `sales.storefront.requested` and tells the owner and the team.
async fn to_sales(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> SalesResult<Request> {
    let s = settings(&mut *conn).await?;
    let r = request(&mut *conn, id).await?;
    // The opportunity: the requester as contact when they're the client's.
    let contact_here = match r.contact_id {
        Some(c) => sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM crm_contact_companies WHERE contact_id = $1 AND org_id = $2)",
        )
        .bind(c)
        .bind(r.org_id)
        .fetch_one(&mut *conn)
        .await?,
        None => false,
    };
    let owner = match account_manager(&mut *conn, r.org_id).await? {
        Some(u) => Some(u),
        None => s.default_owner_id,
    };
    let (name, description) = opportunity_text(r.number, &r.lines, &r.custom_request, &r.note);
    let opportunity = opportunities::create(
        &mut *conn,
        ctx,
        r.org_id,
        &OpportunityInput {
            name,
            description,
            stage_id: None,
            amount: r.amount.unwrap_or_default(),
            recurring: r.recurring.unwrap_or_default(),
            currency: r.currency.clone(),
            probability: None,
            close_date: None,
            forecast: opportunities::Forecast::Pipeline,
            owner_id: owner,
            contact_id: r.contact_id.filter(|_| contact_here),
            source: Some(SOURCE.into()),
            // Storefront requests aren't attributed to a campaign.
            campaign_id: None,
            version: None,
        },
        None,
    )
    .await?;
    sqlx::query("UPDATE storefront_requests SET opportunity_id = $2 WHERE id = $1")
        .bind(id)
        .bind(opportunity.id)
        .execute(&mut *conn)
        .await?;
    let r = request(&mut *conn, id).await?;
    emit_request(
        &mut *conn,
        "sales.storefront.requested",
        &r,
        json!({ "ownerId": owner }),
    )
    .await?;
    let title = format!("{} asked for a quote", r.org_name);
    let body = format!(
        "{} sent storefront request {}: {}",
        r.requester_name, r.number, opportunity.name
    );
    let link = format!("/sales/opportunities/{}", opportunity.id);
    tell_staff(&mut *conn, owner, s.notify_team_id, &title, &body, &link).await?;
    Ok(r)
}

type DecideRow = (
    Uuid,
    Option<ApprovalStatus>,
    Option<OffsetDateTime>,
    Option<Uuid>,
);

/// A client approver approves or rejects a request waiting for them.
/// Approved, it goes to sales.
pub async fn decide(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    who: &Requester,
    id: Uuid,
    approve: bool,
    note: &str,
) -> SalesResult<Outcome> {
    let note = text("note", Some(note), 2000)?.unwrap_or_default();
    let row: Option<DecideRow> = sqlx::query_as(
        "SELECT org_id, approval_status, cancelled_at, contact_id FROM storefront_requests \
              WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (org_id, status, cancelled, contact) = row.ok_or(SalesError::NotFound)?;
    if org_id != who.org_id || !who.approver {
        return Err(SalesError::NotFound);
    }
    if status != Some(ApprovalStatus::Pending) || cancelled.is_some() {
        return Err(SalesError::Conflict(
            "It's no longer waiting for approval.".into(),
        ));
    }
    sqlx::query(
        "UPDATE storefront_requests SET approval_status = $2, decided_by_contact_id = $3, \
            decided_by_name = $4, decided_at = now(), decision_note = $5, version = version + 1, \
            updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(if approve {
        ApprovalStatus::Approved
    } else {
        ApprovalStatus::Rejected
    })
    .bind(who.contact_id)
    .bind(who.name.chars().take(200).collect::<String>())
    .bind(&note)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(if approve {
            "storefront.request_approved"
        } else {
            "storefront.request_rejected"
        })
        .org(org_id)
        .target("storefront_request", id)
        .details(json!({ "by": who.name, "contactId": who.contact_id, "note": note })),
    )
    .await?;
    let decided = request(&mut *conn, id).await?;
    emit_request(
        &mut *conn,
        "sales.storefront.approval_decided",
        &decided,
        json!({
            "decision": if approve { "approved" } else { "rejected" },
            "decidedByContactId": who.contact_id,
            "decidedByName": who.name,
            "decisionNote": note,
        }),
    )
    .await?;
    let r = if approve {
        to_sales(&mut *conn, ctx, id).await?
    } else {
        decided
    };
    let requester = requester_account(&mut *conn, org_id, contact)
        .await?
        .filter(|_| contact != Some(who.contact_id));
    Ok(Outcome {
        request: r,
        approvers: Vec::new(),
        requester,
    })
}

/// The request as the viewer may change it: theirs (or the company's, for
/// those who see them all), and not quoted yet.
async fn changeable(conn: &mut PgConnection, who: Viewer, id: Uuid) -> SalesResult<Request> {
    let r = portal_request(&mut *conn, who, id).await?;
    if !r.status.open_to_changes() {
        return Err(SalesError::Conflict(match r.status {
            RequestStatus::Cancelled => "It was cancelled.".into(),
            RequestStatus::Rejected => "It was rejected.".into(),
            _ => "It's been quoted, so changes go through the quote.".into(),
        }));
    }
    Ok(r)
}

/// The client changes a request before it's quoted. Its opportunity, if
/// it has one, takes the new estimate and lines, and its owner is told.
pub async fn edit(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    who: Viewer,
    by: &str,
    id: Uuid,
    input: &RequestInput,
) -> SalesResult<Request> {
    let before = changeable(&mut *conn, who, id).await?;
    let version = input
        .version
        .ok_or_else(|| SalesError::invalid("version", "send the version you read"))?;
    let s = settings(&mut *conn).await?;
    let p = prepare(&mut *conn, &s, before.org_id, input).await?;
    let done = sqlx::query(
        "UPDATE storefront_requests SET custom_request = $3, note = $4, amount = $5, recurring = $6, \
            version = version + 1, updated_at = now() WHERE id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .bind(&p.custom)
    .bind(&p.note)
    .bind(p.amount)
    .bind(p.recurring)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(SalesError::VersionConflict);
    }
    put_lines(&mut *conn, id, before.org_id, &p.lines).await?;
    let r = request(&mut *conn, id).await?;
    if let Some(o) = r.opportunity_id {
        let current = opportunities::get(&mut *conn, o).await?;
        if current.status == opportunities::Status::Open && current.currency == r.currency {
            let (name, description) =
                opportunity_text(r.number, &r.lines, &r.custom_request, &r.note);
            opportunities::update(
                &mut *conn,
                ctx,
                o,
                &OpportunityInput {
                    name,
                    description,
                    stage_id: None,
                    amount: p.amount,
                    recurring: p.recurring,
                    currency: current.currency.clone(),
                    probability: current.probability_override,
                    close_date: current.close_date,
                    forecast: current.forecast,
                    owner_id: current.owner_id,
                    contact_id: current.contact_id,
                    source: current.source.clone(),
                    campaign_id: current.campaign_id,
                    version: Some(current.version),
                },
            )
            .await?;
        }
        let title = format!("{} changed a storefront request", r.org_name);
        let body = format!("{by} changed storefront request {}.", r.number);
        let link = format!("/sales/opportunities/{o}");
        tell_staff(&mut *conn, current.owner_id, None, &title, &body, &link).await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("storefront.request_changed")
            .org(r.org_id)
            .target("storefront_request", id)
            .details(json!({
                "by": by, "lines": r.lines.len(),
                "before": { "lines": before.lines.len(), "customRequest": before.custom_request },
            })),
    )
    .await?;
    emit_request(
        &mut *conn,
        "sales.storefront.request_changed",
        &r,
        json!({ "changedBy": by }),
    )
    .await?;
    portal_request(conn, who, id).await
}

/// The client cancels a request before it's quoted. An open opportunity
/// for it is closed as lost (in the first lost stage), and its owner told.
pub async fn cancel(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    who: Viewer,
    by: &str,
    id: Uuid,
) -> SalesResult<Request> {
    let r = changeable(&mut *conn, who, id).await?;
    sqlx::query(
        "UPDATE storefront_requests SET cancelled_at = now(), cancelled_by_name = $2, \
            approval_status = CASE WHEN approval_status = 'pending' THEN NULL ELSE approval_status END, \
            version = version + 1, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(by.chars().take(200).collect::<String>())
    .execute(&mut *conn)
    .await?;
    if let Some(o) = r.opportunity_id {
        let current = opportunities::get(&mut *conn, o).await?;
        if current.status == opportunities::Status::Open {
            let lost = crate::stages::list(&mut *conn)
                .await?
                .into_iter()
                .find(|s| s.kind == crate::stages::StageKind::Lost);
            if let Some(stage) = lost {
                opportunities::move_to(
                    &mut *conn,
                    ctx,
                    o,
                    &opportunities::MoveInput {
                        stage_id: stage.id,
                        reason_id: None,
                        reason_note: Some(format!("Cancelled in the portal by {by}.")),
                        version: current.version,
                    },
                )
                .await?;
            }
        }
        let title = format!("{} cancelled a storefront request", r.org_name);
        let body = format!("{by} cancelled storefront request {}.", r.number);
        let link = format!("/sales/opportunities/{o}");
        tell_staff(&mut *conn, current.owner_id, None, &title, &body, &link).await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("storefront.request_cancelled")
            .org(r.org_id)
            .target("storefront_request", id)
            .details(json!({ "by": by, "number": r.number })),
    )
    .await?;
    let after = request(&mut *conn, id).await?;
    emit_request(
        &mut *conn,
        "sales.storefront.request_cancelled",
        &after,
        json!({ "cancelledBy": by }),
    )
    .await?;
    portal_request(conn, who, id).await
}

/// Drafts a quote for a request: its lines (products at their catalog
/// price, the rest at the estimate) and anything not listed, for the
/// request's opportunity and requester.
pub async fn draft_quote(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> SalesResult<Quote> {
    let r = request(&mut *conn, id).await?;
    if matches!(
        r.status,
        RequestStatus::PendingApproval | RequestStatus::Rejected | RequestStatus::Cancelled
    ) {
        return Err(SalesError::Conflict(
            "It hasn't reached sales: it's waiting for approval, rejected or cancelled.".into(),
        ));
    }
    let mut lines: Vec<LineInput> = r
        .lines
        .iter()
        .map(|l| LineInput {
            id: None,
            kind: quotes::LineKind::Item,
            product_id: l.product_id,
            sku: None,
            name: Some(l.name.clone()),
            description: (!l.note.is_empty()).then(|| l.note.clone()),
            billing: Some(l.billing),
            quantity: Some(l.quantity),
            unit: Some(l.unit.clone()),
            unit_cost: None,
            // Products take the catalog's price; the rest the estimate.
            unit_price: if l.product_id.is_some() {
                None
            } else {
                l.price.or(Some(Decimal::ZERO))
            },
            discount_pct: Decimal::ZERO,
            taxable: None,
            optional: false,
            selected: None,
        })
        .collect();
    if !r.custom_request.is_empty() {
        lines.push(LineInput {
            id: None,
            kind: quotes::LineKind::Item,
            product_id: None,
            sku: None,
            name: Some("Requested item".into()),
            description: Some(r.custom_request.clone()),
            billing: None,
            quantity: Some(Decimal::ONE),
            unit: None,
            unit_cost: None,
            unit_price: Some(Decimal::ZERO),
            discount_pct: Decimal::ZERO,
            taxable: None,
            optional: false,
            selected: None,
        });
    }
    let contact = match r.contact_id {
        Some(c) => {
            let here: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM crm_contact_companies WHERE contact_id = $1 AND org_id = $2)",
            )
            .bind(c)
            .bind(r.org_id)
            .fetch_one(&mut *conn)
            .await?;
            here.then_some(c)
        }
        None => None,
    };
    let owner: Option<Uuid> = match r.opportunity_id {
        Some(o) => sqlx::query_scalar("SELECT owner_id FROM sales_opportunities WHERE id = $1")
            .bind(o)
            .fetch_optional(&mut *conn)
            .await?
            .flatten(),
        None => None,
    };
    quotes::create(
        conn,
        ctx,
        r.org_id,
        &QuoteInput {
            title: format!("Storefront request {}", r.number),
            opportunity_id: r.opportunity_id,
            currency: r.currency.clone(),
            valid_until: None,
            contact_id: contact,
            owner_id: owner.or_else(|| ctx.actor.id()),
            intro: String::new(),
            terms: String::new(),
            lines,
            scope_version_id: None,
            version: None,
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_sniffed() {
        assert_eq!(
            image_type("image/png", b"\x89PNG\r\n\x1a\nrest"),
            Some("image/png")
        );
        assert_eq!(image_type("", b"\xff\xd8\xffjpeg"), Some("image/jpeg"));
        // Claimed one thing, is another.
        assert_eq!(image_type("image/png", b"\xff\xd8\xffjpeg"), None);
        assert_eq!(image_type("image/svg+xml", b"<svg/>"), None);
        assert_eq!(
            image_type("image/webp", b"RIFF\0\0\0\0WEBPVP8 "),
            Some("image/webp")
        );
    }

    #[test]
    fn recurring_is_per_month() {
        assert_eq!(per_month(Billing::OneTime, Decimal::from(10)), None);
        assert_eq!(
            per_month(Billing::Annual, Decimal::from(120)),
            Some(Decimal::from(10))
        );
    }
}
