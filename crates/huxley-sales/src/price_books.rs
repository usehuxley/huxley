//! Price books (ADR-147 addendum, sc-327): client-specific prices that
//! quotes and the storefront both use.
//!
//! - A **price book** is a named list of product prices, plus an optional
//!   **discount** off the list price of every product it doesn't list.
//! - A client uses at most one book; a sub-organization without its own
//!   uses the nearest one above it. Inactive books are ignored.
//! - A product's price for a client ([`Pricing::price`]): the book's own
//!   price, else the list price less the book's discount, else the list
//!   price. Bundles without a price of their own add up their components'
//!   list prices first, as everywhere else.
//! - Instance-wide, kept with `sales:configure`, like stages.

use std::collections::HashMap;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{SalesError, SalesResult, plain, required, text};

/// A product's price in a book.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = PriceBookPrice)]
pub struct BookPrice {
    pub product_id: Uuid,
    /// Out only.
    #[serde(default, skip_deserializing)]
    #[schema(read_only)]
    pub sku: String,
    /// Out only.
    #[serde(default, skip_deserializing)]
    #[schema(read_only)]
    pub name: String,
    /// The product's list price (out only; none for a bundle priced by its components).
    #[serde(default, skip_deserializing, serialize_with = "crate::plain_opt")]
    #[schema(value_type = Option<String>, read_only)]
    pub list_price: Option<Decimal>,
    /// Out only.
    #[serde(default, skip_deserializing)]
    #[schema(read_only)]
    pub currency: String,
    #[serde(serialize_with = "plain", deserialize_with = "crate::money")]
    #[schema(value_type = String)]
    pub price: Decimal,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PriceBookClient {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PriceBook {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    /// Off the list price of products it doesn't list (0 to 100).
    #[serde(serialize_with = "plain")]
    #[schema(value_type = String)]
    pub discount_pct: Decimal,
    pub active: bool,
    /// How many products it prices.
    pub product_count: i64,
    #[sqlx(skip)]
    pub prices: Vec<BookPrice>,
    /// The clients using it.
    #[sqlx(skip)]
    pub clients: Vec<PriceBookClient>,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PriceBookInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, deserialize_with = "crate::money")]
    #[schema(value_type = String)]
    pub discount_pct: Decimal,
    #[serde(default = "yes")]
    pub active: bool,
    /// Its prices: replaces them all.
    #[serde(default)]
    pub prices: Vec<BookPrice>,
    /// The clients that use it: replaces them all. A client using another
    /// book moves to this one.
    #[serde(default)]
    pub client_ids: Vec<Uuid>,
    /// The version you read (updates only).
    #[serde(default)]
    pub version: Option<i32>,
}

fn yes() -> bool {
    true
}

const SELECT: &str = "SELECT b.id, b.name, b.description, b.discount_pct, b.active, \
        (SELECT count(*) FROM sales_price_book_prices p WHERE p.book_id = b.id) AS product_count, \
        b.version, b.created_at, b.updated_at FROM sales_price_books b";

/// Every book, by name (without prices and clients).
pub async fn list(conn: &mut PgConnection) -> SalesResult<Vec<PriceBook>> {
    let mut out: Vec<PriceBook> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY lower(b.name)"
    )))
    .fetch_all(&mut *conn)
    .await?;
    for b in &mut out {
        b.clients = clients(&mut *conn, b.id).await?;
    }
    Ok(out)
}

async fn clients(conn: &mut PgConnection, id: Uuid) -> SalesResult<Vec<PriceBookClient>> {
    Ok(sqlx::query_as(
        "SELECT o.id, o.name FROM sales_price_book_clients c JOIN organizations o ON o.id = c.org_id \
          WHERE c.book_id = $1 ORDER BY lower(o.name)",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// A book with its prices and clients.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> SalesResult<PriceBook> {
    let mut b: PriceBook = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE b.id = $1")))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(SalesError::NotFound)?;
    b.prices = sqlx::query_as(
        "SELECT bp.product_id, p.sku, p.name, p.price AS list_price, p.currency, bp.price \
           FROM sales_price_book_prices bp JOIN catalog_products p ON p.id = bp.product_id \
          WHERE bp.book_id = $1 ORDER BY lower(p.name), p.sku",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    b.clients = clients(&mut *conn, id).await?;
    Ok(b)
}

fn taken(name: &str) -> impl FnOnce(sqlx::Error) -> SalesError + '_ {
    move |e| match huxley_db::violated_constraint(&e) {
        Some("sales_price_books_name") => {
            SalesError::invalid("name", format!("{name} is already a price book"))
        }
        _ => e.into(),
    }
}

async fn check(conn: &mut PgConnection, input: &PriceBookInput) -> SalesResult<(String, String)> {
    let name = required("name", &input.name, 100)?;
    let description = text("description", Some(&input.description), 2000)?.unwrap_or_default();
    if !(Decimal::ZERO..=Decimal::ONE_HUNDRED).contains(&input.discount_pct) {
        return Err(SalesError::invalid("discountPct", "0 to 100"));
    }
    if input.prices.len() > 5000 {
        return Err(SalesError::invalid("prices", "at most 5000 products"));
    }
    let mut seen = std::collections::HashSet::new();
    for (i, p) in input.prices.iter().enumerate() {
        if p.price < Decimal::ZERO {
            return Err(SalesError::invalid(
                &format!("prices/{i}/price"),
                "can't be negative",
            ));
        }
        if !seen.insert(p.product_id) {
            return Err(SalesError::invalid(
                &format!("prices/{i}/productId"),
                "listed twice",
            ));
        }
    }
    let ids: Vec<Uuid> = input.prices.iter().map(|p| p.product_id).collect();
    let found: i64 = sqlx::query_scalar("SELECT count(*) FROM catalog_products WHERE id = ANY($1)")
        .bind(&ids)
        .fetch_one(&mut *conn)
        .await?;
    if usize::try_from(found).unwrap_or(0) != ids.len() {
        return Err(SalesError::invalid(
            "prices",
            "not all of them are products",
        ));
    }
    let unique: std::collections::HashSet<_> = input.client_ids.iter().collect();
    let clients: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM organizations WHERE id = ANY($1) AND kind = 'client'",
    )
    .bind(&input.client_ids)
    .fetch_one(&mut *conn)
    .await?;
    if usize::try_from(clients).unwrap_or(0) != unique.len() {
        return Err(SalesError::invalid(
            "clientIds",
            "not all of them are clients",
        ));
    }
    Ok((name, description))
}

async fn set_children(
    conn: &mut PgConnection,
    id: Uuid,
    input: &PriceBookInput,
) -> SalesResult<()> {
    sqlx::query("DELETE FROM sales_price_book_prices WHERE book_id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    let (products, prices): (Vec<Uuid>, Vec<Decimal>) =
        input.prices.iter().map(|p| (p.product_id, p.price)).unzip();
    sqlx::query(
        "INSERT INTO sales_price_book_prices (book_id, product_id, price) \
         SELECT $1, p, x FROM unnest($2::uuid[], $3::numeric[]) AS t (p, x)",
    )
    .bind(id)
    .bind(&products)
    .bind(&prices)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "DELETE FROM sales_price_book_clients WHERE book_id = $1 AND NOT (org_id = ANY($2))",
    )
    .bind(id)
    .bind(&input.client_ids)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO sales_price_book_clients (org_id, book_id) \
         SELECT DISTINCT o, $1 FROM unnest($2::uuid[]) AS o \
         ON CONFLICT (org_id) DO UPDATE SET book_id = EXCLUDED.book_id",
    )
    .bind(id)
    .bind(&input.client_ids)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &PriceBookInput,
) -> SalesResult<PriceBook> {
    let (name, description) = check(&mut *conn, input).await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO sales_price_books (id, name, description, discount_pct, active, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(&name)
    .bind(&description)
    .bind(input.discount_pct)
    .bind(input.active)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await
    .map_err(taken(&name))?;
    set_children(&mut *conn, id, input).await?;
    let b = get(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("price_book.created")
            .target("price_book", id)
            .details(details(&b)),
    )
    .await?;
    Ok(b)
}

fn details(b: &PriceBook) -> serde_json::Value {
    json!({
        "name": b.name, "discountPct": b.discount_pct.normalize().to_string(), "active": b.active,
        "products": b.prices.len(), "clientIds": b.clients.iter().map(|c| c.id).collect::<Vec<_>>(),
    })
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &PriceBookInput,
) -> SalesResult<PriceBook> {
    let before = get(&mut *conn, id).await?;
    let (name, description) = check(&mut *conn, input).await?;
    let done = sqlx::query(
        "UPDATE sales_price_books SET name = $2, description = $3, discount_pct = $4, active = $5, \
            version = version + 1, updated_at = now() \
          WHERE id = $1 AND ($6::int IS NULL OR version = $6)",
    )
    .bind(id)
    .bind(&name)
    .bind(&description)
    .bind(input.discount_pct)
    .bind(input.active)
    .bind(input.version)
    .execute(&mut *conn)
    .await
    .map_err(taken(&name))?;
    if done.rows_affected() == 0 {
        return Err(SalesError::VersionConflict);
    }
    set_children(&mut *conn, id, input).await?;
    let b = get(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("price_book.updated")
            .target("price_book", id)
            .details(json!({ "before": details(&before), "after": details(&b) })),
    )
    .await?;
    Ok(b)
}

/// Deletes a book; its clients go back to list prices. Quotes keep the
/// prices they were given.
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> SalesResult<()> {
    let b = get(&mut *conn, id).await?;
    sqlx::query("DELETE FROM sales_price_books WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("price_book.deleted")
            .target("price_book", id)
            .details(json!({ "name": b.name })),
    )
    .await?;
    Ok(())
}

/// How a client is priced: the book it uses, if any.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = ClientPricing)]
pub struct Pricing {
    /// The book (none: list prices).
    pub book: Option<PriceBookClient>,
    /// Off the list price of products the book doesn't list.
    #[serde(serialize_with = "plain")]
    #[schema(value_type = String)]
    pub discount_pct: Decimal,
    /// The book's own prices, by product.
    #[serde(serialize_with = "price_map")]
    #[schema(value_type = HashMap<String, String>)]
    pub prices: HashMap<Uuid, Decimal>,
}

fn price_map<S: serde::Serializer>(m: &HashMap<Uuid, Decimal>, s: S) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap as _;
    let mut out = s.serialize_map(Some(m.len()))?;
    for (k, v) in m {
        out.serialize_entry(k, &v.normalize().to_string())?;
    }
    out.end()
}

impl Pricing {
    /// The client's price for `product`, whose list price is `list`.
    pub fn price(&self, product: Uuid, list: Option<Decimal>) -> Option<Decimal> {
        if let Some(p) = self.prices.get(&product) {
            return Some(*p);
        }
        list.map(|l| self.discounted(l))
    }

    /// `list` less the book's discount (cents kept to four places).
    pub fn discounted(&self, list: Decimal) -> Decimal {
        if self.discount_pct.is_zero() {
            return list;
        }
        (list * (Decimal::ONE_HUNDRED - self.discount_pct) / Decimal::ONE_HUNDRED).round_dp(4)
    }

    /// Whether the book prices `product` itself.
    pub fn lists(&self, product: Uuid) -> bool {
        self.prices.contains_key(&product)
    }
}

/// How `org_id` is priced: its own book, else the nearest one above it.
pub async fn for_client(conn: &mut PgConnection, org_id: Uuid) -> SalesResult<Pricing> {
    let book: Option<(Uuid, String, Decimal)> = sqlx::query_as(
        "SELECT b.id, b.name, b.discount_pct FROM sales_price_book_clients c \
           JOIN sales_price_books b ON b.id = c.book_id AND b.active \
           JOIN organizations o ON o.id = c.org_id \
          WHERE o.path @> (SELECT path FROM organizations WHERE id = $1) \
          ORDER BY nlevel(o.path) DESC LIMIT 1",
    )
    .bind(org_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((id, name, discount_pct)) = book else {
        return Ok(Pricing::default());
    };
    let prices: Vec<(Uuid, Decimal)> =
        sqlx::query_as("SELECT product_id, price FROM sales_price_book_prices WHERE book_id = $1")
            .bind(id)
            .fetch_all(&mut *conn)
            .await?;
    Ok(Pricing {
        book: Some(PriceBookClient { id, name }),
        discount_pct,
        prices: prices.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn book_prices_then_discount_then_list() {
        let listed = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);
        let none = Pricing::default();
        assert_eq!(
            none.price(other, Some(Decimal::from(100))),
            Some(Decimal::from(100))
        );
        let p = Pricing {
            book: None,
            discount_pct: Decimal::from(10),
            prices: [(listed, Decimal::from(42))].into_iter().collect(),
        };
        assert_eq!(
            p.price(listed, Some(Decimal::from(100))),
            Some(Decimal::from(42))
        );
        assert_eq!(
            p.price(other, Some(Decimal::from(100))),
            Some(Decimal::from(90))
        );
        assert_eq!(p.price(other, None), None);
        assert_eq!(p.price(listed, None), Some(Decimal::from(42)));
    }
}
