//! The access map (ADR-160): an organization's `SaaS` connections, apps,
//! identities, endpoint agents, tenants, systems and data stores, and who
//! can act as or reach what, kept per organization and analysed when read
//! ([`analysis`]). [`import`] seeds it from Huxley's own records.

pub mod analysis;
pub mod idp;
pub mod import;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::programs::date;
use crate::{GrcError, GrcResult, required, text};
use analysis::{Escalation, Graph, Hub, Score, Simulation, WeightInfo, Weights};

/// Most nodes and edges one organization's map holds.
pub const MAX_NODES: i64 = 2_000;
pub const MAX_EDGES: i64 = 10_000;
/// Most escalation paths and hubs a map returns.
pub const MAX_PATHS: usize = 50;
pub const MAX_HUBS: usize = 25;

macro_rules! text_enum {
    ($(#[$m:meta])* $name:ident as $schema:ident { $($variant:ident => $label:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema, sqlx::Type)]
        #[serde(rename_all = "snake_case")]
        #[sqlx(type_name = "text", rename_all = "snake_case")]
        #[schema(as = $schema)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            /// How it's shown.
            #[must_use]
            pub fn label(self) -> &'static str {
                match self {
                    $(Self::$variant => $label),+
                }
            }
        }
    };
}

text_enum! {
    /// What a node is.
    NodeKind as AccessNodeKind {
        Identity => "Identity",
        App => "App",
        Connection => "Connection",
        Agent => "Agent",
        Tenant => "Tenant",
        System => "System",
        DataStore => "Data Store",
        // An admin role an identity provider assigns, and a group of
        // identities such as one holding it (sc-415).
        Role => "Role",
        Group => "Group",
    }
}

text_enum! {
    /// How it signs in.
    AuthMechanism as AccessAuthMechanism {
        OauthDelegated => "OAuth (delegated)",
        OauthAppOnly => "OAuth (app-only)",
        ApiKey => "API key",
        Basic => "Basic auth",
        BearerToken => "Bearer token",
        ServiceAccount => "Service account",
        SamlApp => "SAML enterprise app",
        OidcApp => "OIDC enterprise app",
        AgentCertificate => "Agent certificate",
        Certificate => "Certificate",
        SshKey => "SSH key",
        Password => "Password",
        None => "None",
        Unknown => "Unknown",
    }
}

text_enum! {
    /// The highest privilege held: by a node, or given by an edge.
    Privilege as AccessPrivilege {
        None => "None",
        Read => "Read",
        Write => "Write",
        Admin => "Admin",
        Owner => "Owner",
    }
}

text_enum! {
    /// How far a compromise of it can spread across clients.
    Tenancy as AccessTenancy {
        SingleClient => "Single client",
        MultiTenant => "Multi-tenant",
        MspWide => "MSP-wide",
    }
}

text_enum! {
    /// Where its credential is kept.
    CredentialStorage as AccessCredentialStorage {
        HuxleyVault => "Huxley vault",
        HuxleyConnection => "Huxley connection",
        Vendor => "Vendor",
        LocalDevice => "Local device",
        HardwareBacked => "Hardware-backed",
        None => "None",
        Unknown => "Unknown",
    }
}

text_enum! {
    Mfa as AccessMfa {
        Enforced => "Enforced",
        ConditionalAccess => "Conditional access",
        NotEnforced => "Not enforced",
        NotApplicable => "Not applicable",
        Unknown => "Unknown",
    }
}

text_enum! {
    /// The most sensitive data it reaches.
    Classification as AccessDataClassification {
        None => "None",
        Public => "Public",
        Internal => "Internal",
        Confidential => "Confidential",
        Restricted => "Restricted",
    }
}

text_enum! {
    Criticality as AccessCriticality {
        Low => "Low",
        Medium => "Medium",
        High => "High",
        Critical => "Critical",
    }
}

text_enum! {
    NodeStatus as AccessNodeStatus {
        Active => "Active",
        Disabled => "Disabled",
    }
}

text_enum! {
    /// Where a node came from.
    Source as AccessNodeSource {
        Manual => "Added by hand",
        Huxley => "Huxley",
        Connection => "Connection",
        AgentDevice => "Agent device",
        Vendor => "Vendor risk",
        Asset => "Asset",
        Integration => "Integration",
        Device => "Agent device",
        Entra => "Entra ID",
        GoogleWorkspace => "Google Workspace",
    }
}

text_enum! {
    /// How one node reaches another.
    EdgeKind as AccessEdgeKind {
        CanActAs => "Can act as",
        HasScopeOn => "Has scope on",
        StoresCredentialFor => "Stores credential for",
        RunsOn => "Runs on",
        Federates => "Federates sign-in to",
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessNode)]
pub struct AccessNode {
    pub id: Uuid,
    pub org_id: Uuid,
    pub kind: NodeKind,
    pub name: String,
    pub description: Option<String>,
    pub auth_mechanism: Option<AuthMechanism>,
    pub privilege: Option<Privilege>,
    pub granted_scopes: Vec<String>,
    /// Empty when not known.
    pub used_scopes: Vec<String>,
    pub tenancy: Option<Tenancy>,
    pub credential_storage: Option<CredentialStorage>,
    pub credential_lifetime_days: Option<i32>,
    pub rotation_days: Option<i32>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub last_rotated_on: Option<Date>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub credential_expires_on: Option<Date>,
    pub mfa: Option<Mfa>,
    pub admin_consent: bool,
    pub data_classification: Option<Classification>,
    pub criticality: Option<Criticality>,
    pub internet_exposed: bool,
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    /// The vendor-risk assessment (`grc_vendors`) it belongs to.
    pub vendor_id: Option<Uuid>,
    pub asset_id: Option<Uuid>,
    pub status: NodeStatus,
    /// Disabled by an import because its record was gone: the next import
    /// that finds the record enables it again. A node a person disabled
    /// stays disabled.
    pub disabled_by_import: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
    pub notes: Option<String>,
    pub source: Source,
    /// The imported record (connection, agent device, vendor assessment,
    /// asset, integration); for `entra` and `google_workspace`, the
    /// connection it was read through.
    pub source_ref: Option<Uuid>,
    /// For `entra` and `google_workspace`: the provider's record (`tenant`,
    /// `sp:<id>`, `client:<id>`, `dwd:<id>`).
    pub external_id: Option<String>,
    /// What the identity provider says about it (app ID, publisher, owners,
    /// credentials' names and dates, consent, sign-ins): shown, not scored.
    /// Never holds a secret.
    #[schema(value_type = Option<Object>)]
    pub provider_details: Option<serde_json::Value>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// Its own risk score, and why.
    #[sqlx(skip)]
    pub score: Score,
    /// Its out-degree, in-degree and blast radius.
    #[sqlx(skip)]
    pub hub: Hub,
}

const NODE: &str = "SELECT n.id, n.org_id, n.kind, n.name, n.description, n.auth_mechanism, n.privilege, \
        n.granted_scopes, n.used_scopes, n.tenancy, n.credential_storage, n.credential_lifetime_days, \
        n.rotation_days, n.last_rotated_on, n.credential_expires_on, n.mfa, n.admin_consent, \
        n.data_classification, n.criticality, n.internet_exposed, n.owner_id, u.display_name AS owner_name, \
        n.vendor_id, n.asset_id, n.status, n.disabled_by_import, n.last_used_at, n.notes, n.source, n.source_ref, \
        n.external_id, n.provider_details, n.updated_at \
     FROM grc_access_nodes n LEFT JOIN users u ON u.id = n.owner_id";

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessEdge)]
pub struct AccessEdge {
    pub id: Uuid,
    pub org_id: Uuid,
    pub from_node: Uuid,
    pub to_node: Uuid,
    pub kind: EdgeKind,
    pub privilege: Option<Privilege>,
    pub scopes: Vec<String>,
    pub used_scopes: Vec<String>,
    pub notes: Option<String>,
    /// Made by an import (refreshed by the next one).
    pub imported: bool,
    /// Eligible, not active (sc-422): an Entra ID PIM-eligible role
    /// assignment, which the identity must activate before it holds the
    /// role. Counted in the blast radius all the same.
    pub eligible: bool,
    /// What activating an eligible edge needs (sc-429): Entra ID's PIM
    /// role management policy for the role or group. `None` when it wasn't
    /// read, or the edge isn't eligible.
    #[sqlx(json(nullable))]
    pub activation: Option<Activation>,
    /// An eligible edge kept from an earlier sync (sc-429): the last read
    /// of eligibility failed for now (a timeout or a server error), so it
    /// may be out of date.
    pub stale: bool,
    #[sqlx(skip)]
    pub score: Score,
}

/// What activating a PIM-eligible role or group membership needs (sc-429),
/// from its role management policy's end-user assignment rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessActivation)]
#[allow(clippy::struct_excessive_bools)] // the policy's own switches
pub struct Activation {
    /// Someone must approve each activation.
    pub approval: bool,
    /// MFA on activation.
    pub mfa: bool,
    /// A Conditional Access authentication context on activation (its
    /// claim value, e.g. `c1`).
    pub auth_context: Option<String>,
    pub justification: bool,
    pub ticketing: bool,
    /// The longest activation, as an ISO 8601 duration (e.g. `PT8H`).
    pub max_duration: Option<String>,
}

impl Activation {
    /// Whether activating takes a second factor (MFA or an authentication
    /// context).
    #[must_use]
    pub fn strong_auth(&self) -> bool {
        self.mfa || self.auth_context.is_some()
    }
}

const EDGE: &str = "SELECT id, org_id, from_node, to_node, kind, privilege, scopes, used_scopes, notes, imported, eligible, activation, stale \
     FROM grc_access_edges";

/// Totals for the map's header.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessMapSummary)]
pub struct Summary {
    pub nodes: usize,
    pub edges: usize,
    /// Nodes scoring high or critical.
    pub high: usize,
    pub critical: usize,
    /// Nodes that came from an import.
    pub imported: usize,
    pub escalations: usize,
}

/// An organization's access map, scored and analysed.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessMap)]
pub struct AccessMap {
    pub org_id: Uuid,
    /// Highest score first.
    pub nodes: Vec<AccessNode>,
    pub edges: Vec<AccessEdge>,
    /// The biggest hubs: most impact if compromised first.
    pub hubs: Vec<Hub>,
    /// Paths from low-privilege nodes to control of admin or owner ones.
    pub escalations: Vec<Escalation>,
    pub summary: Summary,
}

async fn load(conn: &mut PgConnection, org: Uuid) -> GrcResult<(Vec<AccessNode>, Vec<AccessEdge>)> {
    let nodes: Vec<AccessNode> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{NODE} WHERE n.org_id = $1 ORDER BY lower(n.name), n.id"
    )))
    .bind(org)
    .fetch_all(&mut *conn)
    .await?;
    let edges: Vec<AccessEdge> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{EDGE} WHERE org_id = $1 ORDER BY id"
    )))
    .bind(org)
    .fetch_all(&mut *conn)
    .await?;
    Ok((nodes, edges))
}

/// Scores and analyses a map's nodes and edges.
#[must_use]
pub fn analyse(
    org: Uuid,
    mut nodes: Vec<AccessNode>,
    mut edges: Vec<AccessEdge>,
    now: OffsetDateTime,
    weights: &Weights,
) -> AccessMap {
    for n in &mut nodes {
        n.score = analysis::score_node(n, now, weights);
    }
    let (hubs, escalations) = {
        let g = Graph::new(&nodes, &edges);
        g.analyze(MAX_PATHS)
    };
    let by_id: std::collections::HashMap<Uuid, usize> =
        nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
    for e in &mut edges {
        if let (Some(&a), Some(&b)) = (by_id.get(&e.from_node), by_id.get(&e.to_node)) {
            e.score = analysis::score_edge(e, &nodes[a], &nodes[b], nodes[a].score.value, weights);
        }
    }
    for h in &hubs {
        if let Some(&i) = by_id.get(&h.node_id) {
            nodes[i].hub = h.clone();
        }
    }
    nodes.sort_by(|a, b| {
        b.score
            .value
            .cmp(&a.score.value)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let summary = Summary {
        nodes: nodes.len(),
        edges: edges.len(),
        high: nodes
            .iter()
            .filter(|n| n.score.band == analysis::Band::High)
            .count(),
        critical: nodes
            .iter()
            .filter(|n| n.score.band == analysis::Band::Critical)
            .count(),
        imported: nodes.iter().filter(|n| n.source != Source::Manual).count(),
        escalations: escalations.len(),
    };
    AccessMap {
        org_id: org,
        nodes,
        edges,
        hubs: hubs
            .into_iter()
            .filter(|h| h.out_degree > 0)
            .take(MAX_HUBS)
            .collect(),
        escalations,
        summary,
    }
}

/// The organization's map, scored and analysed.
pub async fn map(conn: &mut PgConnection, org: Uuid) -> GrcResult<AccessMap> {
    let w = weights(&mut *conn).await?;
    let (nodes, edges) = load(conn, org).await?;
    Ok(analyse(org, nodes, edges, OffsetDateTime::now_utc(), &w))
}

/// One node with its edges, what its compromise reaches, and the
/// escalation paths through it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessNodeDetail)]
pub struct NodeDetail {
    pub node: AccessNode,
    pub outgoing: Vec<AccessEdge>,
    pub incoming: Vec<AccessEdge>,
    /// If it's compromised.
    pub simulation: Simulation,
    /// Escalation paths starting, ending or passing through it.
    pub escalations: Vec<Escalation>,
    /// Every node of the map (without scores' factors), to name the paths.
    pub names: Vec<NodeName>,
    /// Risks in the register raised from it (Add a Risk).
    pub risks: Vec<LinkedRisk>,
    /// A risk register entry about it, to start from.
    pub risk_draft: RiskDraft,
}

/// A risk raised from a node (`grc_risks.source = 'access_map'`).
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessLinkedRisk)]
pub struct LinkedRisk {
    pub id: Uuid,
    pub title: String,
    pub status: crate::risks::Status,
    /// The current score (residual when assessed, else inherent).
    pub score: i32,
}

/// A risk about a node, prefilled from its score, hub figures and
/// escalation paths. Likelihood and impact are on a 1-to-5 scale, for the
/// matrix's levels.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessRiskDraft)]
pub struct RiskDraft {
    pub title: String,
    pub description: String,
    pub likelihood: u8,
    pub impact: u8,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessNodeName)]
pub struct NodeName {
    pub id: Uuid,
    pub name: String,
    pub kind: NodeKind,
    pub privilege: Option<Privilege>,
}

fn names(nodes: &[AccessNode]) -> Vec<NodeName> {
    nodes
        .iter()
        .map(|n| NodeName {
            id: n.id,
            name: n.name.clone(),
            kind: n.kind,
            privilege: n.privilege,
        })
        .collect()
}

pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM grc_access_nodes WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

pub async fn edge_org_of(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM grc_access_edges WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

pub async fn detail(conn: &mut PgConnection, id: Uuid) -> GrcResult<NodeDetail> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    let w = weights(&mut *conn).await?;
    let (nodes, edges) = load(&mut *conn, org).await?;
    let simulation = Graph::new(&nodes, &edges).simulate(&[id]);
    let m = analyse(org, nodes, edges, OffsetDateTime::now_utc(), &w);
    let node = m
        .nodes
        .iter()
        .find(|n| n.id == id)
        .cloned()
        .ok_or(GrcError::NotFound)?;
    let risks: Vec<LinkedRisk> = sqlx::query_as(
        "SELECT id, title, status, coalesce(residual_likelihood * residual_impact, \
                inherent_likelihood * inherent_impact)::int AS score \
           FROM grc_risks WHERE source = 'access_map' AND source_ref = $1 \
          ORDER BY created_at DESC, id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let escalations: Vec<Escalation> = m
        .escalations
        .iter()
        .filter(|e| e.from == id || e.path.iter().any(|s| s.to == id))
        .cloned()
        .collect();
    let risk_draft = risk_draft(&node, &simulation, &escalations, &m.nodes);
    Ok(NodeDetail {
        risks,
        risk_draft,
        outgoing: m
            .edges
            .iter()
            .filter(|e| e.from_node == id)
            .cloned()
            .collect(),
        incoming: m
            .edges
            .iter()
            .filter(|e| e.to_node == id)
            .cloned()
            .collect(),
        escalations,
        names: names(&m.nodes),
        node,
        simulation,
    })
}

/// A compromise to simulate.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AccessSimulationInput)]
pub struct SimulationInput {
    pub org_id: Uuid,
    /// The nodes taken to be compromised (1 to 50).
    pub compromised: Vec<Uuid>,
}

/// A simulation, with the map's node names to show its paths.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessSimulationResult)]
pub struct SimulationResult {
    #[serde(flatten)]
    pub simulation: Simulation,
    pub names: Vec<NodeName>,
}

pub async fn simulate(
    conn: &mut PgConnection,
    input: &SimulationInput,
) -> GrcResult<SimulationResult> {
    if input.compromised.is_empty() || input.compromised.len() > 50 {
        return Err(GrcError::invalid("compromised", "1 to 50 nodes"));
    }
    let (nodes, edges) = load(conn, input.org_id).await?;
    if let Some(missing) = input
        .compromised
        .iter()
        .find(|id| !nodes.iter().any(|n| n.id == **id))
    {
        return Err(GrcError::invalid(
            "compromised",
            format!("{missing} isn't a node of this organization's map"),
        ));
    }
    let simulation = Graph::new(&nodes, &edges).simulate(&input.compromised);
    Ok(SimulationResult {
        simulation,
        names: names(&nodes),
    })
}

/// A node as given.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AccessNodeInput)]
pub struct NodeInput {
    pub org_id: Uuid,
    pub kind: NodeKind,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub auth_mechanism: Option<AuthMechanism>,
    #[serde(default)]
    pub privilege: Option<Privilege>,
    #[serde(default)]
    pub granted_scopes: Vec<String>,
    #[serde(default)]
    pub used_scopes: Vec<String>,
    #[serde(default)]
    pub tenancy: Option<Tenancy>,
    #[serde(default)]
    pub credential_storage: Option<CredentialStorage>,
    #[serde(default)]
    pub credential_lifetime_days: Option<i32>,
    #[serde(default)]
    pub rotation_days: Option<i32>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub last_rotated_on: Option<Date>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub credential_expires_on: Option<Date>,
    #[serde(default)]
    pub mfa: Option<Mfa>,
    #[serde(default)]
    pub admin_consent: bool,
    #[serde(default)]
    pub data_classification: Option<Classification>,
    #[serde(default)]
    pub criticality: Option<Criticality>,
    #[serde(default)]
    pub internet_exposed: bool,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    #[serde(default)]
    pub vendor_id: Option<Uuid>,
    #[serde(default)]
    pub asset_id: Option<Uuid>,
    #[serde(default)]
    pub status: Option<NodeStatus>,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Trimmed, de-duplicated scopes: at most 200 of up to 300 characters.
fn scopes(field: &str, given: &[String]) -> GrcResult<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for s in given.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if s.chars().count() > 300 {
            return Err(GrcError::invalid(field, "scopes of at most 300 characters"));
        }
        if !out.iter().any(|o| o == s) {
            out.push(s.to_owned());
        }
    }
    if out.len() > 200 {
        return Err(GrcError::invalid(field, "at most 200 scopes"));
    }
    Ok(out)
}

struct CleanNode {
    name: String,
    description: Option<String>,
    notes: Option<String>,
    granted: Vec<String>,
    used: Vec<String>,
}

async fn clean_node(conn: &mut PgConnection, input: &NodeInput) -> GrcResult<CleanNode> {
    if input
        .credential_lifetime_days
        .is_some_and(|d| !(0..=36_500).contains(&d))
    {
        return Err(GrcError::invalid(
            "credentialLifetimeDays",
            "0 to 36,500 days",
        ));
    }
    if input
        .rotation_days
        .is_some_and(|d| !(1..=3_650).contains(&d))
    {
        return Err(GrcError::invalid("rotationDays", "1 to 3,650 days"));
    }
    if let Some(u) = input.owner_id {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = $1)")
            .bind(u)
            .fetch_one(&mut *conn)
            .await?;
        if !ok {
            return Err(GrcError::invalid("ownerId", "a user"));
        }
    }
    if let Some(v) = input.vendor_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM grc_vendors WHERE id = $1 AND org_id = $2)",
        )
        .bind(v)
        .bind(input.org_id)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(GrcError::invalid(
                "vendorId",
                "a vendor in the organization's register",
            ));
        }
    }
    if let Some(a) = input.asset_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM assets WHERE id = $1 AND org_id = $2)",
        )
        .bind(a)
        .bind(input.org_id)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(GrcError::invalid("assetId", "an asset of the organization"));
        }
    }
    Ok(CleanNode {
        name: required("name", &input.name, 200)?,
        description: text("description", input.description.as_deref(), 2_000)?,
        notes: text("notes", input.notes.as_deref(), 10_000)?,
        granted: scopes("grantedScopes", &input.granted_scopes)?,
        used: scopes("usedScopes", &input.used_scopes)?,
    })
}

async fn node(conn: &mut PgConnection, id: Uuid) -> GrcResult<AccessNode> {
    let w = weights(&mut *conn).await?;
    let n: AccessNode = sqlx::query_as(sqlx::AssertSqlSafe(format!("{NODE} WHERE n.id = $1")))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(GrcError::NotFound)?;
    let mut n = n;
    n.score = analysis::score_node(&n, OffsetDateTime::now_utc(), &w);
    Ok(n)
}

pub async fn create_node(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &NodeInput,
) -> GrcResult<AccessNode> {
    let c = clean_node(&mut *conn, input).await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM grc_access_nodes WHERE org_id = $1")
        .bind(input.org_id)
        .fetch_one(&mut *conn)
        .await?;
    if count >= MAX_NODES {
        return Err(GrcError::Conflict(format!(
            "an organization's access map holds at most {MAX_NODES} nodes"
        )));
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_access_nodes (id, org_id, kind, name, description, auth_mechanism, privilege, \
            granted_scopes, used_scopes, tenancy, credential_storage, credential_lifetime_days, rotation_days, \
            last_rotated_on, credential_expires_on, mfa, admin_consent, data_classification, criticality, \
            internet_exposed, owner_id, vendor_id, asset_id, status, notes, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, \
            $21, $22, $23, coalesce($24, 'active'), $25, $26)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(input.kind)
    .bind(&c.name)
    .bind(&c.description)
    .bind(input.auth_mechanism)
    .bind(input.privilege)
    .bind(&c.granted)
    .bind(&c.used)
    .bind(input.tenancy)
    .bind(input.credential_storage)
    .bind(input.credential_lifetime_days)
    .bind(input.rotation_days)
    .bind(input.last_rotated_on)
    .bind(input.credential_expires_on)
    .bind(input.mfa)
    .bind(input.admin_consent)
    .bind(input.data_classification)
    .bind(input.criticality)
    .bind(input.internet_exposed)
    .bind(input.owner_id)
    .bind(input.vendor_id)
    .bind(input.asset_id)
    .bind(input.status)
    .bind(&c.notes)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_access_node.created")
            .org(input.org_id)
            .target("grc_access_node", id)
            .details(json!({ "name": c.name, "kind": input.kind })),
    )
    .await?;
    node(conn, id).await
}

pub async fn update_node(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &NodeInput,
) -> GrcResult<AccessNode> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    if org != input.org_id {
        return Err(GrcError::invalid(
            "orgId",
            "a node stays with its organization",
        ));
    }
    let c = clean_node(&mut *conn, input).await?;
    sqlx::query(
        "UPDATE grc_access_nodes SET kind = $2, name = $3, description = $4, auth_mechanism = $5, privilege = $6, \
            granted_scopes = $7, used_scopes = $8, tenancy = $9, credential_storage = $10, \
            credential_lifetime_days = $11, rotation_days = $12, last_rotated_on = $13, \
            credential_expires_on = $14, mfa = $15, admin_consent = $16, data_classification = $17, \
            criticality = $18, internet_exposed = $19, owner_id = $20, vendor_id = $21, asset_id = $22, \
            status = coalesce($23, status), notes = $24, updated_at = now(), \
            disabled_by_import = disabled_by_import AND coalesce($23, status) = 'disabled' \
         WHERE id = $1",
    )
    .bind(id)
    .bind(input.kind)
    .bind(&c.name)
    .bind(&c.description)
    .bind(input.auth_mechanism)
    .bind(input.privilege)
    .bind(&c.granted)
    .bind(&c.used)
    .bind(input.tenancy)
    .bind(input.credential_storage)
    .bind(input.credential_lifetime_days)
    .bind(input.rotation_days)
    .bind(input.last_rotated_on)
    .bind(input.credential_expires_on)
    .bind(input.mfa)
    .bind(input.admin_consent)
    .bind(input.data_classification)
    .bind(input.criticality)
    .bind(input.internet_exposed)
    .bind(input.owner_id)
    .bind(input.vendor_id)
    .bind(input.asset_id)
    .bind(input.status)
    .bind(&c.notes)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_access_node.updated")
            .org(org)
            .target("grc_access_node", id)
            .details(json!({ "name": c.name, "kind": input.kind })),
    )
    .await?;
    node(conn, id).await
}

pub async fn delete_node(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> GrcResult<()> {
    let row: Option<(Uuid, String)> =
        sqlx::query_as("DELETE FROM grc_access_nodes WHERE id = $1 RETURNING org_id, name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org, name) = row.ok_or(GrcError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_access_node.deleted")
            .org(org)
            .target("grc_access_node", id)
            .details(json!({ "name": name })),
    )
    .await?;
    Ok(())
}

/// An edge as given.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AccessEdgeInput)]
pub struct EdgeInput {
    pub org_id: Uuid,
    pub from_node: Uuid,
    pub to_node: Uuid,
    pub kind: EdgeKind,
    #[serde(default)]
    pub privilege: Option<Privilege>,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub used_scopes: Vec<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

async fn edge(conn: &mut PgConnection, id: Uuid) -> GrcResult<AccessEdge> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{EDGE} WHERE id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(GrcError::NotFound)
}

async fn check_edge(
    conn: &mut PgConnection,
    input: &EdgeInput,
) -> GrcResult<(Vec<String>, Vec<String>, Option<String>)> {
    if input.from_node == input.to_node {
        return Err(GrcError::invalid("toNode", "another node"));
    }
    let found: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM grc_access_nodes WHERE id IN ($1, $2) AND org_id = $3",
    )
    .bind(input.from_node)
    .bind(input.to_node)
    .bind(input.org_id)
    .fetch_one(&mut *conn)
    .await?;
    if found != 2 {
        return Err(GrcError::invalid(
            "fromNode",
            "nodes of the organization's map",
        ));
    }
    Ok((
        scopes("scopes", &input.scopes)?,
        scopes("usedScopes", &input.used_scopes)?,
        text("notes", input.notes.as_deref(), 2_000)?,
    ))
}

fn duplicate(e: sqlx::Error) -> GrcError {
    match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            GrcError::Conflict("those nodes already have an edge of this kind".into())
        }
        e => e.into(),
    }
}

pub async fn create_edge(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &EdgeInput,
) -> GrcResult<AccessEdge> {
    let (s, used, notes) = check_edge(&mut *conn, input).await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM grc_access_edges WHERE org_id = $1")
        .bind(input.org_id)
        .fetch_one(&mut *conn)
        .await?;
    if count >= MAX_EDGES {
        return Err(GrcError::Conflict(format!(
            "an organization's access map holds at most {MAX_EDGES} edges"
        )));
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_access_edges (id, org_id, from_node, to_node, kind, privilege, scopes, used_scopes, notes, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(input.from_node)
    .bind(input.to_node)
    .bind(input.kind)
    .bind(input.privilege)
    .bind(&s)
    .bind(&used)
    .bind(&notes)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await
    .map_err(duplicate)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_access_edge.created")
            .org(input.org_id)
            .target("grc_access_edge", id)
            .details(
                json!({ "from": input.from_node, "to": input.to_node, "kind": input.kind,
                "privilege": input.privilege }),
            ),
    )
    .await?;
    edge(conn, id).await
}

pub async fn update_edge(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &EdgeInput,
) -> GrcResult<AccessEdge> {
    let org = edge_org_of(&mut *conn, id)
        .await?
        .ok_or(GrcError::NotFound)?;
    if org != input.org_id {
        return Err(GrcError::invalid(
            "orgId",
            "an edge stays with its organization",
        ));
    }
    let (s, used, notes) = check_edge(&mut *conn, input).await?;
    // Edited by hand: the next import leaves it alone.
    sqlx::query(
        "UPDATE grc_access_edges SET from_node = $2, to_node = $3, kind = $4, privilege = $5, scopes = $6, \
            used_scopes = $7, notes = $8, imported = false, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(input.from_node)
    .bind(input.to_node)
    .bind(input.kind)
    .bind(input.privilege)
    .bind(&s)
    .bind(&used)
    .bind(&notes)
    .execute(&mut *conn)
    .await
    .map_err(duplicate)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_access_edge.updated")
            .org(org)
            .target("grc_access_edge", id)
            .details(
                json!({ "from": input.from_node, "to": input.to_node, "kind": input.kind,
                "privilege": input.privilege }),
            ),
    )
    .await?;
    edge(conn, id).await
}

pub async fn delete_edge(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> GrcResult<()> {
    let row: Option<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "DELETE FROM grc_access_edges WHERE id = $1 RETURNING org_id, from_node, to_node",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (org, from, to) = row.ok_or(GrcError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_access_edge.deleted")
            .org(org)
            .target("grc_access_edge", id)
            .details(json!({ "from": from, "to": to })),
    )
    .await?;
    Ok(())
}

/// The instance's scoring weights: the defaults with its overrides.
pub async fn weights(conn: &mut PgConnection) -> GrcResult<Weights> {
    let stored: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT weights FROM grc_access_scoring")
            .fetch_optional(conn)
            .await?;
    Ok(match stored {
        Some(serde_json::Value::Object(m)) => Weights::with_overrides(&m),
        _ => Weights::default(),
    })
}

/// One scoring weight, as shown and kept.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessWeight)]
pub struct Weight {
    #[serde(flatten)]
    pub info: WeightInfo,
    /// The points it gives here.
    pub points: u8,
}

/// The instance's scoring weights (Compliance → Access Map → Scoring).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessScoring)]
pub struct Scoring {
    pub weights: Vec<Weight>,
    /// How many differ from the defaults.
    pub changed: usize,
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
    pub updated_by_name: Option<String>,
}

/// Weights to keep, by key: those left out get their defaults.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AccessScoringInput)]
pub struct ScoringInput {
    #[serde(default)]
    pub weights: std::collections::BTreeMap<String, u8>,
}

pub async fn scoring(conn: &mut PgConnection) -> GrcResult<Scoring> {
    let w = weights(&mut *conn).await?;
    let meta: Option<(OffsetDateTime, Option<String>)> = sqlx::query_as(
        "SELECT s.updated_at, u.display_name FROM grc_access_scoring s \
           LEFT JOIN users u ON u.id = s.updated_by WHERE s.updated_by IS NOT NULL",
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(Scoring {
        weights: Weights::FIELDS
            .iter()
            .map(|f| Weight {
                info: *f,
                points: w.get(f.key).unwrap_or(f.default),
            })
            .collect(),
        changed: w.overrides().len(),
        updated_at: meta.as_ref().map(|m| m.0),
        updated_by_name: meta.and_then(|m| m.1),
    })
}

/// Keeps the instance's scoring weights. The caller has checked
/// `grc:manage`.
pub async fn save_scoring(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &ScoringInput,
) -> GrcResult<Scoring> {
    let mut w = Weights::default();
    for (key, points) in &input.weights {
        if *points > 100 {
            return Err(GrcError::invalid(
                "weights",
                format!("{key}: 0 to 100 points"),
            ));
        }
        if !w.set(key, *points) {
            return Err(GrcError::invalid(
                "weights",
                format!("{key} isn't a scoring weight"),
            ));
        }
    }
    let overrides = w.overrides();
    sqlx::query(
        "INSERT INTO grc_access_scoring (id, weights, updated_by, updated_at) VALUES (true, $1, $2, now()) \
         ON CONFLICT (id) DO UPDATE SET weights = EXCLUDED.weights, updated_by = EXCLUDED.updated_by, \
            updated_at = now()",
    )
    .bind(serde_json::Value::Object(overrides.clone()))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_access_scoring.updated").details(json!({ "overrides": overrides })),
    )
    .await?;
    scoring(conn).await
}

/// A 1-to-5 level for `x` against rising thresholds.
fn level(x: f64, thresholds: [f64; 4]) -> u8 {
    1 + u8::try_from(thresholds.iter().filter(|t| x >= **t).count()).unwrap_or(4)
}

/// A risk about `node`, from what the analysis found (ADR-160 § Risks):
/// its score's factors, what its compromise reaches, and the escalation
/// paths it's on. Likelihood follows the score's band, impact what a
/// compromise of it takes.
#[must_use]
pub fn risk_draft(
    node: &AccessNode,
    simulation: &Simulation,
    escalations: &[Escalation],
    nodes: &[AccessNode],
) -> RiskDraft {
    use std::fmt::Write as _;
    let name = |id: Uuid| {
        nodes
            .iter()
            .find(|n| n.id == id)
            .map_or("Unknown", |n| n.name.as_str())
    };
    let mut d = format!(
        "From the access map: {} ({}), risk score {} of 100 ({}).\n",
        node.name,
        node.kind.label(),
        node.score.value,
        match node.score.band {
            analysis::Band::Low => "low",
            analysis::Band::Medium => "medium",
            analysis::Band::High => "high",
            analysis::Band::Critical => "critical",
        }
    );
    if !node.score.factors.is_empty() {
        d.push_str("\nWhy it scores this:\n");
        for f in &node.score.factors {
            let _ = writeln!(d, "- {} (+{})", f.label, f.points);
        }
    }
    let _ = write!(
        d,
        "\nIf it's compromised, it reaches {} nodes and controls {} (impact {:.1}). \
         Out-degree {}, in-degree {}.\n",
        simulation.reached.len(),
        simulation.controlled,
        simulation.impact,
        node.hub.out_degree,
        node.hub.in_degree,
    );
    let controlled: Vec<&str> = simulation
        .reached
        .iter()
        .filter(|r| r.gained == analysis::Gained::Control)
        .take(10)
        .map(|r| name(r.node_id))
        .collect();
    if !controlled.is_empty() {
        let _ = writeln!(d, "Controlled: {}.", controlled.join(", "));
    }
    if !escalations.is_empty() {
        d.push_str("\nPrivilege escalation paths through it:\n");
        for e in escalations.iter().take(10) {
            let mut path = vec![name(e.path.first().map_or(e.from, |s| s.from))];
            path.extend(e.path.iter().map(|s| name(s.to)));
            let _ = writeln!(d, "- {} ({})", path.join(" → "), e.to_privilege.label());
        }
    }
    let likelihood = match node.score.band {
        analysis::Band::Low => 2,
        analysis::Band::Medium => 3,
        analysis::Band::High => 4,
        analysis::Band::Critical => 5,
    };
    let impact = level(
        simulation.impact.max(analysis::value(node)),
        [2.0, 5.0, 10.0, 20.0],
    );
    RiskDraft {
        title: format!("Compromise of {}", node.name)
            .chars()
            .take(300)
            .collect(),
        description: d.chars().take(10_000).collect(),
        likelihood,
        impact,
    }
}
