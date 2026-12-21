//! The connections a pack's workflows need (sc-196). A pack declares them
//! in its manifest (`connections:`, by alias and integration); each install
//! binds every alias to one of the organization's connections to that
//! integration, and runs resolve the alias through the binding
//! (`huxley-engine`'s `action` module). Bindings belong to the install:
//! exports and git sync never carry them.

use std::collections::BTreeMap;

use huxley_core::RequestContext;
use huxley_packs::{ConnectionRequirement, Pack};
use serde::Serialize;
use serde_json::json;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::packs::InstallError;

/// A connection that could be bound.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionOption {
    pub id: Uuid,
    pub name: String,
    pub key: String,
    /// The organization it belongs to.
    pub org_name: String,
    /// `ready`, `needs_auth` or `error`.
    pub status: String,
}

/// A connection a pack needs, and which of the organization's connections
/// it uses (or would).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackConnection {
    /// What the pack's workflows call it.
    pub alias: String,
    /// The integration's key.
    pub integration: String,
    pub description: String,
    /// The integration here (this organization's, or the nearest above),
    /// when it's installed: where to add a connection.
    pub integration_id: Option<Uuid>,
    pub integration_name: Option<String>,
    /// The connections to it this organization can use.
    pub options: Vec<ConnectionOption>,
    /// The connection it uses: the one chosen; or, when installing, the
    /// one bound now, else the one whose key is the alias, else the only
    /// one. None when nothing is chosen (runs then use the only usable
    /// connection, if there's exactly one).
    pub selected: Option<Uuid>,
}

/// The integration `key` means from `org_id` (nearest first), with its name.
async fn integration(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
) -> sqlx::Result<Option<(Uuid, String)>> {
    sqlx::query_as(
        "SELECT i.id, i.name FROM integrations i JOIN organizations o ON o.id = i.org_id \
          WHERE i.key = $1 AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
          ORDER BY nlevel(o.path) DESC LIMIT 1",
    )
    .bind(key)
    .bind(org_id)
    .fetch_optional(conn)
    .await
}

/// The connections to `integration_id` that `org_id` can use: its own, then
/// shared ones above.
async fn options(
    conn: &mut PgConnection,
    org_id: Uuid,
    integration_id: Uuid,
) -> sqlx::Result<Vec<ConnectionOption>> {
    sqlx::query_as(
        "SELECT c.id, c.name, c.key, o.name AS org_name, c.status::text AS status \
           FROM connections c JOIN organizations o ON o.id = c.org_id \
          WHERE c.integration_id = $1 \
            AND (c.org_id = $2 OR (c.shared AND \
                 o.path @> (SELECT path FROM organizations WHERE id = $2))) \
          ORDER BY nlevel(o.path) DESC, lower(c.name), c.id",
    )
    .bind(integration_id)
    .bind(org_id)
    .fetch_all(conn)
    .await
}

/// The bindings of the pack `pack_key` installed in `org_id`, by alias.
async fn bound(
    conn: &mut PgConnection,
    org_id: Uuid,
    pack_key: &str,
) -> sqlx::Result<BTreeMap<String, Option<Uuid>>> {
    let rows: Vec<(String, Option<Uuid>)> = sqlx::query_as(
        "SELECT b.alias, b.connection_id FROM pack_connection_bindings b \
           JOIN pack_installs pi ON pi.id = b.install_id \
          WHERE pi.org_id = $1 AND pi.pack_key = $2",
    )
    .bind(org_id)
    .bind(pack_key)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().collect())
}

/// The connection to suggest: the one bound now (if still usable), else
/// the one whose key is the alias, else the only one.
fn suggest(alias: &str, options: &[ConnectionOption], now: Option<Uuid>) -> Option<Uuid> {
    if let Some(id) = now.filter(|id| options.iter().any(|o| o.id == *id)) {
        return Some(id);
    }
    if let Some(o) = options.iter().find(|o| o.key == alias) {
        return Some(o.id);
    }
    match options {
        [only] => Some(only.id),
        _ => None,
    }
}

async fn describe(
    conn: &mut PgConnection,
    org_id: Uuid,
    need: &ConnectionRequirement,
    selected: impl FnOnce(&[ConnectionOption]) -> Option<Uuid>,
) -> sqlx::Result<PackConnection> {
    let found = integration(&mut *conn, org_id, &need.integration).await?;
    let options = match &found {
        Some((id, _)) => options(&mut *conn, org_id, *id).await?,
        None => Vec::new(),
    };
    let selected = selected(&options);
    Ok(PackConnection {
        alias: need.alias.clone(),
        integration: need.integration.clone(),
        description: need.description.clone(),
        integration_id: found.as_ref().map(|(id, _)| *id),
        integration_name: found.map(|(_, name)| name),
        options,
        selected,
    })
}

/// What installing `pack` in `org_id` would bind each of its connections to.
pub async fn review(
    conn: &mut PgConnection,
    pack: &Pack,
    org_id: Uuid,
) -> sqlx::Result<Vec<PackConnection>> {
    let now = bound(&mut *conn, org_id, &pack.manifest.key).await?;
    let mut out = Vec::new();
    for need in &pack.manifest.connections {
        let current = now.get(&need.alias).copied().flatten();
        out.push(
            describe(&mut *conn, org_id, need, |options| {
                suggest(&need.alias, options, current)
            })
            .await?,
        );
    }
    Ok(out)
}

/// Binds the install's connections after installing `pack` in `org_id`:
/// each alias to the connection chosen for it, else the suggested one.
/// Aliases this version no longer declares are unbound.
pub async fn bind_install(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    install_id: Uuid,
    org_id: Uuid,
    pack: &Pack,
    chosen: &BTreeMap<String, Uuid>,
) -> Result<(), InstallError> {
    if let Some(alias) = chosen
        .keys()
        .find(|a| !pack.manifest.connections.iter().any(|n| &n.alias == *a))
    {
        return Err(InstallError::Content(format!(
            "the pack doesn't need a connection called {alias:?}"
        )));
    }
    let now = bound(&mut *conn, org_id, &pack.manifest.key).await?;
    for need in &pack.manifest.connections {
        let described = describe(&mut *conn, org_id, need, |options| {
            match chosen.get(&need.alias) {
                Some(id) => Some(*id),
                None => suggest(
                    &need.alias,
                    options,
                    now.get(&need.alias).copied().flatten(),
                ),
            }
        })
        .await?;
        if let Some(id) = described.selected
            && !described.options.iter().any(|o| o.id == id)
        {
            return Err(InstallError::Content(format!(
                "connections/{}: that isn't a connection to {:?} this organization can use",
                need.alias, need.integration
            )));
        }
        upsert(
            &mut *conn,
            ctx,
            install_id,
            org_id,
            need,
            described.selected,
        )
        .await?;
    }
    let aliases: Vec<String> = pack
        .manifest
        .connections
        .iter()
        .map(|n| n.alias.clone())
        .collect();
    sqlx::query("DELETE FROM pack_connection_bindings WHERE install_id = $1 AND alias <> ALL($2)")
        .bind(install_id)
        .bind(&aliases)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn upsert(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    install_id: Uuid,
    org_id: Uuid,
    need: &ConnectionRequirement,
    connection_id: Option<Uuid>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO pack_connection_bindings \
                (install_id, org_id, alias, integration_key, description, connection_id, updated_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) \
         ON CONFLICT (install_id, alias) DO UPDATE SET integration_key = EXCLUDED.integration_key, \
             description = EXCLUDED.description, connection_id = EXCLUDED.connection_id, \
             updated_by = EXCLUDED.updated_by, updated_at = now()",
    )
    .bind(install_id)
    .bind(org_id)
    .bind(&need.alias)
    .bind(&need.integration)
    .bind(&need.description)
    .bind(connection_id)
    .bind(ctx.actor.id())
    .execute(conn)
    .await?;
    Ok(())
}

/// The connections each pack installed in `org_id` needs, and what they're
/// bound to.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InstallConnections {
    pub pack_key: String,
    pub pack_name: String,
    pub connections: Vec<PackConnection>,
}

pub async fn list(conn: &mut PgConnection, org_id: Uuid) -> sqlx::Result<Vec<InstallConnections>> {
    let rows: Vec<(String, String, String, String, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT pi.pack_key, pi.name, b.alias, b.integration_key, b.description, b.connection_id \
           FROM pack_connection_bindings b JOIN pack_installs pi ON pi.id = b.install_id \
          WHERE pi.org_id = $1 ORDER BY pi.name, pi.pack_key, b.alias",
    )
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut out: Vec<InstallConnections> = Vec::new();
    for (pack_key, pack_name, alias, integration, description, connection_id) in rows {
        let need = ConnectionRequirement {
            alias,
            integration,
            description,
        };
        let described = describe(&mut *conn, org_id, &need, |_| connection_id).await?;
        match out.last_mut() {
            Some(last) if last.pack_key == pack_key => last.connections.push(described),
            _ => out.push(InstallConnections {
                pack_key,
                pack_name,
                connections: vec![described],
            }),
        }
    }
    Ok(out)
}

#[derive(Debug, thiserror::Error)]
pub enum BindError {
    #[error("not found")]
    NotFound,
    #[error("that isn't a connection to {0:?} this organization can use")]
    Unusable(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// Binds (or, with `None`, unbinds) one alias of a pack installed in
/// `org_id`. Audited.
pub async fn set(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    pack_key: &str,
    alias: &str,
    connection_id: Option<Uuid>,
) -> Result<(), BindError> {
    let row: Option<(Uuid, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT b.install_id, b.integration_key, b.connection_id FROM pack_connection_bindings b \
           JOIN pack_installs pi ON pi.id = b.install_id \
          WHERE pi.org_id = $1 AND pi.pack_key = $2 AND b.alias = $3",
    )
    .bind(org_id)
    .bind(pack_key)
    .bind(alias)
    .fetch_optional(&mut *conn)
    .await?;
    let (install_id, integration_key, before) = row.ok_or(BindError::NotFound)?;
    if let Some(id) = connection_id {
        let usable = match integration(&mut *conn, org_id, &integration_key).await? {
            Some((integration_id, _)) => options(&mut *conn, org_id, integration_id)
                .await?
                .iter()
                .any(|o| o.id == id),
            None => false,
        };
        if !usable {
            return Err(BindError::Unusable(integration_key));
        }
    }
    sqlx::query(
        "UPDATE pack_connection_bindings SET connection_id = $3, updated_by = $4, updated_at = now() \
          WHERE install_id = $1 AND alias = $2",
    )
    .bind(install_id)
    .bind(alias)
    .bind(connection_id)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    huxley_db::audit::record(
        &mut *conn,
        ctx,
        huxley_db::audit::AuditRecord::new("pack.connection_bound")
            .org(org_id)
            .details(json!({
                "pack": pack_key,
                "alias": alias,
                "connectionId": connection_id,
                "previousConnectionId": before,
            })),
    )
    .await
    .map_err(|e| BindError::Db(sqlx::Error::Protocol(e.to_string())))?;
    Ok(())
}

/// The connections exported workflows name on their action steps and poll
/// triggers, as requirements: each name becomes an alias for the
/// integration the action belongs to. Names that are expressions are
/// left out.
pub fn requirements_of<'a>(
    documents: impl IntoIterator<Item = &'a serde_json::Value>,
) -> Vec<ConnectionRequirement> {
    fn walk(value: &serde_json::Value, out: &mut BTreeMap<String, String>) {
        match value {
            serde_json::Value::Object(map) => {
                if let (Some(action), Some(name)) = (
                    map.get("action").and_then(|v| v.as_str()),
                    map.get("connection").and_then(|v| v.as_str()),
                ) && let Some((integration, _)) = action.split_once('/')
                    && huxley_packs::knowledge::valid_slug(name)
                    && huxley_packs::knowledge::valid_slug(integration)
                {
                    out.entry(name.to_owned())
                        .or_insert_with(|| integration.to_owned());
                }
                for v in map.values() {
                    walk(v, out);
                }
            }
            serde_json::Value::Array(items) => {
                for v in items {
                    walk(v, out);
                }
            }
            _ => {}
        }
    }
    let mut found = BTreeMap::new();
    for document in documents {
        walk(document, &mut found);
    }
    found
        .into_iter()
        .take(huxley_packs::MAX_CONNECTIONS)
        .map(|(alias, integration)| ConnectionRequirement {
            alias,
            integration,
            description: String::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(key: &str) -> ConnectionOption {
        ConnectionOption {
            id: Uuid::new_v4(),
            name: key.into(),
            key: key.into(),
            org_name: "MSP".into(),
            status: "ready".into(),
        }
    }

    #[test]
    fn suggestions_prefer_the_binding_then_the_key_then_the_only_one() {
        let a = option("quickbooks-online");
        let b = option("quickbooks");
        assert_eq!(
            suggest("quickbooks", std::slice::from_ref(&a), None),
            Some(a.id)
        );
        assert_eq!(
            suggest("quickbooks", &[a.clone(), b.clone()], None),
            Some(b.id)
        );
        assert_eq!(
            suggest("quickbooks", &[a.clone(), b.clone()], Some(a.id)),
            Some(a.id)
        );
        let c = option("other");
        assert_eq!(suggest("quickbooks", &[a.clone(), c.clone()], None), None);
        // A binding to something no longer usable isn't kept.
        assert_eq!(
            suggest("quickbooks", std::slice::from_ref(&a), Some(c.id)),
            Some(a.id)
        );
        assert_eq!(suggest("quickbooks", &[], None), None);
    }

    #[test]
    fn exported_workflows_declare_the_connections_they_name() {
        let doc = json!({ "spec": { "steps": [
            { "key": "a", "type": "integration.action", "action": "quickbooks/query", "connection": "qbo" },
            { "key": "b", "type": "each", "steps": [
                { "key": "c", "type": "integration.action", "action": "xero/listInvoices", "connection": "xero" },
                { "key": "d", "type": "integration.action", "action": "xero/listInvoices", "connection": "{{ vars.c }}" },
                { "key": "e", "type": "integration.action", "action": "xero/listInvoices" }
            ] }
        ] } });
        let needs = requirements_of([&doc]);
        let pairs: Vec<(&str, &str)> = needs
            .iter()
            .map(|n| (n.alias.as_str(), n.integration.as_str()))
            .collect();
        assert_eq!(pairs, [("qbo", "quickbooks"), ("xero", "xero")]);
    }
}
