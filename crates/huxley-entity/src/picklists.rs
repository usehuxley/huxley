//! Picklists: short, instance-wide lists of choices a setting keeps (lead
//! and opportunity sources, risk categories), offered as dropdowns where the
//! value is set.
//!
//! - One table holds every list's entries, keyed by the list ([`LISTS`]).
//!   Records keep the chosen name as text, so values set before the list
//!   existed, or through the API or a workflow, stay as they are.
//! - Renaming an entry renames it on the records that use it ([`List::columns`]);
//!   removing one leaves those records' values alone.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::tags::db_err;
use crate::{EntityError, EntityResult};

/// A list: its key in URLs and the table, and where its values are used.
#[derive(Debug, Clone, Copy)]
pub struct List {
    pub key: &'static str,
    pub label: &'static str,
    /// The module it belongs to; the list is there only while it's on.
    pub module: &'static str,
    /// The longest name the records' columns take.
    pub max_len: usize,
    /// `(table, column)` pairs holding a chosen name, renamed with it.
    pub columns: &'static [(&'static str, &'static str)],
}

pub const SALES_SOURCES: &str = "sales-sources";
pub const RISK_CATEGORIES: &str = "risk-categories";

/// Every list.
pub const LISTS: &[List] = &[
    List {
        key: SALES_SOURCES,
        label: "Lead and Opportunity Sources",
        module: "sales",
        max_len: 60,
        columns: &[("sales_leads", "source"), ("sales_opportunities", "source")],
    },
    List {
        key: RISK_CATEGORIES,
        label: "Risk Categories",
        module: "grc",
        max_len: 100,
        columns: &[("grc_risks", "category")],
    },
];

/// The list with this key.
pub fn list(key: &str) -> EntityResult<&'static List> {
    LISTS
        .iter()
        .find(|l| l.key == key)
        .ok_or(EntityError::NotFound)
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PicklistEntry {
    pub id: Uuid,
    pub name: String,
    pub position: i32,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PicklistEntryInput {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PicklistOrder {
    /// Every entry's id, in the new order.
    pub ids: Vec<Uuid>,
}

fn check(list: &List, name: &str) -> EntityResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > list.max_len || name.chars().any(char::is_control)
    {
        return Err(EntityError::invalid(
            "name",
            format!("Enter a name of 1 to {} characters.", list.max_len),
        ));
    }
    Ok(name.to_owned())
}

fn taken(name: &str) -> impl Fn(sqlx::Error) -> EntityError + '_ {
    move |e| match huxley_db::violated_constraint(&e) {
        Some("picklist_entries_name") => {
            EntityError::invalid("name", format!("{name} is already on the list."))
        }
        _ => e.into(),
    }
}

/// A list's entries, in order.
pub async fn entries(conn: &mut PgConnection, list: &List) -> EntityResult<Vec<PicklistEntry>> {
    Ok(sqlx::query_as(
        "SELECT id, name, position FROM picklist_entries WHERE list = $1 ORDER BY position, lower(name)",
    )
    .bind(list.key)
    .fetch_all(conn)
    .await?)
}

/// Adds an entry at the end.
pub async fn add(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    list: &List,
    input: &PicklistEntryInput,
) -> EntityResult<PicklistEntry> {
    let name = check(list, &input.name)?;
    let id = huxley_core::new_id();
    let position: i32 = sqlx::query_scalar(
        "INSERT INTO picklist_entries (id, list, name, position) \
         VALUES ($1, $2, $3, (SELECT coalesce(max(position), 0) + 1 FROM picklist_entries WHERE list = $2)) \
         RETURNING position",
    )
    .bind(id)
    .bind(list.key)
    .bind(&name)
    .fetch_one(&mut *conn)
    .await
    .map_err(taken(&name))?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("picklist_entry.created")
            .target("picklist_entry", id)
            .details(json!({ "list": list.key, "name": name })),
    )
    .await
    .map_err(db_err)?;
    Ok(PicklistEntry { id, name, position })
}

/// Renames an entry, and the records that use the old name.
pub async fn rename(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    list: &List,
    id: Uuid,
    input: &PicklistEntryInput,
) -> EntityResult<PicklistEntry> {
    let name = check(list, &input.name)?;
    let old: Option<(String, i32)> = sqlx::query_as(
        "SELECT name, position FROM picklist_entries WHERE id = $1 AND list = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(list.key)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((old, position)) = old else {
        return Err(EntityError::NotFound);
    };
    if old == name {
        return Ok(PicklistEntry { id, name, position });
    }
    sqlx::query("UPDATE picklist_entries SET name = $2 WHERE id = $1")
        .bind(id)
        .bind(&name)
        .execute(&mut *conn)
        .await
        .map_err(taken(&name))?;
    let mut renamed = 0;
    for (table, column) in list.columns {
        // The table and column come from LISTS, never from a request.
        let sql = format!("UPDATE {table} SET {column} = $2 WHERE {column} = $1");
        renamed += sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(&old)
            .bind(&name)
            .execute(&mut *conn)
            .await?
            .rows_affected();
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("picklist_entry.renamed")
            .target("picklist_entry", id)
            .details(json!({ "list": list.key, "from": old, "to": name, "records": renamed })),
    )
    .await
    .map_err(db_err)?;
    Ok(PicklistEntry { id, name, position })
}

/// Removes an entry. Records that use it keep their value.
pub async fn remove(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    list: &List,
    id: Uuid,
) -> EntityResult<()> {
    let name: Option<String> = sqlx::query_scalar(
        "DELETE FROM picklist_entries WHERE id = $1 AND list = $2 RETURNING name",
    )
    .bind(id)
    .bind(list.key)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(name) = name else {
        return Err(EntityError::NotFound);
    };
    audit::record(
        conn,
        ctx,
        AuditRecord::new("picklist_entry.deleted")
            .target("picklist_entry", id)
            .details(json!({ "list": list.key, "name": name })),
    )
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Puts a list's entries in the given order; it must name every entry.
pub async fn reorder(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    list: &List,
    order: &PicklistOrder,
) -> EntityResult<Vec<PicklistEntry>> {
    let mut current: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM picklist_entries WHERE list = $1 FOR UPDATE")
            .bind(list.key)
            .fetch_all(&mut *conn)
            .await?;
    let mut wanted = order.ids.clone();
    current.sort_unstable();
    wanted.sort_unstable();
    if current != wanted {
        return Err(EntityError::invalid("ids", "List every entry once."));
    }
    sqlx::query(
        "UPDATE picklist_entries p SET position = o.n::int \
         FROM unnest($1::uuid[]) WITH ORDINALITY AS o(id, n) WHERE p.id = o.id AND p.list = $2",
    )
    .bind(&order.ids)
    .bind(list.key)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("picklist.reordered").details(json!({ "list": list.key })),
    )
    .await
    .map_err(db_err)?;
    entries(conn, list).await
}
