//! Seeding an access map from Huxley's own records (ADR-160 § Seeding):
//! Huxley itself, the connections the organization uses, its agent
//! devices, its vendor-risk register and its `SaaS` tenant and application
//! assets. Run again, it refreshes what Huxley knows and keeps what people
//! set.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use super::analysis::privilege_from_scopes;
use super::{
    Activation, AuthMechanism, CredentialStorage, Criticality, EdgeKind, Mfa, NodeKind, NodeStatus,
    Privilege, Source, Tenancy,
};
use crate::GrcResult;

/// What an import did.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessImportSummary)]
pub struct ImportSummary {
    pub nodes_added: usize,
    pub nodes_updated: usize,
    /// Imported nodes whose record is gone, now disabled.
    pub nodes_disabled: u64,
    /// Nodes an earlier import disabled whose record is back, enabled again.
    pub nodes_enabled: usize,
    pub edges_added: usize,
    /// Imported edges no longer found.
    pub edges_removed: u64,
    /// What each identity provider's connection gave (ADR-161).
    pub providers: Vec<super::idp::ProviderSummary>,
}

/// What Huxley knows about a node: refreshed on every import.
pub(super) struct Facts<'a> {
    pub source: Source,
    pub source_ref: Option<Uuid>,
    /// An identity provider's record (with `source_ref` its connection).
    pub external_id: Option<&'a str>,
    pub kind: NodeKind,
    pub name: &'a str,
    pub auth: Option<AuthMechanism>,
    pub privilege: Option<Privilege>,
    /// Whether `privilege` is Huxley's to keep (agents' ceilings), or only
    /// the first guess (connections' scopes).
    pub privilege_is_fact: bool,
    pub scopes: &'a [String],
    pub tenancy: Option<Tenancy>,
    pub storage: Option<CredentialStorage>,
    /// Set when the record says (an agent device's status); otherwise a
    /// new node is active and an existing one keeps its status.
    pub status: Option<NodeStatus>,
    pub last_used_at: Option<OffsetDateTime>,
    /// Keep the node's last use when `last_used_at` is `None` (the source
    /// only knows some uses).
    pub last_used_partial: bool,
    pub asset_id: Option<Uuid>,
    pub vendor_id: Option<Uuid>,
    /// Set only when the node is added.
    pub criticality: Option<Criticality>,
    pub description: Option<&'a str>,
    /// Set when the source says; otherwise kept.
    pub admin_consent: Option<bool>,
    /// The credential's expiry and lifetime, when the source knows its
    /// credentials (then they're its facts, even when empty).
    pub credential: Option<(Option<Date>, Option<i32>)>,
    /// What an identity provider says about it.
    pub details: Option<&'a Value>,
    /// Set when the source says (an identity provider's user); otherwise
    /// kept.
    pub mfa: Option<Mfa>,
}

impl<'a> Facts<'a> {
    pub(super) fn new(
        source: Source,
        source_ref: Option<Uuid>,
        kind: NodeKind,
        name: &'a str,
    ) -> Self {
        Self {
            source,
            source_ref,
            external_id: None,
            kind,
            name,
            auth: None,
            privilege: None,
            privilege_is_fact: false,
            scopes: &[],
            tenancy: None,
            storage: None,
            status: None,
            last_used_at: None,
            last_used_partial: false,
            asset_id: None,
            vendor_id: None,
            criticality: None,
            description: None,
            admin_consent: None,
            credential: None,
            details: None,
            mfa: None,
        }
    }
}

pub(super) struct Run<'c> {
    pub conn: &'c mut PgConnection,
    pub org: Uuid,
    pub actor: Option<Uuid>,
    /// The connection an identity-provider sync reads (its edges' source).
    pub edge_ref: Option<Uuid>,
    pub nodes: Vec<Uuid>,
    pub edges: Vec<Uuid>,
    pub summary: ImportSummary,
}

/// Names are 1 to 200 characters.
fn clip(name: &str) -> String {
    let t = name.trim();
    let t = if t.is_empty() { "Unnamed" } else { t };
    t.chars().take(200).collect()
}

impl<'c> Run<'c> {
    pub(super) fn new(conn: &'c mut PgConnection, ctx: &RequestContext, org: Uuid) -> Self {
        Self {
            conn,
            org,
            actor: ctx.actor.id(),
            edge_ref: None,
            nodes: Vec::new(),
            edges: Vec::new(),
            summary: ImportSummary::default(),
        }
    }

    pub(super) async fn node(&mut self, f: Facts<'_>) -> GrcResult<Uuid> {
        let (id, added): (Uuid, bool) = sqlx::query_as(
            "INSERT INTO grc_access_nodes (id, org_id, source, source_ref, kind, name, auth_mechanism, privilege, \
                granted_scopes, tenancy, credential_storage, status, last_used_at, asset_id, vendor_id, criticality, \
                description, created_by, external_id, admin_consent, credential_expires_on, credential_lifetime_days, \
                provider_details, mfa) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, coalesce($12, 'active'), $13, $14, $15, $16, $17, $18, \
                $20, coalesce($21, false), $23, $24, $25, $27) \
             ON CONFLICT (org_id, source, coalesce(source_ref, '00000000-0000-0000-0000-000000000000'::uuid), \
                coalesce(external_id, '')) WHERE source <> 'manual' \
             DO UPDATE SET kind = EXCLUDED.kind, name = EXCLUDED.name, \
                auth_mechanism = coalesce(EXCLUDED.auth_mechanism, grc_access_nodes.auth_mechanism), \
                privilege = CASE WHEN $19 THEN EXCLUDED.privilege \
                                 ELSE coalesce(grc_access_nodes.privilege, EXCLUDED.privilege) END, \
                granted_scopes = EXCLUDED.granted_scopes, \
                tenancy = coalesce(EXCLUDED.tenancy, grc_access_nodes.tenancy), \
                credential_storage = coalesce(EXCLUDED.credential_storage, grc_access_nodes.credential_storage), \
                status = CASE WHEN $12 IS NOT NULL THEN $12 \
                              WHEN grc_access_nodes.disabled_by_import THEN 'active' \
                              ELSE grc_access_nodes.status END, \
                disabled_by_import = false, \
                last_used_at = CASE WHEN $26 THEN coalesce(EXCLUDED.last_used_at, grc_access_nodes.last_used_at) \
                                    ELSE EXCLUDED.last_used_at END, \
                admin_consent = coalesce($21, grc_access_nodes.admin_consent), \
                credential_expires_on = CASE WHEN $22 THEN EXCLUDED.credential_expires_on \
                                             ELSE grc_access_nodes.credential_expires_on END, \
                credential_lifetime_days = CASE WHEN $22 THEN EXCLUDED.credential_lifetime_days \
                                                ELSE grc_access_nodes.credential_lifetime_days END, \
                provider_details = coalesce(EXCLUDED.provider_details, grc_access_nodes.provider_details), \
                mfa = coalesce(EXCLUDED.mfa, grc_access_nodes.mfa), \
                asset_id = coalesce(EXCLUDED.asset_id, grc_access_nodes.asset_id), \
                vendor_id = coalesce(EXCLUDED.vendor_id, grc_access_nodes.vendor_id), updated_at = now() \
             RETURNING id, (xmax = 0)",
        )
        .bind(huxley_core::new_id())
        .bind(self.org)
        .bind(f.source)
        .bind(f.source_ref)
        .bind(f.kind)
        .bind(clip(f.name))
        .bind(f.auth)
        .bind(f.privilege)
        .bind(f.scopes)
        .bind(f.tenancy)
        .bind(f.storage)
        .bind(f.status)
        .bind(f.last_used_at)
        .bind(f.asset_id)
        .bind(f.vendor_id)
        .bind(f.criticality)
        .bind(f.description.map(|d| d.chars().take(2_000).collect::<String>()))
        .bind(self.actor)
        .bind(f.privilege_is_fact)
        .bind(f.external_id)
        .bind(f.admin_consent)
        .bind(f.credential.is_some())
        .bind(f.credential.and_then(|c| c.0))
        .bind(f.credential.and_then(|c| c.1))
        .bind(f.details)
        .bind(f.last_used_partial)
        .bind(f.mfa)
        .fetch_one(&mut *self.conn)
        .await?;
        if added {
            self.summary.nodes_added += 1;
        } else if !self.nodes.contains(&id) {
            self.summary.nodes_updated += 1;
        }
        if !self.nodes.contains(&id) {
            self.nodes.push(id);
        }
        Ok(id)
    }

    pub(super) async fn edge(
        &mut self,
        from: Uuid,
        to: Uuid,
        kind: EdgeKind,
        privilege: Option<Privilege>,
        scopes: &[String],
    ) -> GrcResult<()> {
        self.edge_as(from, to, kind, privilege, scopes, false, None, false)
            .await
    }

    /// [`Self::edge`], eligible (a PIM-eligible role, sc-422) or not, and
    /// what activating it needs (sc-429), and whether it's kept from an
    /// earlier sync because its eligibility couldn't be read just now
    /// (sc-435).
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn edge_as(
        &mut self,
        from: Uuid,
        to: Uuid,
        kind: EdgeKind,
        privilege: Option<Privilege>,
        scopes: &[String],
        eligible: bool,
        activation: Option<&Activation>,
        stale: bool,
    ) -> GrcResult<()> {
        if from == to {
            return Ok(());
        }
        // Edges changed by hand (no longer `imported`) are left as they are.
        let row: (Uuid, bool) = sqlx::query_as(
            "INSERT INTO grc_access_edges (id, org_id, from_node, to_node, kind, privilege, scopes, imported, created_by, \
                source_ref, eligible, activation, stale) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, true, $8, $9, $10, $11, $12) \
             ON CONFLICT (from_node, to_node, kind) DO UPDATE SET \
                privilege = CASE WHEN grc_access_edges.imported THEN EXCLUDED.privilege ELSE grc_access_edges.privilege END, \
                scopes = CASE WHEN grc_access_edges.imported THEN EXCLUDED.scopes ELSE grc_access_edges.scopes END, \
                eligible = CASE WHEN grc_access_edges.imported THEN EXCLUDED.eligible ELSE grc_access_edges.eligible END, \
                activation = CASE WHEN grc_access_edges.imported THEN EXCLUDED.activation ELSE grc_access_edges.activation END, \
                stale = CASE WHEN grc_access_edges.imported THEN EXCLUDED.stale ELSE false END, \
                updated_at = now() \
             RETURNING id, (xmax = 0)",
        )
        .bind(huxley_core::new_id())
        .bind(self.org)
        .bind(from)
        .bind(to)
        .bind(kind)
        .bind(privilege)
        .bind(scopes)
        .bind(self.actor)
        .bind(self.edge_ref)
        .bind(eligible)
        .bind(activation.map(sqlx::types::Json))
        .bind(stale)
        .fetch_one(&mut *self.conn)
        .await?;
        if row.1 {
            self.summary.edges_added += 1;
        }
        self.edges.push(row.0);
        Ok(())
    }
}

/// The auth mechanism and OAuth scopes of the connection's auth scheme, in
/// the integration's definition (`authSchemes`, ADR-023).
#[must_use]
pub fn scheme(schemes: &Value, key: Option<&str>) -> (AuthMechanism, Vec<String>) {
    let Some(key) = key else {
        return (AuthMechanism::None, Vec::new());
    };
    let Some(s) = schemes
        .as_array()
        .and_then(|a| a.iter().find(|s| s["key"].as_str() == Some(key)))
    else {
        return (AuthMechanism::Unknown, Vec::new());
    };
    let auth = match s["type"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "apikey" => AuthMechanism::ApiKey,
        "basic" => AuthMechanism::Basic,
        "bearer" => AuthMechanism::BearerToken,
        "oauth2clientcredentials" => AuthMechanism::OauthAppOnly,
        "oauth2authorizationcode" => AuthMechanism::OauthDelegated,
        "openidconnect" => AuthMechanism::OidcApp,
        // A username and password posted for a token.
        "tokenexchange" => AuthMechanism::Password,
        _ => AuthMechanism::Unknown,
    };
    let scopes = s["scopes"].as_array().map_or_else(Vec::new, |a| {
        a.iter()
            .filter_map(Value::as_str)
            .take(200)
            .map(|s| s.chars().take(300).collect())
            .collect()
    });
    (auth, scopes)
}

/// The privilege an agent's reported ceiling gives on its device.
#[must_use]
pub fn ceiling_privilege(ceiling: Option<&str>) -> Privilege {
    match ceiling {
        Some("scripts" | "scripts+adhoc") => Privilege::Admin,
        // Unknown means inventory (docs/agent-threat-model.md).
        _ => Privilege::Read,
    }
}

type DeviceRow = (
    Uuid,
    String,
    String,
    Option<String>,
    bool,
    Option<OffsetDateTime>,
    Option<Uuid>,
    Option<String>,
);

type ConnectionRow = (
    Uuid,
    String,
    Uuid,
    bool,
    Option<String>,
    Option<String>,
    Option<OffsetDateTime>,
    Uuid,
    String,
    Option<Value>,
);

/// Imports into `org`'s map. Run in system scope; the caller has checked
/// `risk:manage` there.
#[allow(clippy::too_many_lines)] // one block per source
pub async fn run(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
) -> GrcResult<ImportSummary> {
    let mut run = Run::new(conn, ctx, org);
    // Nodes an earlier import disabled: those found again come back.
    let gone: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM grc_access_nodes WHERE org_id = $1 AND disabled_by_import \
            AND source NOT IN ('entra', 'google_workspace')",
    )
    .bind(org)
    .fetch_all(&mut *run.conn)
    .await?;
    let mut huxley = Facts::new(Source::Huxley, None, NodeKind::System, "Huxley");
    huxley.criticality = Some(Criticality::Critical);
    huxley.description =
        Some("This Huxley instance: it holds the credentials of every connection.");
    let huxley = run.node(huxley).await?;

    // Connections the organization owns, and shared ones from above.
    let connections: Vec<ConnectionRow> = sqlx::query_as(
        "SELECT c.id, c.name, c.org_id, c.shared, c.auth_scheme, c.tenant_name, c.last_used_at, \
                i.id, i.name, v.definition -> 'authSchemes' \
           FROM connections c JOIN organizations o ON o.id = c.org_id \
           JOIN integrations i ON i.id = c.integration_id \
           LEFT JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
          WHERE c.org_id = $1 OR (c.shared AND o.path @> (SELECT path FROM organizations WHERE id = $1)) \
          ORDER BY c.id LIMIT 500",
    )
    .bind(org)
    .fetch_all(&mut *run.conn)
    .await?;
    for (
        id,
        name,
        owner,
        shared,
        auth_scheme,
        tenant,
        last_used,
        integration,
        integration_name,
        schemes,
    ) in connections
    {
        let (auth, scopes) = scheme(&schemes.unwrap_or(Value::Null), auth_scheme.as_deref());
        let privilege = privilege_from_scopes(&scopes);
        let mut f = Facts::new(Source::Connection, Some(id), NodeKind::Connection, &name);
        f.auth = Some(auth);
        f.privilege = privilege;
        f.scopes = &scopes;
        f.tenancy = Some(if shared || owner != org {
            Tenancy::MspWide
        } else {
            Tenancy::SingleClient
        });
        f.storage = Some(if auth == AuthMechanism::None {
            CredentialStorage::None
        } else {
            CredentialStorage::HuxleyConnection
        });
        f.last_used_at = last_used;
        let desc = tenant.map(|t| format!("Works in the {t} tenant."));
        f.description = desc.as_deref();
        let node = run.node(f).await?;
        let mut system = Facts::new(
            Source::Integration,
            Some(integration),
            NodeKind::System,
            &integration_name,
        );
        system.description = Some("The API this organization's connections reach.");
        let system = run.node(system).await?;
        if auth != AuthMechanism::None {
            run.edge(huxley, node, EdgeKind::StoresCredentialFor, None, &[])
                .await?;
        }
        run.edge(node, system, EdgeKind::HasScopeOn, privilege, &scopes)
            .await?;
    }

    // Agent devices (not revoked).
    let devices: Vec<DeviceRow> = sqlx::query_as(
            "SELECT d.id, d.hostname, d.status::text, d.ceiling, d.tpm_ek_hash IS NOT NULL, d.last_seen_at, \
                    d.asset_id, a.name \
               FROM agent_devices d LEFT JOIN assets a ON a.id = d.asset_id \
              WHERE d.org_id = $1 AND d.status <> 'revoked' ORDER BY d.id LIMIT 1000",
        )
        .bind(org)
        .fetch_all(&mut *run.conn)
        .await?;
    for (id, hostname, status, ceiling, tpm, seen, asset, asset_name) in devices {
        let privilege = ceiling_privilege(ceiling.as_deref());
        let name = format!("Huxley Agent on {hostname}");
        let mut f = Facts::new(Source::AgentDevice, Some(id), NodeKind::Agent, &name);
        f.auth = Some(AuthMechanism::AgentCertificate);
        f.privilege = Some(privilege);
        f.privilege_is_fact = true;
        f.tenancy = Some(Tenancy::SingleClient);
        f.storage = Some(if tpm {
            CredentialStorage::HardwareBacked
        } else {
            CredentialStorage::LocalDevice
        });
        // Pending and quarantined devices get no tasks.
        f.status = Some(if status == "active" {
            NodeStatus::Active
        } else {
            NodeStatus::Disabled
        });
        f.last_used_at = seen;
        f.asset_id = asset;
        let agent = run.node(f).await?;
        let device = match (asset, asset_name.as_deref()) {
            (Some(a), Some(n)) => {
                let mut s = Facts::new(Source::Asset, Some(a), NodeKind::System, n);
                s.asset_id = Some(a);
                s
            }
            _ => Facts::new(Source::Device, Some(id), NodeKind::System, &hostname),
        };
        let device = run.node(device).await?;
        run.edge(agent, device, EdgeKind::RunsOn, Some(privilege), &[])
            .await?;
        // Huxley alone only reads inventory: running code needs approvers'
        // signatures (ADR-123).
        run.edge(
            huxley,
            agent,
            EdgeKind::HasScopeOn,
            Some(Privilege::Read),
            &[],
        )
        .await?;
    }

    // The vendor-risk register.
    let vendors: Vec<(Uuid, String, Criticality, Option<String>)> = sqlx::query_as(
        "SELECT g.id, v.name, g.criticality, g.service FROM grc_vendors g JOIN vendors v ON v.id = g.vendor_id \
          WHERE g.org_id = $1 AND g.status = 'active' ORDER BY g.id LIMIT 500",
    )
    .bind(org)
    .fetch_all(&mut *run.conn)
    .await?;
    for (id, name, criticality, service) in vendors {
        let mut f = Facts::new(Source::Vendor, Some(id), NodeKind::App, &name);
        f.vendor_id = Some(id);
        f.criticality = Some(criticality);
        f.description = service.as_deref();
        run.node(f).await?;
    }

    // SaaS tenants and applications in the CMDB.
    let assets: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT a.id, a.name, t.key FROM assets a JOIN cmdb_asset_types t ON t.id = a.type_id \
          WHERE a.org_id = $1 AND t.key IN ('saas_tenant', 'application') \
            AND a.status NOT IN ('retired', 'disposed') ORDER BY a.id LIMIT 500",
    )
    .bind(org)
    .fetch_all(&mut *run.conn)
    .await?;
    for (id, name, key) in assets {
        let kind = if key == "saas_tenant" {
            NodeKind::Tenant
        } else {
            NodeKind::App
        };
        let mut f = Facts::new(Source::Asset, Some(id), kind, &name);
        f.asset_id = Some(id);
        run.node(f).await?;
    }

    let Run {
        conn,
        nodes,
        edges,
        mut summary,
        ..
    } = run;
    summary.nodes_enabled = gone.iter().filter(|id| nodes.contains(id)).count();
    // Disabled by the import, so a person's choice is told apart. Identity
    // providers' nodes are their syncs' to keep ([`super::idp`]).
    summary.nodes_disabled = sqlx::query(
        "UPDATE grc_access_nodes SET status = 'disabled', disabled_by_import = true, updated_at = now() \
          WHERE org_id = $1 AND source NOT IN ('manual', 'entra', 'google_workspace') AND status = 'active' \
            AND NOT (id = ANY ($2))",
    )
    .bind(org)
    .bind(&nodes)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    summary.edges_removed = sqlx::query(
        "DELETE FROM grc_access_edges WHERE org_id = $1 AND imported AND source_ref IS NULL \
            AND NOT (id = ANY ($2))",
    )
    .bind(org)
    .bind(&edges)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_access_map.imported")
            .org(org)
            .target("organization", org)
            .details(json!({
                "nodesAdded": summary.nodes_added,
                "nodesUpdated": summary.nodes_updated,
                "nodesDisabled": summary.nodes_disabled,
                "nodesEnabled": summary.nodes_enabled,
                "edgesAdded": summary.edges_added,
                "edgesRemoved": summary.edges_removed,
            })),
    )
    .await?;
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes_give_mechanisms_and_scopes() {
        let schemes = json!([
            { "key": "app", "type": "oAuth2ClientCredentials", "tokenUrl": "https://x", "scopes": ["https://graph.microsoft.com/.default"] },
            { "key": "user", "type": "oAuth2AuthorizationCode", "authorizationUrl": "https://x", "tokenUrl": "https://x", "scopes": ["Mail.Read", "User.Read"] },
            { "key": "key", "type": "apiKey", "location": "header", "name": "X-Key" },
            { "key": "login", "type": "tokenExchange", "path": "/apitoken", "tokenField": "token" }
        ]);
        assert_eq!(scheme(&schemes, None).0, AuthMechanism::None);
        assert_eq!(scheme(&schemes, Some("gone")).0, AuthMechanism::Unknown);
        let (a, s) = scheme(&schemes, Some("app"));
        assert_eq!(a, AuthMechanism::OauthAppOnly);
        assert_eq!(s, vec!["https://graph.microsoft.com/.default".to_owned()]);
        let (a, s) = scheme(&schemes, Some("user"));
        assert_eq!(a, AuthMechanism::OauthDelegated);
        assert_eq!(s.len(), 2);
        assert_eq!(scheme(&schemes, Some("key")).0, AuthMechanism::ApiKey);
        assert_eq!(scheme(&schemes, Some("login")).0, AuthMechanism::Password);
        assert_eq!(scheme(&Value::Null, Some("x")).0, AuthMechanism::Unknown);
    }

    #[test]
    fn ceilings() {
        assert_eq!(ceiling_privilege(None), Privilege::Read);
        assert_eq!(ceiling_privilege(Some("inventory")), Privilege::Read);
        assert_eq!(ceiling_privilege(Some("scripts")), Privilege::Admin);
        assert_eq!(ceiling_privilege(Some("scripts+adhoc")), Privilege::Admin);
    }
}
