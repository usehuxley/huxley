//! Scoring and graph analysis of an access map (ADR-160): node and edge
//! risk scores with their reasons, compromise simulation, hub (out-degree)
//! ranking and privilege-escalation paths. Pure: no database.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

use serde::Serialize;
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use super::{
    AccessEdge, AccessNode, AuthMechanism, Classification, CredentialStorage, Criticality,
    EdgeKind, Mfa, NodeKind, NodeStatus, Privilege, Tenancy,
};

/// A score's band.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = AccessScoreBand)]
pub enum Band {
    #[default]
    Low,
    Medium,
    High,
    Critical,
}

impl Band {
    #[must_use]
    pub fn of(value: u8) -> Self {
        match value {
            0..=24 => Self::Low,
            25..=49 => Self::Medium,
            50..=74 => Self::High,
            _ => Self::Critical,
        }
    }
}

/// One reason a score is what it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessScoreFactor)]
pub struct Factor {
    /// Stable key (`auth_mechanism`, `privilege`, `tenancy`, …).
    pub key: String,
    pub label: String,
    pub points: u8,
}

/// A risk score, 0 to 100, and why.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessScore)]
pub struct Score {
    pub value: u8,
    pub band: Band,
    pub factors: Vec<Factor>,
}

impl Score {
    fn from_factors(mut factors: Vec<Factor>) -> Self {
        factors.sort_by_key(|f| std::cmp::Reverse(f.points));
        let total: u32 = factors.iter().map(|f| u32::from(f.points)).sum();
        let value = u8::try_from(total.min(100)).unwrap_or(100);
        Self {
            value,
            band: Band::of(value),
            factors,
        }
    }
}

fn factor(out: &mut Vec<Factor>, key: &str, label: impl Into<String>, points: u8) {
    if points > 0 {
        out.push(Factor {
            key: key.to_owned(),
            label: label.into(),
            points,
        });
    }
}

/// Points, capped at 100 (one factor can't be more than a score).
fn points(n: u32) -> u8 {
    u8::try_from(n.min(100)).unwrap_or(100)
}

/// One scoring weight: its key, where it's shown, and its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessWeightInfo)]
pub struct WeightInfo {
    pub key: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub default: u8,
}

macro_rules! weights {
    ($($group:literal { $($field:ident = $default:literal : $label:literal),+ $(,)? })+) => {
        /// The points each factor of a score gives (ADR-160 § Scores):
        /// the defaults below, or the instance's own (Compliance → Access
        /// Map → Scoring), each 0 to 100.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct Weights {
            $($(pub $field: u8,)+)+
        }

        impl Default for Weights {
            fn default() -> Self {
                Self { $($($field: $default,)+)+ }
            }
        }

        impl Weights {
            /// Every weight, in the order shown.
            pub const FIELDS: &[WeightInfo] = &[
                $($(WeightInfo { key: stringify!($field), group: $group, label: $label, default: $default },)+)+
            ];

            /// The weight called `key`.
            #[must_use]
            pub fn get(&self, key: &str) -> Option<u8> {
                match key {
                    $($(stringify!($field) => Some(self.$field),)+)+
                    _ => None,
                }
            }

            /// Sets the weight called `key` (capped at 100); false when
            /// there's no such weight.
            pub fn set(&mut self, key: &str, points: u8) -> bool {
                let points = points.min(100);
                match key {
                    $($(stringify!($field) => self.$field = points,)+)+
                    _ => return false,
                }
                true
            }
        }
    };
}

weights! {
    "Auth Mechanism" {
        auth_static_secret = 15: "Static secret (password, API key, basic auth, bearer token)",
        auth_service_account = 12: "Service account",
        auth_app_only = 10: "App-only OAuth grant",
        auth_unknown = 10: "Auth mechanism unknown or not recorded",
        auth_key_file = 8: "Key file (SSH key, certificate)",
        auth_agent_key = 8: "Agent key not bound to hardware",
        auth_interactive = 5: "Delegated OAuth, SAML or OIDC app",
    }
    "Privilege" {
        privilege_owner = 25: "Owner or global admin",
        privilege_admin = 20: "Admin",
        privilege_write = 10: "Write",
        privilege_read = 3: "Read",
    }
    "Tenancy" {
        tenancy_msp_wide = 20: "Reaches every client (MSP-wide)",
        tenancy_multi_tenant = 10: "Multi-tenant app",
    }
    "Credential" {
        storage_local_device = 12: "Kept on a device",
        storage_unknown = 10: "Storage unknown or not recorded",
        storage_vendor = 6: "Kept by the vendor",
        storage_huxley = 2: "Sealed in Huxley",
        rotation_missing = 8: "No rotation interval",
        rotation_overdue = 8: "Rotation overdue",
        rotation_unrecorded = 4: "Last rotation not recorded",
        lifetime_over_year = 5: "Lives over a year",
        expired = 5: "Past its expiry date",
    }
    "Sign-In" {
        mfa_not_enforced = 12: "MFA not enforced",
        mfa_unknown = 6: "MFA not known",
        admin_consent = 5: "Admin consent for the whole tenant",
    }
    "Exposure" {
        unused_scope = 2: "Each granted scope not used",
        unused_scope_max = 10: "Most for unused scopes",
        data_restricted = 15: "Reaches restricted data",
        data_confidential = 10: "Reaches confidential data",
        data_internal = 3: "Reaches internal data",
        internet_exposed = 8: "Exposed to the internet",
        no_owner = 5: "No owner",
        stale = 5: "Not used in 90 days but still active",
    }
    "Edges" {
        edge_control = 30: "Full control (can act as, stores credential for, federates)",
        edge_eligible_mfa = 22: "Full control once activated, with MFA (a PIM-eligible role or group)",
        edge_eligible_approval = 15: "Full control once someone approves (a PIM-eligible role or group)",
        edge_owner = 40: "Owner access",
        edge_admin = 30: "Admin access",
        edge_write = 15: "Write access, or not recorded",
        edge_read = 5: "Read access",
        edge_target_value = 3: "Per point of the target's value (1 to 8)",
        edge_source_share = 25: "Percent of the source node's score",
    }
}

impl Weights {
    /// The defaults with `overrides` (by key) applied; unknown keys and
    /// values that aren't 0 to 100 are ignored.
    #[must_use]
    pub fn with_overrides(overrides: &serde_json::Map<String, serde_json::Value>) -> Self {
        let mut w = Self::default();
        for (k, v) in overrides {
            if let Some(p) = v
                .as_u64()
                .and_then(|p| u8::try_from(p).ok())
                .filter(|p| *p <= 100)
            {
                w.set(k, p);
            }
        }
        w
    }

    /// The weights that differ from the defaults, by key.
    #[must_use]
    pub fn overrides(&self) -> serde_json::Map<String, serde_json::Value> {
        let d = Self::default();
        Self::FIELDS
            .iter()
            .filter(|f| self.get(f.key) != d.get(f.key))
            .map(|f| (f.key.to_owned(), self.get(f.key).unwrap_or_default().into()))
            .collect()
    }

    /// Points for `n` unused scopes.
    fn unused_points(&self, n: usize) -> u8 {
        let n = u32::try_from(n).unwrap_or(u32::MAX);
        points(
            n.saturating_mul(u32::from(self.unused_scope))
                .min(u32::from(self.unused_scope_max)),
        )
    }
}

/// Auth mechanisms whose credential is a secret someone can copy.
fn is_secret(m: AuthMechanism) -> bool {
    matches!(
        m,
        AuthMechanism::ApiKey
            | AuthMechanism::Basic
            | AuthMechanism::BearerToken
            | AuthMechanism::Password
            | AuthMechanism::ServiceAccount
            | AuthMechanism::OauthAppOnly
            | AuthMechanism::Certificate
            | AuthMechanism::SshKey
    )
}

/// Kinds that hold a credential of their own.
fn holds_credential(kind: NodeKind) -> bool {
    matches!(kind, NodeKind::Connection | NodeKind::Agent)
}

/// A node's own risk score (ADR-160 § Node risk score).
#[must_use]
#[allow(clippy::too_many_lines)] // one block per attribute
pub fn score_node(n: &AccessNode, now: OffsetDateTime, w: &Weights) -> Score {
    let mut f = Vec::new();
    let today = now.date();
    match n.auth_mechanism {
        Some(
            m @ (AuthMechanism::Password
            | AuthMechanism::ApiKey
            | AuthMechanism::Basic
            | AuthMechanism::BearerToken),
        ) => {
            factor(
                &mut f,
                "auth_mechanism",
                format!("Static secret ({})", m.label()),
                w.auth_static_secret,
            );
        }
        Some(AuthMechanism::ServiceAccount) => {
            factor(
                &mut f,
                "auth_mechanism",
                "Service account",
                w.auth_service_account,
            );
        }
        Some(AuthMechanism::OauthAppOnly) => factor(
            &mut f,
            "auth_mechanism",
            "App-only OAuth grant (no user in the loop)",
            w.auth_app_only,
        ),
        Some(AuthMechanism::Unknown) => {
            factor(
                &mut f,
                "auth_mechanism",
                "Auth mechanism unknown",
                w.auth_unknown,
            );
        }
        Some(m @ (AuthMechanism::SshKey | AuthMechanism::Certificate)) => {
            factor(
                &mut f,
                "auth_mechanism",
                format!("Key file ({})", m.label()),
                w.auth_key_file,
            );
        }
        Some(AuthMechanism::AgentCertificate) => {
            if n.credential_storage != Some(CredentialStorage::HardwareBacked) {
                factor(
                    &mut f,
                    "auth_mechanism",
                    "Agent key not bound to hardware",
                    w.auth_agent_key,
                );
            }
        }
        Some(
            m @ (AuthMechanism::OauthDelegated | AuthMechanism::SamlApp | AuthMechanism::OidcApp),
        ) => {
            factor(&mut f, "auth_mechanism", m.label(), w.auth_interactive);
        }
        Some(AuthMechanism::None) => {}
        None => {
            if matches!(
                n.kind,
                NodeKind::Connection | NodeKind::App | NodeKind::Identity | NodeKind::Agent
            ) {
                factor(
                    &mut f,
                    "auth_mechanism",
                    "Auth mechanism not recorded",
                    w.auth_unknown,
                );
            }
        }
    }
    match n.privilege {
        Some(Privilege::Owner) => factor(
            &mut f,
            "privilege",
            "Owner or global admin",
            w.privilege_owner,
        ),
        Some(Privilege::Admin) => factor(&mut f, "privilege", "Admin privilege", w.privilege_admin),
        Some(Privilege::Write) => factor(&mut f, "privilege", "Write access", w.privilege_write),
        Some(Privilege::Read) => factor(&mut f, "privilege", "Read access", w.privilege_read),
        Some(Privilege::None) | None => {}
    }
    match n.tenancy {
        Some(Tenancy::MspWide) => factor(
            &mut f,
            "tenancy",
            "Reaches every client (MSP-wide)",
            w.tenancy_msp_wide,
        ),
        Some(Tenancy::MultiTenant) => factor(
            &mut f,
            "tenancy",
            "Multi-tenant app",
            w.tenancy_multi_tenant,
        ),
        Some(Tenancy::SingleClient) | None => {}
    }
    match n.credential_storage {
        Some(CredentialStorage::LocalDevice) => {
            factor(
                &mut f,
                "credential_storage",
                "Credential kept on a device",
                w.storage_local_device,
            );
        }
        Some(CredentialStorage::Unknown) => {
            factor(
                &mut f,
                "credential_storage",
                "Credential storage unknown",
                w.storage_unknown,
            );
        }
        Some(CredentialStorage::Vendor) => {
            factor(
                &mut f,
                "credential_storage",
                "Credential kept by the vendor",
                w.storage_vendor,
            );
        }
        Some(CredentialStorage::HuxleyVault | CredentialStorage::HuxleyConnection) => factor(
            &mut f,
            "credential_storage",
            "Credential sealed in Huxley",
            w.storage_huxley,
        ),
        Some(CredentialStorage::HardwareBacked | CredentialStorage::None) => {}
        None => {
            if holds_credential(n.kind) {
                factor(
                    &mut f,
                    "credential_storage",
                    "Credential storage not recorded",
                    w.storage_unknown,
                );
            }
        }
    }
    if n.auth_mechanism.is_some_and(is_secret) {
        match (n.rotation_days, n.last_rotated_on) {
            (None, _) => factor(
                &mut f,
                "rotation",
                "No rotation interval",
                w.rotation_missing,
            ),
            (Some(days), Some(on)) if on + Duration::days(i64::from(days)) < today => {
                factor(&mut f, "rotation", "Rotation overdue", w.rotation_overdue);
            }
            (Some(_), None) => factor(
                &mut f,
                "rotation",
                "Last rotation not recorded",
                w.rotation_unrecorded,
            ),
            (Some(_), Some(_)) => {}
        }
        if n.credential_lifetime_days.is_some_and(|d| d > 365) {
            factor(
                &mut f,
                "lifetime",
                "Credential lives over a year",
                w.lifetime_over_year,
            );
        }
        if n.credential_expires_on.is_some_and(|d| d < today) {
            factor(
                &mut f,
                "expired",
                "Credential past its expiry date",
                w.expired,
            );
        }
    }
    if matches!(n.kind, NodeKind::Identity | NodeKind::App) {
        match n.mfa {
            Some(Mfa::NotEnforced) => factor(&mut f, "mfa", "MFA not enforced", w.mfa_not_enforced),
            Some(Mfa::Unknown) | None => factor(&mut f, "mfa", "MFA not known", w.mfa_unknown),
            Some(Mfa::Enforced | Mfa::ConditionalAccess | Mfa::NotApplicable) => {}
        }
    }
    if n.admin_consent {
        factor(
            &mut f,
            "admin_consent",
            "Admin consent for the whole tenant",
            w.admin_consent,
        );
    }
    let unused = unused(&n.granted_scopes, &n.used_scopes);
    if unused > 0 {
        factor(
            &mut f,
            "over_privilege",
            format!("{unused} granted scope{} not used", plural(unused)),
            w.unused_points(unused),
        );
    }
    match n.data_classification {
        Some(Classification::Restricted) => {
            factor(
                &mut f,
                "data_classification",
                "Reaches restricted data",
                w.data_restricted,
            );
        }
        Some(Classification::Confidential) => factor(
            &mut f,
            "data_classification",
            "Reaches confidential data",
            w.data_confidential,
        ),
        Some(Classification::Internal) => {
            factor(
                &mut f,
                "data_classification",
                "Reaches internal data",
                w.data_internal,
            );
        }
        Some(Classification::Public | Classification::None) | None => {}
    }
    if n.internet_exposed {
        factor(
            &mut f,
            "internet_exposed",
            "Exposed to the internet",
            w.internet_exposed,
        );
    }
    if n.owner_id.is_none() {
        factor(&mut f, "owner", "No owner", w.no_owner);
    }
    if n.status == NodeStatus::Active
        && n.last_used_at.is_some_and(|t| now - t > Duration::days(90))
    {
        factor(
            &mut f,
            "stale",
            "Not used in 90 days but still active",
            w.stale,
        );
    }
    Score::from_factors(f)
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// Granted scopes not in `used` (0 when nothing is known to be used).
fn unused(granted: &[String], used: &[String]) -> usize {
    if used.is_empty() {
        return 0;
    }
    granted
        .iter()
        .filter(|g| !used.iter().any(|u| u.eq_ignore_ascii_case(g)))
        .count()
}

/// A node's value as a target (ADR-160): the largest of its criticality,
/// data classification and privilege.
#[must_use]
pub fn value(n: &AccessNode) -> f64 {
    let c = match n.criticality {
        Some(Criticality::Critical) => 8.0,
        Some(Criticality::High) => 4.0,
        Some(Criticality::Medium) => 2.0,
        Some(Criticality::Low) | None => 1.0,
    };
    let d = match n.data_classification {
        Some(Classification::Restricted) => 8.0,
        Some(Classification::Confidential) => 4.0,
        Some(Classification::Internal) => 2.0,
        _ => 1.0,
    };
    let p = match n.privilege {
        Some(Privilege::Owner) => 8.0,
        Some(Privilege::Admin) => 4.0,
        _ => 1.0,
    };
    f64::max(c, f64::max(d, p))
}

/// An edge's risk score (ADR-160 § Edge risk score).
#[must_use]
pub fn score_edge(
    e: &AccessEdge,
    from: &AccessNode,
    to: &AccessNode,
    from_score: u8,
    w: &Weights,
) -> Score {
    let mut f = Vec::new();
    match e.kind {
        EdgeKind::CanActAs | EdgeKind::StoresCredentialFor | EdgeKind::Federates => {
            // An eligible role is the holder's to activate (sc-422): scored
            // as held, unless activating it needs approval, or MFA (sc-429).
            let activation = e.activation.as_ref().filter(|_| e.eligible);
            let (why, points) = match activation {
                Some(a) if a.approval => (
                    "Full control of the target, once someone approves activating it (eligible)",
                    w.edge_eligible_approval,
                ),
                Some(a) if a.strong_auth() => (
                    "Full control of the target, once activated with MFA (eligible)",
                    w.edge_eligible_mfa,
                ),
                _ if e.eligible => (
                    "Full control of the target, once activated (eligible)",
                    w.edge_control,
                ),
                _ => ("Full control of the target", w.edge_control),
            };
            factor(&mut f, "privilege", why, points);
        }
        EdgeKind::HasScopeOn | EdgeKind::RunsOn => match e.privilege {
            Some(Privilege::Owner) => factor(&mut f, "privilege", "Owner access", w.edge_owner),
            Some(Privilege::Admin) => factor(&mut f, "privilege", "Admin access", w.edge_admin),
            Some(Privilege::Write) => factor(&mut f, "privilege", "Write access", w.edge_write),
            None => factor(
                &mut f,
                "privilege",
                "Access not recorded (taken as write)",
                w.edge_write,
            ),
            Some(Privilege::Read) => factor(&mut f, "privilege", "Read access", w.edge_read),
            Some(Privilege::None) => {}
        },
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 1 to 8
    let target = points((value(to) as u32) * u32::from(w.edge_target_value));
    factor(
        &mut f,
        "target_value",
        format!("Target value ({})", to.name),
        target,
    );
    let unused = unused(&e.scopes, &e.used_scopes);
    if unused > 0 {
        factor(
            &mut f,
            "over_privilege",
            format!("{unused} granted scope{} not used", plural(unused)),
            w.unused_points(unused),
        );
    }
    factor(
        &mut f,
        "source_risk",
        format!("From {} (score {from_score})", from.name),
        points(u32::from(from_score) * u32::from(w.edge_source_share) / 100),
    );
    Score::from_factors(f)
}

/// What a compromise gets of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = AccessGained)]
pub enum Gained {
    /// Its data can be read.
    Read,
    /// Its data can be changed.
    Write,
    /// It's controlled: whatever it can reach is reached too.
    Control,
}

impl Gained {
    fn weight(self) -> f64 {
        match self {
            Self::Read => 0.5,
            Self::Write => 0.75,
            Self::Control => 1.0,
        }
    }
}

/// One step of a compromise path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessPathStep)]
pub struct PathStep {
    pub edge_id: Uuid,
    pub kind: EdgeKind,
    pub from: Uuid,
    pub to: Uuid,
    /// The edge was followed backwards: the system controls what runs on it.
    pub reverse: bool,
    pub gained: Gained,
}

/// A node a compromise reaches, and the cheapest way there.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessReached)]
pub struct Reached {
    pub node_id: Uuid,
    pub gained: Gained,
    /// Steps from a compromised node.
    pub depth: usize,
    /// Effort (1 a step, more past sealed credentials and MFA).
    pub cost: u32,
    pub path: Vec<PathStep>,
}

/// What a compromise of some nodes reaches.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessSimulation)]
pub struct Simulation {
    pub compromised: Vec<Uuid>,
    /// Reached nodes (not the compromised ones), controlled first, cheapest first.
    pub reached: Vec<Reached>,
    pub controlled: usize,
    /// Reached with read or write access only.
    pub exposed: usize,
    /// The sum of reached nodes' values, weighted by what was gained.
    pub impact: f64,
}

/// A node's place in the graph (ADR-160 § Hub analysis).
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessHub)]
pub struct Hub {
    pub node_id: Uuid,
    /// Compromise edges leaving it.
    pub out_degree: usize,
    /// The values of the nodes those edges reach, weighted by what they give.
    pub weighted_out_degree: f64,
    /// Compromise edges arriving at it.
    pub in_degree: usize,
    /// Nodes a compromise of it alone reaches, and controls.
    pub reached: usize,
    pub controlled: usize,
    pub impact: f64,
}

/// A path from a low-privilege node to control of a high-privilege one.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessEscalation)]
pub struct Escalation {
    pub from: Uuid,
    pub to: Uuid,
    pub from_privilege: Option<Privilege>,
    pub to_privilege: Privilege,
    pub cost: u32,
    pub path: Vec<PathStep>,
}

/// A node reached without control: what was gained, the cost, the hops,
/// the controlled node it was reached from, and the step.
type Exposed = (Gained, u32, usize, usize, Step);

#[derive(Debug, Clone, Copy)]
struct Step {
    to: usize,
    edge: usize,
    reverse: bool,
    gained: Gained,
    cost: u32,
}

/// The map as a compromise graph: for each node, what compromising it gives.
#[derive(Debug)]
pub struct Graph<'a> {
    nodes: &'a [AccessNode],
    edges: &'a [AccessEdge],
    index: HashMap<Uuid, usize>,
    out: Vec<Vec<Step>>,
    in_degree: Vec<usize>,
}

fn rank(p: Option<Privilege>) -> u8 {
    match p {
        None | Some(Privilege::None) => 0,
        Some(Privilege::Read) => 1,
        Some(Privilege::Write) => 2,
        Some(Privilege::Admin) => 3,
        Some(Privilege::Owner) => 4,
    }
}

fn gained_by(p: Option<Privilege>, unset: Gained) -> Option<Gained> {
    match p {
        Some(Privilege::Owner | Privilege::Admin) => Some(Gained::Control),
        Some(Privilege::Write) => Some(Gained::Write),
        Some(Privilege::Read) => Some(Gained::Read),
        Some(Privilege::None) => None,
        None => Some(unset),
    }
}

/// The extra effort of a step that takes a sealed credential, or acts as
/// an identity behind MFA; or activates an eligible role or group that
/// needs approval (2) or MFA (1) to activate (sc-429).
fn hardness(e: &AccessEdge, to: &AccessNode) -> u32 {
    let kind = e.kind;
    let activation = match e.activation.as_ref().filter(|_| e.eligible) {
        Some(a) if a.approval => 2,
        Some(a) if a.strong_auth() => 1,
        _ => 0,
    };
    let sealed = matches!(
        to.credential_storage,
        Some(
            CredentialStorage::HuxleyVault
                | CredentialStorage::HuxleyConnection
                | CredentialStorage::HardwareBacked
        )
    );
    let mfa = matches!(to.mfa, Some(Mfa::Enforced | Mfa::ConditionalAccess));
    activation
        + match kind {
            EdgeKind::StoresCredentialFor if sealed => 1,
            EdgeKind::CanActAs if mfa => 1,
            _ => 0,
        }
}

impl<'a> Graph<'a> {
    /// Builds the compromise graph. Edges to or from nodes not given, and
    /// disabled nodes, are left out.
    #[must_use]
    pub fn new(nodes: &'a [AccessNode], edges: &'a [AccessEdge]) -> Self {
        let index: HashMap<Uuid, usize> =
            nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
        let mut out = vec![Vec::new(); nodes.len()];
        let mut in_degree = vec![0; nodes.len()];
        let active = |i: usize| nodes[i].status == NodeStatus::Active;
        for (ei, e) in edges.iter().enumerate() {
            let (Some(&a), Some(&b)) = (index.get(&e.from_node), index.get(&e.to_node)) else {
                continue;
            };
            if a == b || !active(a) || !active(b) {
                continue;
            }
            let forward = match e.kind {
                EdgeKind::CanActAs | EdgeKind::StoresCredentialFor | EdgeKind::Federates => {
                    Some(Gained::Control)
                }
                EdgeKind::HasScopeOn => gained_by(e.privilege, Gained::Write),
                // An agent of unknown ceiling only reads inventory.
                EdgeKind::RunsOn => gained_by(e.privilege, Gained::Read),
            };
            if let Some(gained) = forward {
                out[a].push(Step {
                    to: b,
                    edge: ei,
                    reverse: false,
                    gained,
                    cost: 1 + hardness(e, &nodes[b]),
                });
                in_degree[b] += 1;
            }
            if e.kind == EdgeKind::RunsOn {
                out[b].push(Step {
                    to: a,
                    edge: ei,
                    reverse: true,
                    gained: Gained::Control,
                    cost: 1,
                });
                in_degree[a] += 1;
            }
        }
        Self {
            nodes,
            edges,
            index,
            out,
            in_degree,
        }
    }

    fn step(&self, from: usize, s: &Step) -> PathStep {
        let e = &self.edges[s.edge];
        PathStep {
            edge_id: e.id,
            kind: e.kind,
            from: self.nodes[from].id,
            to: self.nodes[s.to].id,
            reverse: s.reverse,
            gained: s.gained,
        }
    }

    /// What compromising `sources` reaches: a shortest-path search that
    /// only goes on from controlled nodes.
    #[must_use]
    pub fn simulate(&self, sources: &[Uuid]) -> Simulation {
        let starts: Vec<usize> = sources
            .iter()
            .filter_map(|id| self.index.get(id).copied())
            .filter(|&i| self.nodes[i].status == NodeStatus::Active)
            .collect();
        let n = self.nodes.len();
        // Controlled: cost, hops, and the step that got there.
        let mut dist: Vec<Option<(u32, usize)>> = vec![None; n];
        let mut pred: Vec<Option<(usize, Step)>> = vec![None; n];
        // Reached without control: the best (gained, cost, from, step).
        let mut exposed: Vec<Option<Exposed>> = vec![None; n];
        let mut heap = BinaryHeap::new();
        for &s in &starts {
            dist[s] = Some((0, 0));
            heap.push(Entry { cost: 0, node: s });
        }
        while let Some(Entry { cost, node }) = heap.pop() {
            let Some((best, hops)) = dist[node] else {
                continue;
            };
            if cost > best {
                continue;
            }
            for s in &self.out[node] {
                let c = cost + s.cost;
                if s.gained == Gained::Control {
                    if dist[s.to].is_none_or(|(d, _)| c < d) {
                        dist[s.to] = Some((c, hops + 1));
                        pred[s.to] = Some((node, *s));
                        heap.push(Entry {
                            cost: c,
                            node: s.to,
                        });
                    }
                } else {
                    let better = exposed[s.to]
                        .is_none_or(|(g, d, ..)| s.gained > g || (s.gained == g && c < d));
                    if better {
                        exposed[s.to] = Some((s.gained, c, hops + 1, node, *s));
                    }
                }
            }
        }
        let path_to = |mut at: usize| {
            let mut steps = Vec::new();
            while let Some((p, s)) = pred[at] {
                steps.push(self.step(p, &s));
                at = p;
            }
            steps.reverse();
            steps
        };
        let mut reached = Vec::new();
        for i in 0..n {
            if starts.contains(&i) {
                continue;
            }
            if let Some((cost, depth)) = dist[i] {
                reached.push(Reached {
                    node_id: self.nodes[i].id,
                    gained: Gained::Control,
                    depth,
                    cost,
                    path: path_to(i),
                });
            } else if let Some((gained, cost, depth, from, s)) = exposed[i] {
                let mut path = path_to(from);
                path.push(self.step(from, &s));
                reached.push(Reached {
                    node_id: self.nodes[i].id,
                    gained,
                    depth,
                    cost,
                    path,
                });
            }
        }
        reached.sort_by(|a, b| {
            b.gained
                .cmp(&a.gained)
                .then(a.cost.cmp(&b.cost))
                .then_with(|| self.name(a.node_id).cmp(self.name(b.node_id)))
        });
        let controlled = reached
            .iter()
            .filter(|r| r.gained == Gained::Control)
            .count();
        let impact = reached
            .iter()
            .map(|r| value(&self.nodes[self.index[&r.node_id]]) * r.gained.weight())
            .sum();
        Simulation {
            compromised: starts.iter().map(|&i| self.nodes[i].id).collect(),
            exposed: reached.len() - controlled,
            controlled,
            reached,
            impact,
        }
    }

    fn name(&self, id: Uuid) -> &str {
        self.index
            .get(&id)
            .map_or("", |&i| self.nodes[i].name.as_str())
    }

    /// Every node's hub figures, and its simulation, by node.
    fn reach_all(&self) -> Vec<(Hub, Simulation)> {
        self.nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let sim = self.simulate(&[n.id]);
                let hub = Hub {
                    node_id: n.id,
                    out_degree: self.out[i].len(),
                    weighted_out_degree: self.out[i]
                        .iter()
                        .map(|s| value(&self.nodes[s.to]) * s.gained.weight())
                        .sum(),
                    in_degree: self.in_degree[i],
                    reached: sim.reached.len(),
                    controlled: sim.controlled,
                    impact: sim.impact,
                };
                (hub, sim)
            })
            .collect()
    }

    /// Hubs (most impact first) and privilege-escalation paths (the first
    /// `limit`).
    #[must_use]
    pub fn analyze(&self, limit: usize) -> (Vec<Hub>, Vec<Escalation>) {
        let all = self.reach_all();
        let mut escalations = Vec::new();
        for (i, (_, sim)) in all.iter().enumerate() {
            let source = &self.nodes[i];
            if source.status != NodeStatus::Active || rank(source.privilege) > 1 {
                continue;
            }
            let targets: Vec<&Reached> = sim
                .reached
                .iter()
                .filter(|r| {
                    r.gained == Gained::Control
                        && rank(self.nodes[self.index[&r.node_id]].privilege) >= 3
                })
                .collect();
            for t in &targets {
                let to = &self.nodes[self.index[&t.node_id]];
                let r = rank(to.privilege);
                // Already reported through a target at least as privileged.
                let through = t.path[..t.path.len() - 1].iter().any(|s| {
                    targets.iter().any(|o| {
                        o.node_id == s.to && rank(self.nodes[self.index[&o.node_id]].privilege) >= r
                    })
                });
                if through {
                    continue;
                }
                escalations.push(Escalation {
                    from: source.id,
                    to: to.id,
                    from_privilege: source.privilege,
                    to_privilege: to.privilege.unwrap_or(Privilege::Admin),
                    cost: t.cost,
                    path: t.path.clone(),
                });
            }
        }
        escalations.sort_by(|a, b| {
            let gain = |e: &Escalation| rank(Some(e.to_privilege)) - rank(e.from_privilege);
            gain(b)
                .cmp(&gain(a))
                .then(a.cost.cmp(&b.cost))
                .then_with(|| self.name(a.from).cmp(self.name(b.from)))
                .then_with(|| self.name(a.to).cmp(self.name(b.to)))
        });
        escalations.truncate(limit);
        let mut hubs: Vec<Hub> = all.into_iter().map(|(h, _)| h).collect();
        hubs.sort_by(|a, b| {
            b.impact
                .partial_cmp(&a.impact)
                .unwrap_or(Ordering::Equal)
                .then(
                    b.weighted_out_degree
                        .partial_cmp(&a.weighted_out_degree)
                        .unwrap_or(Ordering::Equal),
                )
                .then_with(|| self.name(a.node_id).cmp(self.name(b.node_id)))
        });
        (hubs, escalations)
    }
}

#[derive(PartialEq, Eq)]
struct Entry {
    cost: u32,
    node: usize,
}

impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        // A min-heap on cost.
        other.cost.cmp(&self.cost).then(other.node.cmp(&self.node))
    }
}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The privilege OAuth scopes most likely give (ADR-160 § Seeding, ranked
/// as sc-415 says): used when importing a connection or an identity
/// provider's grants.
///
/// Read-only scopes (`*.Read`, `*.Read.All`, `*.ReadBasic.All`,
/// `RoleManagement.Read.Directory`…) read, so a reporting app isn't scored
/// as an owner. Scopes that can change who holds what own the tenant:
/// `Directory.ReadWrite.All`, `Directory.AccessAsUser.All`,
/// `RoleManagement.ReadWrite.*`, `AppRoleAssignment.ReadWrite.All`,
/// `Application.ReadWrite.All`, `User.ReadWrite.All`, full access and full
/// control. Other `*.ReadWrite.All` and admin scopes administer; `write`,
/// `send`, `create`, `delete` write.
#[must_use]
pub fn privilege_from_scopes(scopes: &[String]) -> Option<Privilege> {
    // `.default` (Microsoft's "whatever was consented") says nothing.
    let known: Vec<String> = scopes
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.ends_with(".default") && s != "openid" && s != "offline_access")
        .collect();
    if known.is_empty() {
        return None;
    }
    let best = known
        .iter()
        .map(|l| google_privilege(l).unwrap_or_else(|| microsoft_privilege(l)))
        .max_by_key(|p| rank(Some(*p)))
        .unwrap_or(Privilege::Read);
    Some(best)
}

/// A Microsoft (or other non-Google) permission's privilege. A name another
/// API's is prefixed with (`Office 365 Exchange Online: full_access_as_app`)
/// isn't looked at: an API named "Admin Portal" doesn't make its scopes
/// admin ones.
fn microsoft_privilege(l: &str) -> Privilege {
    let l = l.rsplit_once(": ").map_or(l, |(_, scope)| scope).trim();
    // `Resource.Operation[.Constraint]`: the resource's name
    // (`DeviceManagementApps`, `AdministrativeUnit`) says nothing of what
    // may be done with it.
    let parts: Vec<&str> = match l.split_once('.') {
        Some((_, ops)) => ops.split(['.', '_', '-', '/']).collect(),
        None => l.split(['.', '_', '-', '/']).collect(),
    };
    let writes = parts.iter().any(|p| {
        p.contains("write")
            || p.contains("manage")
            || matches!(*p, "send" | "create" | "delete" | "full" | "accessasuser")
            || p.contains("fullcontrol")
    }) || l.contains("full_access");
    // Read-only: a `read…` part and nothing that changes anything.
    if !writes && parts.iter().any(|p| p.starts_with("read")) {
        return Privilege::Read;
    }
    let readwrite_all = l.ends_with("readwrite.all");
    let owns = l.starts_with("directory.")
        || (l.starts_with("rolemanagement.") && l.contains("readwrite"))
        || (readwrite_all
            && (l.starts_with("application.")
                || l.starts_with("approleassignment.")
                || l.starts_with("user.")))
        || l.contains("full_access")
        || l.contains("fullcontrol");
    if owns {
        Privilege::Owner
    } else if readwrite_all
        || parts
            .iter()
            .any(|p| p.starts_with("admin") || p.starts_with("manage"))
    {
        Privilege::Admin
    } else if writes {
        Privilege::Write
    } else {
        Privilege::Read
    }
}

/// A Google OAuth scope's privilege (`https://www.googleapis.com/auth/…`,
/// `https://mail.google.com/`): read-only and metadata ones read; Admin SDK
/// ones administer, except role management (it can make anyone a super
/// admin) and `cloud-platform`, which own; the rest (Gmail, Drive,
/// Calendar…) write. `None` for other scopes.
fn google_privilege(l: &str) -> Option<Privilege> {
    if l.trim_end_matches('/') == "https://mail.google.com" {
        return Some(Privilege::Write);
    }
    let rest = l.strip_prefix("https://www.googleapis.com/auth/")?;
    Some(
        if rest.contains("readonly")
            || rest.starts_with("userinfo.")
            || rest.ends_with(".metadata")
            || matches!(rest, "email" | "profile" | "openid")
        {
            Privilege::Read
        } else if rest == "cloud-platform" || rest.starts_with("admin.directory.rolemanagement") {
            Privilege::Owner
        } else if rest.starts_with("admin.") || rest.starts_with("apps.") {
            Privilege::Admin
        } else {
            Privilege::Write
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    const NOW: OffsetDateTime = datetime!(2026-12-28 12:00 UTC);

    fn node(name: &str, kind: NodeKind) -> AccessNode {
        AccessNode {
            id: Uuid::now_v7(),
            org_id: Uuid::nil(),
            kind,
            name: name.into(),
            description: None,
            auth_mechanism: None,
            privilege: None,
            granted_scopes: vec![],
            used_scopes: vec![],
            tenancy: None,
            credential_storage: None,
            credential_lifetime_days: None,
            rotation_days: None,
            last_rotated_on: None,
            credential_expires_on: None,
            mfa: None,
            admin_consent: false,
            data_classification: None,
            criticality: None,
            internet_exposed: false,
            owner_id: Some(Uuid::nil()),
            owner_name: None,
            vendor_id: None,
            asset_id: None,
            status: NodeStatus::Active,
            disabled_by_import: false,
            last_used_at: None,
            notes: None,
            source: super::super::Source::Manual,
            source_ref: None,
            external_id: None,
            provider_details: None,
            updated_at: NOW,
            score: Score::default(),
            hub: Hub::default(),
        }
    }

    fn edge(
        from: &AccessNode,
        to: &AccessNode,
        kind: EdgeKind,
        p: Option<Privilege>,
    ) -> AccessEdge {
        AccessEdge {
            id: Uuid::now_v7(),
            org_id: Uuid::nil(),
            from_node: from.id,
            to_node: to.id,
            kind,
            privilege: p,
            scopes: vec![],
            used_scopes: vec![],
            notes: None,
            imported: false,
            eligible: false,
            activation: None,
            stale: false,
            score: Score::default(),
        }
    }

    #[test]
    fn bands() {
        assert_eq!(Band::of(0), Band::Low);
        assert_eq!(Band::of(24), Band::Low);
        assert_eq!(Band::of(25), Band::Medium);
        assert_eq!(Band::of(50), Band::High);
        assert_eq!(Band::of(75), Band::Critical);
        assert_eq!(Band::of(100), Band::Critical);
    }

    #[test]
    fn an_msp_wide_api_key_scores_high_with_reasons() {
        let mut n = node("PSA API key", NodeKind::Connection);
        n.auth_mechanism = Some(AuthMechanism::ApiKey);
        n.privilege = Some(Privilege::Admin);
        n.tenancy = Some(Tenancy::MspWide);
        n.credential_storage = Some(CredentialStorage::HuxleyConnection);
        n.owner_id = None;
        let s = score_node(&n, NOW, &Weights::default());
        // 15 + 20 + 20 + 2 + 8 (no rotation) + 5 (no owner)
        assert_eq!(s.value, 70);
        assert_eq!(s.band, Band::High);
        let keys: Vec<&str> = s.factors.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys[0], "privilege"); // biggest first (20, tie keeps order)
        for k in [
            "auth_mechanism",
            "tenancy",
            "credential_storage",
            "rotation",
            "owner",
        ] {
            assert!(keys.contains(&k), "{k} in {keys:?}");
        }
    }

    #[test]
    fn a_well_kept_delegated_grant_scores_low() {
        let mut n = node("Mailbox reader", NodeKind::App);
        n.auth_mechanism = Some(AuthMechanism::OauthDelegated);
        n.privilege = Some(Privilege::Read);
        n.mfa = Some(Mfa::Enforced);
        let s = score_node(&n, NOW, &Weights::default());
        assert_eq!(s.value, 8);
        assert_eq!(s.band, Band::Low);
    }

    #[test]
    fn scores_are_capped_and_count_overprivilege_rotation_and_staleness() {
        let mut n = node("Everything", NodeKind::Identity);
        n.auth_mechanism = Some(AuthMechanism::Password);
        n.privilege = Some(Privilege::Owner);
        n.tenancy = Some(Tenancy::MspWide);
        n.credential_storage = Some(CredentialStorage::LocalDevice);
        n.rotation_days = Some(90);
        n.last_rotated_on = Some(time::macros::date!(2026 - 01 - 01));
        n.mfa = Some(Mfa::NotEnforced);
        n.granted_scopes = vec![
            "a".into(),
            "b".into(),
            "c".into(),
            "d".into(),
            "e".into(),
            "f".into(),
        ];
        n.used_scopes = vec!["A".into()];
        n.last_used_at = Some(datetime!(2026-06-01 0:00 UTC));
        let s = score_node(&n, NOW, &Weights::default());
        assert_eq!(s.value, 100);
        let over = s
            .factors
            .iter()
            .find(|f| f.key == "over_privilege")
            .unwrap();
        assert_eq!(over.points, 10); // 5 unused × 2
        assert!(
            s.factors
                .iter()
                .any(|f| f.key == "rotation" && f.label == "Rotation overdue")
        );
        assert!(s.factors.iter().any(|f| f.key == "stale"));
    }

    #[test]
    fn hardware_bound_agents_score_nothing_for_their_key() {
        let mut n = node("Laptop agent", NodeKind::Agent);
        n.auth_mechanism = Some(AuthMechanism::AgentCertificate);
        n.credential_storage = Some(CredentialStorage::HardwareBacked);
        assert_eq!(score_node(&n, NOW, &Weights::default()).value, 0);
        n.credential_storage = Some(CredentialStorage::LocalDevice);
        assert_eq!(score_node(&n, NOW, &Weights::default()).value, 20);
    }

    #[test]
    fn simulation_follows_control_and_stops_at_read_access() {
        let huxley = node("Huxley", NodeKind::System);
        let mut conn = node("Graph connection", NodeKind::Connection);
        conn.credential_storage = Some(CredentialStorage::HuxleyConnection);
        let mut tenant = node("Contoso tenant", NodeKind::Tenant);
        tenant.privilege = Some(Privilege::Owner);
        let mailbox = node("CEO mailbox", NodeKind::DataStore);
        let mut files = node("File share", NodeKind::DataStore);
        files.data_classification = Some(Classification::Restricted);
        let backup = node("Backups", NodeKind::DataStore);
        let nodes = vec![
            huxley.clone(),
            conn.clone(),
            tenant.clone(),
            mailbox.clone(),
            files.clone(),
            backup.clone(),
        ];
        let edges = vec![
            edge(&huxley, &conn, EdgeKind::StoresCredentialFor, None),
            edge(&conn, &tenant, EdgeKind::HasScopeOn, Some(Privilege::Admin)),
            edge(
                &tenant,
                &mailbox,
                EdgeKind::HasScopeOn,
                Some(Privilege::Owner),
            ),
            edge(&tenant, &files, EdgeKind::HasScopeOn, Some(Privilege::Read)),
            // Only through the read-only file share: not reached.
            edge(
                &files,
                &backup,
                EdgeKind::HasScopeOn,
                Some(Privilege::Admin),
            ),
        ];
        let g = Graph::new(&nodes, &edges);
        let sim = g.simulate(&[huxley.id]);
        assert_eq!(sim.compromised, vec![huxley.id]);
        assert_eq!(sim.controlled, 3);
        assert_eq!(sim.exposed, 1);
        assert!(sim.reached.iter().all(|r| r.node_id != backup.id));
        let m = sim
            .reached
            .iter()
            .find(|r| r.node_id == mailbox.id)
            .unwrap();
        assert_eq!(m.depth, 3);
        // Sealed credential: 2, then 1 and 1.
        assert_eq!(m.cost, 4);
        let path: Vec<Uuid> = m.path.iter().map(|s| s.to).collect();
        assert_eq!(path, vec![conn.id, tenant.id, mailbox.id]);
        let f = sim.reached.iter().find(|r| r.node_id == files.id).unwrap();
        assert_eq!(f.gained, Gained::Read);
        assert_eq!(f.path.len(), 3);
        // conn 1 + tenant 8 + mailbox 1 (control) + files 8 × 0.5
        assert!((sim.impact - 14.0).abs() < 1e-9, "{}", sim.impact);
    }

    #[test]
    fn simulation_takes_the_cheapest_path_and_prefers_control() {
        let start = node("A", NodeKind::Identity);
        let via_b = node("B", NodeKind::Identity);
        let mut via_c = node("C", NodeKind::Identity);
        via_c.mfa = Some(Mfa::Enforced);
        let target = node("D", NodeKind::System);
        let nodes = vec![start.clone(), via_b.clone(), via_c.clone(), target.clone()];
        let edges = vec![
            // C is behind MFA (cost 2); B only reads the target.
            edge(&start, &via_c, EdgeKind::CanActAs, None),
            edge(&start, &via_b, EdgeKind::CanActAs, None),
            edge(&via_b, &target, EdgeKind::HasScopeOn, Some(Privilege::Read)),
            edge(
                &via_c,
                &target,
                EdgeKind::HasScopeOn,
                Some(Privilege::Admin),
            ),
        ];
        let g = Graph::new(&nodes, &edges);
        let sim = g.simulate(&[start.id]);
        let rd = sim.reached.iter().find(|r| r.node_id == target.id).unwrap();
        // Control through C wins over read through B.
        assert_eq!(rd.gained, Gained::Control);
        assert_eq!(rd.cost, 3);
        assert_eq!(rd.path[0].to, via_c.id);
    }

    #[test]
    fn runs_on_is_followed_both_ways_and_disabled_nodes_are_skipped() {
        let mut agent = node("Agent", NodeKind::Agent);
        agent.privilege = Some(Privilege::Admin);
        let server = node("Server", NodeKind::System);
        let mut off = node("Old app", NodeKind::App);
        off.status = NodeStatus::Disabled;
        let nodes = vec![agent.clone(), server.clone(), off.clone()];
        let edges = vec![
            edge(&agent, &server, EdgeKind::RunsOn, Some(Privilege::Read)),
            edge(&off, &server, EdgeKind::RunsOn, Some(Privilege::Admin)),
        ];
        let g = Graph::new(&nodes, &edges);
        // The server controls its agent.
        let sim = g.simulate(&[server.id]);
        assert_eq!(sim.controlled, 1);
        assert_eq!(sim.reached[0].node_id, agent.id);
        assert!(sim.reached[0].path[0].reverse);
        // An inventory-only agent just reads the server.
        let sim = g.simulate(&[agent.id]);
        assert_eq!(sim.reached[0].gained, Gained::Read);
        // Disabled sources reach nothing.
        assert!(g.simulate(&[off.id]).reached.is_empty());
    }

    #[test]
    fn hubs_rank_by_impact_and_count_degrees() {
        let mut partner = node("Partner app", NodeKind::Connection);
        partner.tenancy = Some(Tenancy::MspWide);
        let clients: Vec<AccessNode> = (0..3)
            .map(|i| {
                let mut t = node(&format!("Client {i}"), NodeKind::Tenant);
                t.privilege = Some(Privilege::Owner);
                t
            })
            .collect();
        let leaf = node("Leaf", NodeKind::Identity);
        let mut nodes = vec![partner.clone(), leaf.clone()];
        nodes.extend(clients.iter().cloned());
        let mut edges: Vec<AccessEdge> = clients
            .iter()
            .map(|c| edge(&partner, c, EdgeKind::HasScopeOn, Some(Privilege::Owner)))
            .collect();
        edges.push(edge(
            &leaf,
            &clients[0],
            EdgeKind::HasScopeOn,
            Some(Privilege::Read),
        ));
        let g = Graph::new(&nodes, &edges);
        let (hubs, _) = g.analyze(50);
        assert_eq!(hubs[0].node_id, partner.id);
        assert_eq!(hubs[0].out_degree, 3);
        assert!((hubs[0].weighted_out_degree - 24.0).abs() < 1e-9);
        assert_eq!(hubs[0].controlled, 3);
        let c0 = hubs.iter().find(|h| h.node_id == clients[0].id).unwrap();
        assert_eq!(c0.in_degree, 2);
        let l = hubs.iter().find(|h| h.node_id == leaf.id).unwrap();
        assert_eq!((l.reached, l.controlled), (1, 0));
    }

    #[test]
    fn escalation_paths_go_from_low_to_high_privilege_once() {
        let mut helpdesk = node("Helpdesk user", NodeKind::Identity);
        helpdesk.privilege = Some(Privilege::Read);
        let mut sa = node("Backup service account", NodeKind::Identity);
        sa.privilege = Some(Privilege::Write);
        let mut admin = node("Domain admin", NodeKind::Identity);
        admin.privilege = Some(Privilege::Admin);
        let mut ga = node("Global admin", NodeKind::Identity);
        ga.privilege = Some(Privilege::Owner);
        let mut writer = node("Writer", NodeKind::Identity);
        writer.privilege = Some(Privilege::Write);
        let nodes = vec![
            helpdesk.clone(),
            sa.clone(),
            admin.clone(),
            ga.clone(),
            writer.clone(),
        ];
        let edges = vec![
            edge(&helpdesk, &sa, EdgeKind::StoresCredentialFor, None),
            edge(&sa, &admin, EdgeKind::CanActAs, None),
            edge(&admin, &ga, EdgeKind::CanActAs, None),
            edge(&writer, &ga, EdgeKind::CanActAs, None),
        ];
        let g = Graph::new(&nodes, &edges);
        let (_, esc) = g.analyze(50);
        // Helpdesk → global admin (through domain admin, which is less
        // privileged, so both are reported); the writer isn't low privilege.
        assert_eq!(esc.len(), 2);
        assert_eq!(esc[0].from, helpdesk.id);
        assert_eq!(esc[0].to, ga.id);
        assert_eq!(esc[0].path.len(), 3);
        assert_eq!(esc[1].to, admin.id);
        assert!(esc.iter().all(|e| e.from != writer.id));
        // Truncated.
        assert_eq!(g.analyze(1).1.len(), 1);
    }

    #[test]
    fn an_escalation_through_an_equal_target_is_reported_once() {
        let low = node("Low", NodeKind::Identity);
        let mut a1 = node("Admin 1", NodeKind::Identity);
        a1.privilege = Some(Privilege::Admin);
        let mut a2 = node("Admin 2", NodeKind::Identity);
        a2.privilege = Some(Privilege::Admin);
        let nodes = vec![low.clone(), a1.clone(), a2.clone()];
        let edges = vec![
            edge(&low, &a1, EdgeKind::CanActAs, None),
            edge(&a1, &a2, EdgeKind::CanActAs, None),
        ];
        let (_, esc) = Graph::new(&nodes, &edges).analyze(50);
        assert_eq!(esc.len(), 1);
        assert_eq!(esc[0].to, a1.id);
    }

    #[test]
    fn edge_scores() {
        let mut from = node("Conn", NodeKind::Connection);
        from.name = "Conn".into();
        let mut to = node("Tenant", NodeKind::Tenant);
        to.criticality = Some(Criticality::Critical);
        let mut e = edge(&from, &to, EdgeKind::HasScopeOn, Some(Privilege::Owner));
        e.scopes = vec!["a".into(), "b".into()];
        e.used_scopes = vec!["a".into()];
        let s = score_edge(&e, &from, &to, 60, &Weights::default());
        // 40 + 24 + 2 + 15
        assert_eq!(s.value, 81);
        assert_eq!(s.band, Band::Critical);
        let e = edge(&from, &to, EdgeKind::HasScopeOn, Some(Privilege::Read));
        assert_eq!(score_edge(&e, &from, &to, 0, &Weights::default()).value, 29);
    }

    #[test]
    fn eligible_edges_score_by_what_activating_needs() {
        // sc-429: approval lowers an eligible edge most, MFA less; nothing
        // known (or nothing needed) scores it as held.
        let (from, to) = (node("u", NodeKind::Identity), node("r", NodeKind::Role));
        let w = Weights::default();
        let mut e = edge(&from, &to, EdgeKind::CanActAs, None);
        let active = score_edge(&e, &from, &to, 0, &w).value;
        e.eligible = true;
        assert_eq!(score_edge(&e, &from, &to, 0, &w).value, active);
        e.activation = Some(super::super::Activation {
            mfa: true,
            ..Default::default()
        });
        let mfa = score_edge(&e, &from, &to, 0, &w).value;
        e.activation = Some(super::super::Activation {
            approval: true,
            mfa: true,
            ..Default::default()
        });
        let approval = score_edge(&e, &from, &to, 0, &w);
        assert!(
            approval.value < mfa && mfa < active,
            "{approval:?} {mfa} {active}"
        );
        assert!(approval.factors[0].label.contains("approves"));
        // And activating is harder along a path.
        assert_eq!(hardness(&e, &to), 2);
        e.eligible = false;
        assert_eq!(hardness(&e, &to), 0, "only eligible edges");
    }

    #[test]
    fn weights_can_be_tuned() {
        let defaults = Weights::default();
        assert_eq!(defaults.get("auth_static_secret"), Some(15));
        assert!(defaults.overrides().is_empty());
        assert_eq!(Weights::FIELDS.len(), 42);
        let mut overrides = serde_json::Map::new();
        overrides.insert("auth_static_secret".into(), 30.into());
        overrides.insert("no_owner".into(), 0.into());
        overrides.insert("not_a_weight".into(), 5.into());
        overrides.insert("privilege_admin".into(), 400.into());
        let tuned = Weights::with_overrides(&overrides);
        assert_eq!(tuned.auth_static_secret, 30);
        assert_eq!(tuned.no_owner, 0);
        assert_eq!(tuned.privilege_admin, 20, "out of range is ignored");
        let keys: Vec<String> = tuned.overrides().keys().cloned().collect();
        assert_eq!(keys, ["auth_static_secret", "no_owner"]);

        let mut n = node("PSA API key", NodeKind::Connection);
        n.auth_mechanism = Some(AuthMechanism::ApiKey);
        n.privilege = Some(Privilege::Admin);
        n.tenancy = Some(Tenancy::MspWide);
        n.credential_storage = Some(CredentialStorage::HuxleyConnection);
        n.owner_id = None;
        // 30 + 20 + 20 + 2 + 8, and no owner counts nothing.
        let s = score_node(&n, NOW, &tuned);
        assert_eq!(s.value, 80);
        assert!(!s.factors.iter().any(|f| f.key == "owner"));
        assert_eq!(s.factors[0].points, 30);

        let shared = Weights {
            edge_source_share: 50,
            edge_target_value: 1,
            ..Weights::default()
        };
        let to = node("Tenant", NodeKind::Tenant);
        let e = edge(&n, &to, EdgeKind::HasScopeOn, Some(Privilege::Read));
        // 5 + 1 + 60 × 50%
        assert_eq!(score_edge(&e, &n, &to, 60, &shared).value, 36);
    }

    #[test]
    fn privilege_from_oauth_scopes() {
        let s = |v: &[&str]| {
            privilege_from_scopes(&v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(s(&[]), None);
        assert_eq!(
            s(&["https://graph.microsoft.com/.default", "offline_access"]),
            None
        );
        assert_eq!(s(&["User.Read", "Mail.Read"]), Some(Privilege::Read));
        assert_eq!(s(&["Mail.Send"]), Some(Privilege::Write));
        assert_eq!(s(&["Sites.ReadWrite.All"]), Some(Privilege::Admin));
        assert_eq!(
            s(&["Mail.Read", "Directory.ReadWrite.All"]),
            Some(Privilege::Owner)
        );
        assert_eq!(
            s(&["RoleManagement.ReadWrite.Directory"]),
            Some(Privilege::Owner)
        );
        assert_eq!(
            s(&["https://www.googleapis.com/auth/admin.directory.user"]),
            Some(Privilege::Admin)
        );
        let g = |v: &str| s(&[&format!("https://www.googleapis.com/auth/{v}")]);
        assert_eq!(g("admin.directory.user.readonly"), Some(Privilege::Read));
        assert_eq!(g("calendar"), Some(Privilege::Write));
        assert_eq!(g("drive.readonly"), Some(Privilege::Read));
        assert_eq!(g("cloud-platform"), Some(Privilege::Owner));
        assert_eq!(g("userinfo.email"), Some(Privilege::Read));
        assert_eq!(s(&["https://mail.google.com/"]), Some(Privilege::Write));
        assert_eq!(s(&["openid", "email"]), Some(Privilege::Read));
        assert_eq!(g("gmail.metadata"), Some(Privilege::Read));
        assert_eq!(g("admin.directory.rolemanagement"), Some(Privilege::Owner));
        assert_eq!(
            g("admin.directory.rolemanagement.readonly"),
            Some(Privilege::Read)
        );
    }

    #[test]
    fn read_only_microsoft_scopes_rank_low() {
        let p = |v: &str| privilege_from_scopes(&[v.to_owned()]);
        // Read-only directory and reporting apps read (sc-415).
        for read in [
            "Directory.Read.All",
            "RoleManagement.Read.Directory",
            "RoleManagement.Read.All",
            "AuditLog.Read.All",
            "User.ReadBasic.All",
            "AdministrativeUnit.Read.All",
            "DeviceManagementApps.Read.All",
            "Application.Read.All",
            "Office 365 Exchange Online: Exchange.Read",
            "Admin Portal: Things.Read",
        ] {
            assert_eq!(p(read), Some(Privilege::Read), "{read}");
        }
        for owner in [
            "Directory.ReadWrite.All",
            "Directory.AccessAsUser.All",
            "RoleManagement.ReadWrite.Directory",
            "AppRoleAssignment.ReadWrite.All",
            "Application.ReadWrite.All",
            "User.ReadWrite.All",
            "Office 365 Exchange Online: full_access_as_app",
            "SharePoint: Sites.FullControl.All",
        ] {
            assert_eq!(p(owner), Some(Privilege::Owner), "{owner}");
        }
        for admin in [
            "Group.ReadWrite.All",
            "Mail.ReadWrite.All",
            "Exchange.ManageAsApp",
            "DeviceManagementApps.ReadWrite.All",
        ] {
            assert_eq!(p(admin), Some(Privilege::Admin), "{admin}");
        }
        for write in [
            "Mail.ReadWrite",
            "Mail.Send",
            "Chat.Create",
            "User.ReadWrite",
        ] {
            assert_eq!(p(write), Some(Privilege::Write), "{write}");
        }
        // The highest wins.
        assert_eq!(
            privilege_from_scopes(&["Directory.Read.All".into(), "Mail.Send".into()]),
            Some(Privilege::Write)
        );
    }
}
