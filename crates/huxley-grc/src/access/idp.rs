//! Identity providers' own records in the access map (sc-403, ADR-161):
//! Entra ID enterprise apps (service principals) with their app-role
//! assignments, OAuth 2.0 permission grants, owners, credentials and
//! sign-in activity, and Google Workspace's OAuth tokens and domain-wide
//! delegation, read through the organization's `msgraph` and
//! `googleworkspace` connections. Since sc-415 also the privileged
//! identities: admin roles, the users and groups holding them, and apps'
//! owners.
//!
//! The engine fetches (read-only actions, `huxley_engine`'s access sync);
//! [`entra::directory`] and [`google::directory`] turn the responses into
//! a [`Directory`] without a database; [`apply`] keeps it as `entra` or
//! `google_workspace` nodes and edges, one set per connection. A re-sync
//! refreshes them and removes what's gone; hand-entered nodes and edges
//! are never touched. Only credentials' names and dates are kept: never a
//! secret, its hint or a certificate's key.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::format_description::well_known::Rfc3339;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use super::analysis::privilege_from_scopes;
use super::import::{Facts, Run};
use super::{
    Activation, AuthMechanism, CredentialStorage, Criticality, EdgeKind, Mfa, NodeKind, NodeStatus,
    Privilege, Source, Tenancy,
};
use crate::{GrcError, GrcResult};

/// Most apps one provider connection adds.
pub const MAX_APPS: usize = 1_000;
/// Most users and groups one provider connection adds (sc-415): the most
/// privileged first. Groups include those nested in a group holding a
/// role (sc-422).
pub const MAX_USERS: usize = 500;
pub const MAX_GROUPS: usize = 150;
/// Most users given an admin app role directly (not through a group,
/// sc-439) one Entra connection maps: the most privileged first. They count
/// towards [`MAX_USERS`] too.
pub const MAX_APP_USERS: usize = 200;
/// `external_id` prefixes of identities.
const IDENTITY_PREFIXES: [&str; 3] = ["user:", "group:", "role:"];

/// Which identity provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = AccessIdentityProvider)]
pub enum Provider {
    Entra,
    GoogleWorkspace,
}

impl Provider {
    #[must_use]
    pub fn source(self) -> Source {
        match self {
            Self::Entra => Source::Entra,
            Self::GoogleWorkspace => Source::GoogleWorkspace,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        self.source().label()
    }
}

/// One app (an enterprise app, an OAuth client, a domain-wide delegation
/// client) as the provider reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    /// `sp:<id>`, `client:<id>` or `dwd:<id>`.
    pub external_id: String,
    pub name: String,
    pub auth: AuthMechanism,
    /// Granted scopes, sorted.
    pub scopes: Vec<String>,
    pub admin_consent: bool,
    pub tenancy: Tenancy,
    pub storage: Option<CredentialStorage>,
    pub enabled: bool,
    /// What its scopes give (a domain-wide delegation client's reach every
    /// user's data, so more than a user's grant).
    pub privilege: Option<Privilege>,
    pub last_used_at: Option<OffsetDateTime>,
    /// The expiry and lifetime (days) of its current credential, when the
    /// provider lists its credentials.
    pub credential: Option<(Option<Date>, Option<i32>)>,
    /// Shown on its page (`provider_details`).
    pub details: Value,
}

/// What one provider connection reported.
#[derive(Debug, Clone, PartialEq)]
pub struct Directory {
    pub provider: Provider,
    pub tenant_name: String,
    pub tenant_details: Value,
    pub apps: Vec<App>,
    /// Users, groups and admin roles (sc-415).
    pub identities: Vec<Identity>,
    /// Edges between identities, apps and the tenant.
    pub links: Vec<Link>,
    /// Whether every privileged identity was read: otherwise those not
    /// reported are kept as they were, and users' and groups' privilege
    /// isn't lowered.
    pub identities_complete: bool,
    /// Whether every app's last use is known (an app without one was never
    /// used); otherwise an app's last use is kept when none was found.
    pub last_use_complete: bool,
    /// Nodes not reported but kept, by `external_id` prefix, unless named
    /// in `removed` (domain-wide delegation, read from an audit log that
    /// keeps six months; identities that couldn't be read).
    pub keep_unseen: Vec<&'static str>,
    pub removed: Vec<String>,
    /// The roles (the prefix `role:`, every role) and groups (each
    /// `group:<id>`, matched whole, sc-435) whose eligibility couldn't be read just now (a
    /// timeout or a server error, sc-429): the eligible edges to them from
    /// earlier syncs are kept, marked stale, with the nodes at their ends.
    pub stale_eligible: Vec<String>,
    /// What couldn't be read, in plain words.
    pub warnings: Vec<String>,
    /// A licence the tenant lacks for something the map reads (sc-435),
    /// in plain words: shown when it's imported.
    pub licence_needed: Option<String>,
}

/// What a provider sync did, for one connection.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessProviderSummary)]
pub struct ProviderSummary {
    pub connection_id: Uuid,
    pub connection_name: String,
    /// `entra` or `google_workspace`.
    pub provider: String,
    /// Whether it was read; when not, its nodes and edges were left as
    /// they were.
    pub synced: bool,
    pub apps: usize,
    /// Users, groups and admin roles reported.
    pub identities: usize,
    pub nodes_added: usize,
    pub nodes_updated: usize,
    /// Nodes no longer reported, deleted.
    pub nodes_removed: u64,
    /// Nodes no longer reported but kept, disabled, because something
    /// added by hand points at them (an edge or a risk).
    pub nodes_disabled: u64,
    pub edges_added: usize,
    pub edges_removed: u64,
    pub warnings: Vec<String>,
    /// A licence the tenant lacks (e.g. Entra ID P2 for PIM, sc-435).
    pub licence_needed: Option<String>,
}

impl ProviderSummary {
    /// A connection that couldn't be read: nothing changed.
    #[must_use]
    pub fn failed(connection_id: Uuid, name: &str, provider: Provider, why: String) -> Self {
        Self {
            connection_id,
            connection_name: name.to_owned(),
            provider: source_key(provider).to_owned(),
            synced: false,
            warnings: vec![why],
            ..Self::default()
        }
    }
}

fn source_key(p: Provider) -> &'static str {
    match p {
        Provider::Entra => "entra",
        Provider::GoogleWorkspace => "google_workspace",
    }
}

fn s(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|t| !t.is_empty())
}

fn clip(t: &str, max: usize) -> String {
    t.chars().take(max).collect()
}

/// An RFC 3339 time (Graph's have up to seven fractional digits).
fn when(v: &Value) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(s(v)?, &Rfc3339).ok()
}

fn rfc3339(t: OffsetDateTime) -> Value {
    t.format(&Rfc3339).map_or(Value::Null, Value::String)
}

fn day(t: Option<OffsetDateTime>) -> Value {
    t.map_or(Value::Null, |t| json!(t.date().to_string()))
}

/// A credential's metadata: kind, name, where it is, its dates. Nothing
/// else is copied (not `secretText`, `hint`, `key` or the thumbprint).
#[derive(Debug, Clone, PartialEq)]
struct Credential {
    kind: &'static str,
    name: Option<String>,
    on: &'static str,
    usage: Option<String>,
    starts: Option<OffsetDateTime>,
    ends: Option<OffsetDateTime>,
}

impl Credential {
    fn json(&self) -> Value {
        json!({
            "kind": self.kind,
            "name": self.name,
            "on": self.on,
            "usage": self.usage,
            "startsOn": day(self.starts),
            "expiresOn": day(self.ends),
        })
    }
}

fn credentials(object: &Value, on: &'static str, out: &mut Vec<Credential>) {
    for (field, kind) in [
        ("passwordCredentials", "secret"),
        ("keyCredentials", "certificate"),
    ] {
        for c in object[field].as_array().into_iter().flatten().take(50) {
            out.push(Credential {
                kind,
                name: s(&c["displayName"]).map(|t| clip(t, 200)),
                on,
                usage: s(&c["usage"]).map(|t| clip(t, 40)),
                starts: when(&c["startDateTime"]),
                ends: when(&c["endDateTime"]),
            });
        }
    }
}

/// The current credential's expiry and lifetime: the soonest to expire of
/// those still valid, else the last to have expired.
fn current(creds: &[Credential], today: Date) -> (Option<Date>, Option<i32>) {
    let valid = creds
        .iter()
        .filter(|c| c.ends.is_some_and(|e| e.date() >= today))
        .min_by_key(|c| c.ends);
    let chosen = valid.or_else(|| {
        creds
            .iter()
            .filter(|c| c.ends.is_some())
            .max_by_key(|c| c.ends)
    });
    let Some(c) = chosen else {
        return (None, None);
    };
    let lifetime = match (c.starts, c.ends) {
        (Some(a), Some(b)) if b > a => i32::try_from((b - a).whole_days().min(36_500)).ok(),
        _ => None,
    };
    (c.ends.map(OffsetDateTime::date), lifetime)
}

fn sorted(set: BTreeSet<String>) -> Vec<String> {
    set.into_iter().take(200).collect()
}

/// A user, group or admin role as the provider reports it (sc-415).
#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    /// `user:<id>`, `group:<id>` or `role:<id>`.
    pub external_id: String,
    /// `identity` (a user), `group` or `role`.
    pub kind: NodeKind,
    pub name: String,
    /// A role's own; a user's or group's the highest of the roles it holds.
    pub privilege: Option<Privilege>,
    /// `None` when the provider didn't say.
    pub enabled: Option<bool>,
    pub mfa: Option<Mfa>,
    pub last_used_at: Option<OffsetDateTime>,
    /// Shown on its page (`provider_details`).
    pub details: Value,
}

/// An edge between two of a connection's records, by `external_id`
/// (`tenant` for the tenant).
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
    pub privilege: Option<Privilege>,
    /// A PIM-eligible role assignment, not an active one (sc-422).
    pub eligible: bool,
    /// What activating it needs, when eligible and known (sc-429).
    pub activation: Option<Activation>,
    /// The scopes it carries (a group's app roles on an app, sc-435).
    pub scopes: Vec<String>,
    /// An eligible link from an earlier sync kept because its eligibility
    /// couldn't be read just now (sc-435): see
    /// [`Directory::stale_eligible`].
    pub stale: bool,
}

/// An eligible edge from an earlier sync to a role or group whose
/// eligibility couldn't be read just now (sc-435), read by
/// [`stale_links`]: put back in the census so the holder's details and
/// privilege stay in step with the edge.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptLink {
    pub from: String,
    pub to: String,
    pub to_kind: NodeKind,
    pub to_name: String,
    pub to_privilege: Option<Privilege>,
    pub to_details: Value,
    /// The holder's details as they were (for the `eligibleGroups` entry).
    pub from_details: Value,
    pub activation: Option<Activation>,
}

/// How a link is held: `None` actively; `Some` eligibly (PIM), with what
/// activating it needs when that's known (sc-429).
type Eligibility = Option<Option<Activation>>;

fn level(p: Option<Privilege>) -> u8 {
    match p {
        None | Some(Privilege::None) => 0,
        Some(Privilege::Read) => 1,
        Some(Privilege::Write) => 2,
        Some(Privilege::Admin) => 3,
        Some(Privilege::Owner) => 4,
    }
}

/// How a role is held, in [`Census::held`]: the lowest of every way to it.
const HELD_ACTIVE: u8 = 0;
const HELD_ELIGIBLE: u8 = 1;
const HELD_STALE: u8 = 2;

/// The identities one read finds, and how they're linked.
#[derive(Default)]
struct Census {
    ids: BTreeMap<String, Identity>,
    links: Vec<Link>,
    /// Each link's place in `links`.
    seen: HashMap<(String, String, EdgeKind), usize>,
}

impl Census {
    fn entry(&mut self, external_id: String, kind: NodeKind, name: &str) -> &mut Identity {
        self.ids
            .entry(external_id.clone())
            .or_insert_with(|| Identity {
                external_id,
                kind,
                name: clip(name, 200),
                privilege: None,
                enabled: None,
                mfa: None,
                last_used_at: None,
                details: json!({}),
            })
    }

    fn link(&mut self, from: &str, to: &str, kind: EdgeKind, privilege: Option<Privilege>) {
        self.link_as(from, to, kind, privilege, None);
    }

    /// [`Self::link`], eligible or not: an active link wins over an
    /// eligible one between the same two.
    fn link_as(
        &mut self,
        from: &str,
        to: &str,
        kind: EdgeKind,
        privilege: Option<Privilege>,
        eligible: Eligibility,
    ) {
        if from == to {
            return;
        }
        let key = (from.to_owned(), to.to_owned(), kind);
        if let Some(&at) = self.seen.get(&key) {
            let l = &mut self.links[at];
            l.stale = false;
            match eligible {
                None => {
                    l.eligible = false;
                    l.activation = None;
                }
                Some(a) if l.eligible && l.activation.is_none() => l.activation = a,
                Some(_) => {}
            }
            return;
        }
        self.seen.insert(key, self.links.len());
        self.links.push(Link {
            from: from.to_owned(),
            to: to.to_owned(),
            kind,
            privilege,
            eligible: eligible.is_some(),
            activation: eligible.flatten(),
            scopes: Vec::new(),
            stale: false,
        });
    }

    /// An eligible link kept from an earlier sync, marked stale (sc-435),
    /// unless this read reported the same link.
    fn keep(&mut self, from: &str, to: &str, activation: Option<Activation>) {
        let key = (from.to_owned(), to.to_owned(), EdgeKind::CanActAs);
        if from == to || self.seen.contains_key(&key) {
            return;
        }
        self.seen.insert(key, self.links.len());
        self.links.push(Link {
            from: from.to_owned(),
            to: to.to_owned(),
            kind: EdgeKind::CanActAs,
            privilege: None,
            eligible: true,
            activation,
            scopes: Vec::new(),
            stale: true,
        });
    }

    /// A role held tenant-wide: the role, its edge to the tenant, and
    /// `from`'s edge to it (eligible: a PIM-eligible assignment, sc-422).
    fn role(
        &mut self,
        from: &str,
        key: &str,
        name: &str,
        privilege: Privilege,
        details: Value,
        eligible: Eligibility,
    ) {
        let r = self.entry(key.to_owned(), NodeKind::Role, name);
        r.privilege = Some(privilege);
        r.details = details;
        self.link(key, "tenant", EdgeKind::HasScopeOn, Some(privilege));
        self.link_as(from, key, EdgeKind::CanActAs, None, eligible);
    }

    /// A role held only over part of the tenant (an administrative unit,
    /// an organizational unit): listed on the identity, no edge.
    fn scoped(&mut self, key: &str, role: &str) {
        if let Some(i) = self.ids.get_mut(key) {
            push(&mut i.details, "scopedRoles", json!(role));
        }
    }

    /// The roles each user and group holds, themselves or through the
    /// groups it's in (however deeply nested, cycles and all), and how:
    /// [`HELD_ACTIVE`], or only eligibly ([`HELD_ELIGIBLE`]: every way to
    /// it passes an eligible link), or only through eligibility kept stale
    /// ([`HELD_STALE`], sc-435).
    fn held(
        &self,
        roles: &HashMap<String, (Option<Privilege>, String)>,
    ) -> HashMap<String, BTreeMap<String, u8>> {
        let rank = |l: &Link| {
            if l.stale {
                HELD_STALE
            } else if l.eligible {
                HELD_ELIGIBLE
            } else {
                HELD_ACTIVE
            }
        };
        let acts: Vec<&Link> = self
            .links
            .iter()
            .filter(|l| l.kind == EdgeKind::CanActAs)
            .collect();
        let mut held: HashMap<String, BTreeMap<String, u8>> = HashMap::new();
        for l in acts.iter().filter(|l| roles.contains_key(&l.to)) {
            let e = held
                .entry(l.from.clone())
                .or_default()
                .entry(l.to.clone())
                .or_insert(HELD_STALE);
            *e = (*e).min(rank(l));
        }
        let groups: Vec<&&Link> = acts
            .iter()
            .filter(|l| {
                self.ids
                    .get(&l.to)
                    .is_some_and(|g| g.kind == NodeKind::Group)
            })
            .collect();
        // Until nothing changes: each pass carries roles one group further,
        // and a role's rank only goes down (stale to eligible to active).
        for _ in 0..=self.ids.len() {
            let mut changed = false;
            for l in &groups {
                let Some(through) = held.get(&l.to).cloned() else {
                    continue;
                };
                let mine = held.entry(l.from.clone()).or_default();
                for (role, how) in through {
                    let how = how.max(rank(l));
                    match mine.get_mut(&role) {
                        Some(e) if *e > how => {
                            *e = how;
                            changed = true;
                        }
                        Some(_) => {}
                        None => {
                            mine.insert(role, how);
                            changed = true;
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        held
    }

    /// Users' and groups' privilege from the roles they hold (themselves
    /// or through groups, nested ones too), each one's roles in its
    /// details (active and eligible apart); then the most privileged users
    /// and groups, up to the caps.
    fn finish(mut self, warnings: &mut Vec<String>) -> (Vec<Identity>, Vec<Link>) {
        let roles: HashMap<String, (Option<Privilege>, String)> = self
            .ids
            .values()
            .filter(|i| i.kind == NodeKind::Role)
            .map(|i| (i.external_id.clone(), (i.privilege, i.name.clone())))
            .collect();
        let held = self.held(&roles);
        for (key, rs) in &held {
            let Some(i) = self.ids.get_mut(key) else {
                continue;
            };
            if i.kind == NodeKind::Role {
                continue;
            }
            i.privilege = rs
                .keys()
                .filter_map(|r| roles[r].0)
                .max_by_key(|p| level(Some(*p)));
            let names = |held: &dyn Fn(u8) -> bool| {
                let mut n: Vec<&String> = rs
                    .iter()
                    .filter(|(_, h)| held(**h))
                    .map(|(r, _)| &roles[r].1)
                    .collect();
                n.sort();
                n.dedup();
                n
            };
            let active = names(&|h| h == HELD_ACTIVE);
            let eligible = names(&|h| h != HELD_ACTIVE);
            let stale = names(&|h| h == HELD_STALE);
            if !active.is_empty() {
                i.details["roles"] = json!(active);
            }
            if !eligible.is_empty() {
                i.details["eligibleRoles"] = json!(eligible);
            }
            // Kept from the last sync (sc-435): listed with the eligible
            // ones, and named apart.
            if !stale.is_empty() {
                i.details["staleEligibleRoles"] = json!(stale);
            }
        }
        let mut dropped = HashSet::new();
        for (kind, max, what) in [
            (NodeKind::Identity, MAX_USERS, "users"),
            (NodeKind::Group, MAX_GROUPS, "groups"),
        ] {
            let mut of: Vec<&Identity> = self.ids.values().filter(|i| i.kind == kind).collect();
            if of.len() <= max {
                continue;
            }
            of.sort_by(|a, b| {
                level(b.privilege)
                    .cmp(&level(a.privilege))
                    .then_with(|| a.name.cmp(&b.name))
            });
            warnings.push(format!(
                "Only the {max} most privileged of {} {what} are mapped.",
                of.len()
            ));
            dropped.extend(of[max..].iter().map(|i| i.external_id.clone()));
        }
        self.links
            .retain(|l| !dropped.contains(&l.from) && !dropped.contains(&l.to));
        let ids = self
            .ids
            .into_values()
            .filter(|i| !dropped.contains(&i.external_id))
            .collect();
        (ids, self.links)
    }
}

/// Appends `v` to the array `key` of the object `d`.
fn push(d: &mut Value, key: &str, v: Value) {
    if !d[key].is_array() {
        d[key] = json!([]);
    }
    if let Some(a) = d[key].as_array_mut()
        && a.len() < 50
        && !a.contains(&v)
    {
        a.push(v);
    }
}

/// Sets `key` in the object `d` when `v` says something.
fn put(d: &mut Value, key: &str, v: Value) {
    if !v.is_null() {
        d[key] = v;
    }
}

/// Entra ID (Microsoft Graph).
pub mod entra {
    use super::{
        Activation, App, AuthMechanism, BTreeMap, BTreeSet, Census, Credential, CredentialStorage,
        Date, Directory, EdgeKind, Eligibility, HashMap, HashSet, IDENTITY_PREFIXES, KeptLink, Mfa,
        NodeKind, Privilege, Provider, Tenancy, Value, clip, credentials, current, json, level,
        privilege_from_scopes, push, put, rfc3339, s, sorted, when,
    };

    /// Microsoft's own tenants: their first-party apps are in every tenant.
    pub const MICROSOFT_TENANTS: [&str; 2] = [
        "f8cdef31-a31e-4b4a-93e4-5f571e91255a",
        "72f988bf-86f1-41af-91ab-2d7cd011db47",
    ];
    /// Microsoft Graph's app ID: its permissions are named bare.
    pub const GRAPH_APP_ID: &str = "00000003-0000-0000-c000-000000000000";

    /// Whether the app belongs to Microsoft (a first-party app).
    #[must_use]
    pub fn first_party(sp: &Value) -> bool {
        s(&sp["appOwnerOrganizationId"]).is_some_and(|o| MICROSOFT_TENANTS.contains(&o))
    }

    /// Whether to read a service principal's app-role assignments and
    /// owners (one call each): every app but Microsoft's own.
    #[must_use]
    pub fn needs_detail(sp: &Value) -> bool {
        s(&sp["id"]).is_some() && !first_party(sp)
    }

    /// Whether to read who is assigned to the app
    /// (`appRoleAssignedTo`, sc-435): an app of the tenant's (not
    /// Microsoft's) that requires assignment or has app roles users and
    /// groups can be given. The groups assigned are mapped.
    #[must_use]
    pub fn needs_assignees(sp: &Value) -> bool {
        needs_detail(sp)
            && (sp["appRoleAssignmentRequired"] == json!(true)
                || sp["appRoles"].as_array().is_some_and(|roles| {
                    roles.iter().any(|r| {
                        r["isEnabled"] != json!(false)
                            && r["allowedMemberTypes"]
                                .as_array()
                                .is_some_and(|t| t.iter().any(|x| x == "User"))
                    })
                }))
    }

    /// The groups given an app role on an app (sc-435), from
    /// [`Responses::assigned_to`], by group ID: their names, and the
    /// best privilege their roles give (so the most privileged are read
    /// first, up to a cap).
    #[must_use]
    pub fn assigned_groups(r: &Responses<'_>) -> Vec<(String, Option<Privilege>)> {
        let mut best: BTreeMap<String, Option<Privilege>> = BTreeMap::new();
        let by_id = sps_by_id(r);
        for (sp, list) in &r.assigned_to {
            for a in list {
                let Some(gid) =
                    s(&a["principalId"]).filter(|_| s(&a["principalType"]) == Some("Group"))
                else {
                    continue;
                };
                let p = app_role(by_id.get(sp.as_str()).copied(), a).1;
                let e = best.entry(gid.to_owned()).or_insert(None);
                if level(p) > level(*e) || e.is_none() {
                    *e = p.or(*e);
                }
            }
        }
        let mut out: Vec<(String, Option<Privilege>)> = best.into_iter().collect();
        out.sort_by(|a, b| level(b.1).cmp(&level(a.1)).then_with(|| a.0.cmp(&b.0)));
        out
    }

    fn sps_by_id<'a>(r: &Responses<'a>) -> HashMap<&'a str, &'a Value> {
        r.service_principals
            .iter()
            .filter_map(|sp| Some((s(&sp["id"])?, sp)))
            .collect()
    }

    /// An app role assignment's role (its value, or "Default access" for
    /// the all-zero role) and what it gives: as a permission's name would
    /// ([`privilege_from_scopes`]), and at least Admin when its value or
    /// display name says it administers or owns the app (`Admin`,
    /// `GlobalAdmin`, `Owner`, `SuperUser`, sc-439), as an Entra role
    /// named for administering is ([`role_privilege`]).
    fn app_role(sp: Option<&Value>, a: &Value) -> (String, Option<Privilege>) {
        let id = s(&a["appRoleId"]).unwrap_or_default();
        if id.bytes().all(|b| b == b'0' || b == b'-') {
            return ("Default access".to_owned(), Some(Privilege::Read));
        }
        let role = sp
            .and_then(|sp| sp["appRoles"].as_array())
            .and_then(|roles| roles.iter().find(|x| s(&x["id"]) == Some(id)));
        let value = role
            .and_then(|x| s(&x["value"]).or_else(|| s(&x["displayName"])))
            .unwrap_or(id);
        let value = clip(value, 100);
        let mut privilege = privilege_from_scopes(std::slice::from_ref(&value));
        let administers = [
            Some(value.as_str()),
            role.and_then(|x| s(&x["displayName"])),
        ]
        .into_iter()
        .flatten()
        .any(|n| {
            let n = n.to_ascii_lowercase();
            ["admin", "owner", "superuser", "super user"]
                .iter()
                .any(|w| n.contains(w))
        });
        if administers && level(privilege) < level(Some(Privilege::Admin)) {
            privilege = Some(Privilege::Admin);
        }
        (value, privilege)
    }

    /// Whether an app role gives control of the app (Admin or Owner): what
    /// the map's attack paths count as taking control of what an edge
    /// reaches, so a user given one directly is mapped (sc-439).
    fn privileged(p: Option<Privilege>) -> bool {
        level(p) >= level(Some(Privilege::Admin))
    }

    /// The users given a privileged app role ([`privileged`]) on an app
    /// directly, not through a group (sc-439), by user ID: their name and
    /// the best privilege their roles give, the most privileged first.
    /// Users given only ordinary roles (often everyone in the tenant)
    /// aren't mapped.
    #[must_use]
    pub fn assigned_users(r: &Responses<'_>) -> Vec<(String, Option<Privilege>)> {
        let mut best: BTreeMap<String, (String, Option<Privilege>)> = BTreeMap::new();
        let by_id = sps_by_id(r);
        for (sp, list) in &r.assigned_to {
            for a in list {
                let Some(uid) =
                    s(&a["principalId"]).filter(|_| s(&a["principalType"]) == Some("User"))
                else {
                    continue;
                };
                let p = app_role(by_id.get(sp.as_str()).copied(), a).1;
                if !privileged(p) {
                    continue;
                }
                let e = best.entry(uid.to_owned()).or_insert_with(|| {
                    (
                        clip(s(&a["principalDisplayName"]).unwrap_or(uid), 200),
                        None,
                    )
                });
                if level(p) > level(e.1) {
                    e.1 = p;
                }
            }
        }
        let mut out: Vec<(String, String, Option<Privilege>)> =
            best.into_iter().map(|(id, (n, p))| (id, n, p)).collect();
        out.sort_by(|a, b| {
            level(b.2)
                .cmp(&level(a.2))
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        out.into_iter().map(|(id, _, p)| (id, p)).collect()
    }

    /// What Graph returned.
    #[derive(Debug, Default)]
    pub struct Responses<'a> {
        /// `GET /organization`: the tenant.
        pub organization: Option<&'a Value>,
        pub service_principals: &'a [Value],
        /// `GET /applications`: app registrations, for their credentials.
        pub applications: &'a [Value],
        /// `GET /oauth2PermissionGrants`: delegated grants.
        pub grants: &'a [Value],
        /// By service principal ID: `GET /servicePrincipals/{id}/appRoleAssignments`.
        pub assignments: HashMap<String, Vec<Value>>,
        /// By service principal ID: `GET /servicePrincipals/{id}/owners`.
        pub owners: HashMap<String, Vec<Value>>,
        /// By service principal ID: `GET /servicePrincipals/{id}/appRoleAssignedTo`,
        /// for the apps [`needs_assignees`] picks (sc-435): the groups
        /// given its app roles are mapped.
        pub assigned_to: HashMap<String, Vec<Value>>,
        /// `GET beta/reports/servicePrincipalSignInActivities`; `None` when
        /// it couldn't be read (it needs Entra ID P1 or P2).
        pub sign_ins: Option<&'a [Value]>,
        /// Graph said the sign-in or MFA registration reports need a
        /// licence the tenant hasn't got (Entra ID P1 or P2, sc-439): the
        /// warnings and [`super::Directory::licence_needed`] say so.
        pub reports_unlicensed: bool,
        /// Admin roles and who holds them; `None` when they couldn't be
        /// read (identities are then kept as they were).
        pub people: Option<People<'a>>,
    }

    /// Who holds Entra's admin roles (sc-415).
    #[derive(Debug, Default)]
    pub struct People<'a> {
        /// `GET /roleManagement/directory/roleDefinitions`.
        pub role_definitions: &'a [Value],
        /// `GET /roleManagement/directory/roleAssignments?$expand=principal`:
        /// active assignments (not PIM-eligible ones).
        pub role_assignments: &'a [Value],
        /// `GET /roleManagement/directory/roleEligibilityScheduleInstances?$expand=principal`:
        /// PIM-eligible assignments (sc-422); `None` when they couldn't be
        /// read (they need RoleEligibilitySchedule.Read.Directory, and
        /// Entra ID P2 or ID Governance in the tenant).
        pub role_eligibilities: Option<&'a [Value]>,
        /// `GET /policies/roleManagementPolicyAssignments?$filter=scopeId eq '/'
        /// and scopeType eq 'DirectoryRole'&$expand=policy($expand=rules)`:
        /// each role's PIM policy, for what activating it needs (sc-429);
        /// `None` when it couldn't be read (it needs
        /// RoleManagementPolicy.Read.Directory).
        pub role_policies: Option<&'a [Value]>,
        /// By group ID: `GET /groups/{id}/members` of the groups holding a
        /// role or given an app role (sc-435).
        pub group_members: HashMap<String, Vec<Value>>,
        /// By group ID, for the same groups: PIM for Groups
        /// eligible members and owners (`GET /identityGovernance/
        /// privilegedAccess/group/eligibilityScheduleInstances?$filter=groupId
        /// eq '…'&$expand=principal`, sc-429). A group missing wasn't read.
        pub group_eligibilities: HashMap<String, Vec<Value>>,
        /// By group ID: the group's PIM policies (`roleDefinitionId`
        /// `member` and `owner`), like `role_policies` with `scopeType eq
        /// 'Group'`.
        pub group_policies: HashMap<String, Vec<Value>>,
        /// See [`super::Directory::stale_eligible`]: set by the caller from
        /// the failures it saw (sc-429).
        pub stale: Vec<String>,
        /// The eligible edges from earlier syncs that `stale` keeps
        /// ([`super::stale_links`], sc-435): put back, marked stale, so the
        /// holders' `eligibleRoles` and `eligibleGroups` match their edges.
        pub kept: Vec<KeptLink>,
        /// Graph said PIM needs a licence the tenant hasn't got (Entra ID P2
        /// or ID Governance, sc-435): no eligibility was read.
        pub unlicensed: bool,
        /// `GET /reports/authenticationMethods/userRegistrationDetails`;
        /// `None` when it couldn't be read (it needs Entra ID P1 or P2).
        pub registration: Option<&'a [Value]>,
        /// Whether every group's members were read.
        pub complete: bool,
    }

    /// Roles whose holders can take the whole tenant: Global Administrator,
    /// Privileged Role Administrator, Privileged Authentication
    /// Administrator and Partner Tier2 Support (role template IDs).
    pub const OWNER_ROLES: [&str; 4] = [
        "62e90394-69f5-4237-9190-012177145e10",
        "e8611ab8-c189-46e8-94e1-60213ab1f814",
        "7be44c8a-adaf-4e2a-84d6-ab2649e08a13",
        "e00e864a-17c5-4a4b-9c06-f5b95a8d5bd8",
    ];

    /// What an Entra role gives: the four above own the tenant; readers
    /// read; other administrators (and Directory Synchronization Accounts)
    /// administer; the rest (Guest Inviter, Directory Writers…) write.
    #[must_use]
    pub fn role_privilege(template: Option<&str>, name: &str) -> Privilege {
        if template.is_some_and(|t| OWNER_ROLES.contains(&t)) {
            return Privilege::Owner;
        }
        let n = name.to_ascii_lowercase();
        if n.ends_with("reader") || n.ends_with("readers") {
            Privilege::Read
        } else if n.contains("admin") || template == Some("d29b2b05-8046-44ba-8758-1e26182fcf32") {
            Privilege::Admin
        } else {
            Privilege::Write
        }
    }

    /// What activating an eligible assignment needs, from a role
    /// management policy assignment (`$expand=policy($expand=rules)`): its
    /// end-user assignment rules (sc-429).
    #[must_use]
    pub fn activation(assignment: &Value) -> Activation {
        let mut a = Activation::default();
        for rule in assignment["policy"]["rules"]
            .as_array()
            .into_iter()
            .flatten()
        {
            match s(&rule["id"]) {
                Some("Approval_EndUser_Assignment") => {
                    a.approval = rule["setting"]["isApprovalRequired"] == json!(true);
                }
                Some("Enablement_EndUser_Assignment") => {
                    let on = |r: &str| {
                        rule["enabledRules"]
                            .as_array()
                            .is_some_and(|l| l.iter().any(|x| x.as_str() == Some(r)))
                    };
                    a.mfa = on("MultiFactorAuthentication");
                    a.justification = on("Justification");
                    a.ticketing = on("Ticketing");
                }
                Some("AuthenticationContext_EndUser_Assignment") => {
                    if rule["isEnabled"] == json!(true) {
                        a.auth_context = s(&rule["claimValue"]).map(|c| clip(c, 50));
                    }
                }
                Some("Expiration_EndUser_Assignment") => {
                    a.max_duration = s(&rule["maximumDuration"]).map(|d| clip(d, 30));
                }
                _ => {}
            }
        }
        a
    }

    /// Policies by `roleDefinitionId`: what activating each needs.
    fn activations(policies: &[Value]) -> HashMap<&str, Activation> {
        policies
            .iter()
            .filter_map(|p| Some((s(&p["roleDefinitionId"])?, activation(p))))
            .collect()
    }

    /// A user (an assignment's principal, a group member, an owner).
    fn user(c: &mut Census, o: &Value, mfa: &HashMap<&str, bool>) -> Option<String> {
        let id = s(&o["id"])?;
        let key = format!("user:{id}");
        let upn = s(&o["userPrincipalName"]);
        let name = s(&o["displayName"]).or(upn).unwrap_or(id);
        let u = c.entry(key.clone(), NodeKind::Identity, name);
        if let Some(e) = o["accountEnabled"].as_bool() {
            u.enabled = Some(e);
        }
        if mfa.get(id) == Some(&false) {
            u.mfa = Some(Mfa::NotEnforced);
        }
        let d = &mut u.details;
        d["provider"] = json!("entra");
        d["objectId"] = json!(id);
        put(d, "principal", json!(upn.map(|t| clip(t, 200))));
        put(d, "userType", json!(s(&o["userType"])));
        if let Some(r) = mfa.get(id) {
            d["mfaRegistered"] = json!(r);
        }
        Some(key)
    }

    /// The admin roles held, by whom (users, groups and their members,
    /// apps), and apps' owners.
    #[allow(clippy::too_many_lines)] // active and eligible roles, members, owners
    fn people(r: &Responses<'_>, apps: &[App], census: &mut Census, warnings: &mut Vec<String>) {
        let mfa: HashMap<&str, bool> = r
            .people
            .as_ref()
            .and_then(|p| p.registration)
            .into_iter()
            .flatten()
            .filter_map(|x| Some((s(&x["id"])?, x["isMfaRegistered"].as_bool()?)))
            .collect();
        if let Some(p) = &r.people {
            let defs: HashMap<&str, &Value> = p
                .role_definitions
                .iter()
                .filter_map(|d| Some((s(&d["id"])?, d)))
                .collect();
            let eligible = p.role_eligibilities.unwrap_or_default();
            let policies = p.role_policies.map(activations);
            let all = p
                .role_assignments
                .iter()
                .map(|a| (a, false))
                .chain(eligible.iter().map(|a| (a, true)));
            for (a, eligible) in all {
                let Some(def_id) = s(&a["roleDefinitionId"]) else {
                    continue;
                };
                let held: Eligibility = eligible.then(|| {
                    policies
                        .as_ref()
                        .and_then(|by_role| by_role.get(def_id).cloned())
                });
                let def = defs.get(def_id).copied().unwrap_or(&Value::Null);
                let name = s(&def["displayName"]).unwrap_or(def_id);
                let template = s(&def["templateId"]).or(Some(def_id));
                let principal = &a["principal"];
                let Some(pid) = s(&principal["id"]).or_else(|| s(&a["principalId"])) else {
                    continue;
                };
                let from = match s(&principal["@odata.type"]) {
                    Some("#microsoft.graph.user") => match user(census, principal, &mfa) {
                        Some(k) => k,
                        None => continue,
                    },
                    Some("#microsoft.graph.group") => {
                        let key = format!("group:{pid}");
                        let g = census.entry(
                            key.clone(),
                            NodeKind::Group,
                            s(&principal["displayName"]).unwrap_or(pid),
                        );
                        g.details["provider"] = json!("entra");
                        g.details["objectId"] = json!(pid);
                        key
                    }
                    Some("#microsoft.graph.servicePrincipal") => format!("sp:{pid}"),
                    _ => continue,
                };
                let scope = s(&a["directoryScopeId"]).unwrap_or("/");
                if scope != "/" {
                    census.scoped(
                        &from,
                        &format!(
                            "{} ({}{})",
                            clip(name, 150),
                            clip(scope, 120),
                            if eligible { ", eligible" } else { "" }
                        ),
                    );
                    continue;
                }
                census.role(
                    &from,
                    &format!("role:{def_id}"),
                    name,
                    role_privilege(template, name),
                    json!({
                        "provider": "entra",
                        "roleId": def_id,
                        "templateId": s(&def["templateId"]),
                        "builtIn": def["isBuiltIn"].as_bool(),
                    }),
                    held,
                );
            }
        }
        app_groups(r, apps, census);
        if let Some(p) = &r.people {
            for (gid, members) in &p.group_members {
                let group = format!("group:{gid}");
                if !census.ids.contains_key(&group) {
                    continue;
                }
                for m in members {
                    if s(&m["@odata.type"]).is_none_or(|t| t == "#microsoft.graph.user")
                        && let Some(u) = user(census, m, &mfa)
                    {
                        census.link(&u, &group, EdgeKind::CanActAs, None);
                    }
                }
            }
            pim_groups(p, &mfa, census);
        }
        // An app's owners can add a credential to it and sign in as it.
        for app in apps {
            let Some(id) = app.external_id.strip_prefix("sp:") else {
                continue;
            };
            for o in r.owners.get(id).into_iter().flatten().take(25) {
                let from = match s(&o["@odata.type"]) {
                    Some("#microsoft.graph.servicePrincipal") => match s(&o["id"]) {
                        Some(oid) => format!("sp:{oid}"),
                        None => continue,
                    },
                    Some("#microsoft.graph.user") | None => match user(census, o, &mfa) {
                        Some(k) => k,
                        None => continue,
                    },
                    Some(_) => continue,
                };
                census.link(&from, &app.external_id, EdgeKind::CanActAs, None);
            }
        }
        app_users(r, apps, &mfa, census, warnings);
        // Last, once everyone reported is in the census (sc-435).
        if let Some(p) = &r.people {
            kept(p, census);
        }
    }

    /// PIM for Groups (sc-429): a user eligible to be a member or owner of
    /// a group holding a role can act as it once activated (an owner can
    /// add themselves), so each gets an eligible edge to the group.
    fn pim_groups(p: &People<'_>, mfa: &HashMap<&str, bool>, census: &mut Census) {
        let mut groups: Vec<&String> = p.group_eligibilities.keys().collect();
        groups.sort();
        for gid in groups {
            let group = format!("group:{gid}");
            let Some(name) = census.ids.get(&group).map(|g| g.name.clone()) else {
                continue;
            };
            let policies = p.group_policies.get(gid).map(|l| activations(l));
            for e in &p.group_eligibilities[gid] {
                let fallback = json!({ "id": e["principalId"] });
                let principal = if e["principal"].is_object() {
                    &e["principal"]
                } else {
                    &fallback
                };
                if s(&principal["@odata.type"]).is_some_and(|t| t != "#microsoft.graph.user") {
                    continue;
                }
                let Some(u) = user(census, principal, mfa) else {
                    continue;
                };
                let access = s(&e["accessId"]).unwrap_or("member");
                let activation = policies.as_ref().and_then(|by| by.get(access).cloned());
                if let Some(i) = census.ids.get_mut(&u) {
                    push(
                        &mut i.details,
                        "eligibleGroups",
                        json!(format!("{} ({})", clip(&name, 150), clip(access, 20))),
                    );
                }
                census.link_as(&u, &group, EdgeKind::CanActAs, None, Some(activation));
            }
        }
    }

    /// The groups given app roles on the apps mapped (sc-435): each gets a
    /// "has scope on" edge to the app, with the roles' values as its scopes.
    /// Their members and PIM-eligible members are mapped like a role
    /// group's.
    fn app_groups(r: &Responses<'_>, apps: &[App], census: &mut Census) {
        let by_id = sps_by_id(r);
        for app in apps {
            let Some(sp) = app.external_id.strip_prefix("sp:") else {
                continue;
            };
            let mut by_group: BTreeMap<&str, (&str, BTreeSet<String>, Option<Privilege>)> =
                BTreeMap::new();
            for a in r.assigned_to.get(sp).into_iter().flatten() {
                let Some(gid) =
                    s(&a["principalId"]).filter(|_| s(&a["principalType"]) == Some("Group"))
                else {
                    continue;
                };
                let (role, privilege) = app_role(by_id.get(sp).copied(), a);
                let g = by_group.entry(gid).or_insert((
                    s(&a["principalDisplayName"]).unwrap_or(gid),
                    BTreeSet::new(),
                    None,
                ));
                g.1.insert(role);
                if level(privilege) > level(g.2) {
                    g.2 = privilege;
                }
            }
            for (gid, (name, roles, privilege)) in by_group {
                let key = format!("group:{gid}");
                let g = census.entry(key.clone(), NodeKind::Group, name);
                g.details["provider"] = json!("entra");
                g.details["objectId"] = json!(gid);
                for role in &roles {
                    push(
                        &mut g.details,
                        "appRoles",
                        json!(format!("{}: {role}", clip(&app.name, 100))),
                    );
                }
                census.link(&key, &app.external_id, EdgeKind::HasScopeOn, privilege);
                if let Some(&at) =
                    census
                        .seen
                        .get(&(key, app.external_id.clone(), EdgeKind::HasScopeOn))
                {
                    census.links[at].scopes = sorted(roles);
                }
            }
        }
    }

    /// The users given a privileged app role directly on the apps mapped
    /// (sc-439, [`assigned_users`]), up to [`super::MAX_APP_USERS`], the
    /// most privileged first: each gets a "has scope on" edge to each such
    /// app, with its roles there as the scopes, like a group given app
    /// roles ([`app_groups`]).
    fn app_users(
        r: &Responses<'_>,
        apps: &[App],
        mfa: &HashMap<&str, bool>,
        census: &mut Census,
        warnings: &mut Vec<String>,
    ) {
        let all = assigned_users(r);
        if all.len() > super::MAX_APP_USERS {
            warnings.push(format!(
                "{} users are given admin app roles directly: only the {} with the most privileged roles are mapped.",
                all.len(),
                super::MAX_APP_USERS
            ));
        }
        let mapped: HashSet<&str> = all
            .iter()
            .take(super::MAX_APP_USERS)
            .map(|u| u.0.as_str())
            .collect();
        let by_id = sps_by_id(r);
        for app in apps {
            let Some(sp) = app.external_id.strip_prefix("sp:") else {
                continue;
            };
            let mut by_user: BTreeMap<&str, (&str, BTreeSet<String>, Option<Privilege>)> =
                BTreeMap::new();
            for a in r.assigned_to.get(sp).into_iter().flatten() {
                let Some(uid) = s(&a["principalId"])
                    .filter(|_| s(&a["principalType"]) == Some("User"))
                    .filter(|u| mapped.contains(u))
                else {
                    continue;
                };
                let (role, privilege) = app_role(by_id.get(sp).copied(), a);
                let u = by_user.entry(uid).or_insert((
                    s(&a["principalDisplayName"]).unwrap_or(uid),
                    BTreeSet::new(),
                    None,
                ));
                u.1.insert(role);
                if level(privilege) > level(u.2) {
                    u.2 = privilege;
                }
            }
            for (uid, (name, roles, privilege)) in by_user {
                // Only the apps where their roles are privileged.
                if !privileged(privilege) {
                    continue;
                }
                let Some(key) = user(census, &json!({ "id": uid, "displayName": name }), mfa)
                else {
                    continue;
                };
                if let Some(u) = census.ids.get_mut(&key) {
                    for role in &roles {
                        push(
                            &mut u.details,
                            "appRoles",
                            json!(format!("{}: {role}", clip(&app.name, 100))),
                        );
                    }
                }
                census.link(&key, &app.external_id, EdgeKind::HasScopeOn, privilege);
                if let Some(&at) =
                    census
                        .seen
                        .get(&(key, app.external_id.clone(), EdgeKind::HasScopeOn))
                {
                    census.links[at].scopes = sorted(roles);
                }
            }
        }
    }

    /// Eligible edges kept from earlier syncs (sc-435): put back, marked
    /// stale, when their holder was reported (one that wasn't is kept as
    /// it was by [`super::apply`]); a role only they reach comes back as it
    /// was, with its edge to the tenant.
    fn kept(p: &People<'_>, census: &mut Census) {
        for k in &p.kept {
            if !census.ids.contains_key(&k.from) {
                continue;
            }
            if !census.ids.contains_key(&k.to) {
                if k.to_kind != NodeKind::Role {
                    continue;
                }
                let r = census.entry(k.to.clone(), NodeKind::Role, &k.to_name);
                r.privilege = k.to_privilege;
                r.details = k.to_details.clone();
                census.link(&k.to, "tenant", EdgeKind::HasScopeOn, k.to_privilege);
            }
            census.keep(&k.from, &k.to, k.activation.clone());
            if k.to_kind == NodeKind::Group {
                let name = census.ids[&k.to].name.clone();
                let head = format!("{} (", clip(&name, 150));
                let entry = k.from_details["eligibleGroups"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .find(|e| e.starts_with(&head))
                    .map_or_else(|| clip(&name, 150), str::to_owned);
                if let Some(i) = census.ids.get_mut(&k.from) {
                    push(&mut i.details, "eligibleGroups", json!(entry));
                    push(&mut i.details, "staleEligibleGroups", json!(entry));
                }
            }
        }
    }

    fn scope_name(resource: Option<&Value>, value: &str) -> String {
        let value = clip(value, 200);
        match resource {
            Some(r) if s(&r["appId"]) == Some(GRAPH_APP_ID) => value,
            Some(r) => match s(&r["displayName"]) {
                Some(n) => format!("{}: {value}", clip(n, 80)),
                None => value,
            },
            None => value,
        }
    }

    /// The tenant and its enterprise apps. An app is kept when it isn't
    /// Microsoft's own, or when it has been granted something.
    #[must_use]
    #[allow(clippy::too_many_lines)] // one app, field by field
    pub fn directory(r: &Responses<'_>, connection_name: &str, today: Date) -> Directory {
        let org = r.organization.unwrap_or(&Value::Null);
        let tenant_id = s(&org["id"]);
        let tenant_name = s(&org["displayName"]).map_or_else(
            || format!("Entra ID tenant ({connection_name})"),
            |n| format!("{n} (Entra ID)"),
        );
        let domain = org["verifiedDomains"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|d| d["isDefault"] == json!(true))
            .and_then(|d| s(&d["name"]));
        let by_id: HashMap<&str, &Value> = r
            .service_principals
            .iter()
            .filter_map(|sp| Some((s(&sp["id"])?, sp)))
            .collect();
        let apps_by_app_id: HashMap<&str, &Value> = r
            .applications
            .iter()
            .filter_map(|a| Some((s(&a["appId"])?, a)))
            .collect();
        let sign_ins: HashMap<&str, &Value> = r
            .sign_ins
            .into_iter()
            .flatten()
            .filter_map(|a| Some((s(&a["appId"])?, a)))
            .collect();
        // Delegated grants by client.
        let mut delegated: HashMap<&str, Vec<&Value>> = HashMap::new();
        for g in r.grants {
            if let Some(c) = s(&g["clientId"]) {
                delegated.entry(c).or_default().push(g);
            }
        }
        let mut apps = Vec::new();
        for sp in r.service_principals {
            let Some(id) = s(&sp["id"]) else { continue };
            let mut app_perms = BTreeSet::new();
            for a in r.assignments.get(id).into_iter().flatten() {
                let resource = s(&a["resourceId"]).and_then(|rid| by_id.get(rid).copied());
                let role = s(&a["appRoleId"]);
                // The all-zero role is "default access": no permission.
                let Some(role) = role.filter(|r| r.bytes().any(|b| b != b'0' && b != b'-')) else {
                    continue;
                };
                let value = resource
                    .and_then(|res| {
                        res["appRoles"]
                            .as_array()?
                            .iter()
                            .find(|x| s(&x["id"]) == Some(role))
                            .and_then(|x| s(&x["value"]))
                    })
                    .unwrap_or(role);
                app_perms.insert(scope_name(resource, value));
            }
            let mut delegated_perms = BTreeSet::new();
            let mut admin_consented = false;
            let mut users = BTreeSet::new();
            for g in delegated.get(id).into_iter().flatten() {
                let resource = s(&g["resourceId"]).and_then(|rid| by_id.get(rid).copied());
                for value in g["scope"].as_str().unwrap_or_default().split_whitespace() {
                    delegated_perms.insert(scope_name(resource, value));
                }
                if s(&g["consentType"]) == Some("AllPrincipals") {
                    admin_consented = true;
                } else if let Some(p) = s(&g["principalId"]) {
                    users.insert(p.to_owned());
                }
            }
            let granted = !app_perms.is_empty() || !delegated_perms.is_empty();
            if first_party(sp) && !granted {
                continue;
            }
            let mut creds: Vec<Credential> = Vec::new();
            let app_id = s(&sp["appId"]);
            if let Some(reg) = app_id.and_then(|a| apps_by_app_id.get(a)) {
                credentials(reg, "app_registration", &mut creds);
            }
            credentials(sp, "enterprise_app", &mut creds);
            let sso = s(&sp["preferredSingleSignOnMode"]).map(str::to_ascii_lowercase);
            let auth = if !app_perms.is_empty() {
                AuthMechanism::OauthAppOnly
            } else if !delegated_perms.is_empty() {
                AuthMechanism::OauthDelegated
            } else if sso.as_deref() == Some("saml") {
                AuthMechanism::SamlApp
            } else if sso.as_deref() == Some("oidc") {
                AuthMechanism::OidcApp
            } else if s(&sp["servicePrincipalType"]) == Some("ManagedIdentity") {
                AuthMechanism::ServiceAccount
            } else {
                AuthMechanism::Unknown
            };
            let own = tenant_id.is_some() && s(&sp["appOwnerOrganizationId"]) == tenant_id;
            let tenancy = if own || s(&sp["servicePrincipalType"]) == Some("ManagedIdentity") {
                Tenancy::SingleClient
            } else {
                Tenancy::MultiTenant
            };
            let sign_in = app_id.and_then(|a| sign_ins.get(a));
            let last = |key: &str| sign_in.and_then(|x| when(&x[key]["lastSignInDateTime"]));
            let last_used = last("lastSignInActivity");
            let owners: Vec<Value> = r
                .owners
                .get(id)
                .into_iter()
                .flatten()
                .take(25)
                .map(|o| {
                    json!({
                        "name": s(&o["displayName"]).map(|t| clip(t, 200)),
                        "principal": s(&o["userPrincipalName"]).map(|t| clip(t, 200)),
                        "kind": match s(&o["@odata.type"]) {
                            Some("#microsoft.graph.servicePrincipal") => "app",
                            Some("#microsoft.graph.user") | None => "user",
                            Some(_) => "other",
                        },
                    })
                })
                .collect();
            let mut scopes: BTreeSet<String> = app_perms.clone();
            scopes.extend(delegated_perms.iter().cloned());
            let publisher = s(&sp["verifiedPublisher"]["displayName"])
                .or_else(|| s(&sp["publisherName"]))
                .map(|t| clip(t, 200));
            let details = json!({
                "provider": "entra",
                "appId": app_id,
                "objectId": id,
                "publisher": publisher,
                "firstParty": first_party(sp),
                "type": s(&sp["servicePrincipalType"]),
                "singleSignOn": sso,
                "applicationPermissions": app_perms.iter().collect::<Vec<_>>(),
                "delegatedPermissions": delegated_perms.iter().collect::<Vec<_>>(),
                "adminConsent": admin_consented || !app_perms.is_empty(),
                "consentedUsers": users.len(),
                "owners": owners,
                "credentials": creds.iter().map(Credential::json).collect::<Vec<_>>(),
                "signIns": r.sign_ins.map(|_| json!({
                    "last": last_used.map(rfc3339),
                    "delegated": last("delegatedClientSignInActivity").map(rfc3339),
                    "appOnly": last("applicationAuthenticationClientSignInActivity").map(rfc3339),
                })),
            });
            apps.push(App {
                external_id: format!("sp:{id}"),
                name: s(&sp["displayName"]).unwrap_or(id).to_owned(),
                auth,
                scopes: sorted(scopes.clone()),
                admin_consent: admin_consented || !app_perms.is_empty(),
                tenancy,
                storage: (tenancy == Tenancy::MultiTenant).then_some(CredentialStorage::Vendor),
                enabled: sp["accountEnabled"] != json!(false),
                privilege: privilege_from_scopes(&sorted(scopes)),
                last_used_at: last_used,
                credential: Some(current(&creds, today)),
                details,
            });
        }
        apps.sort_by(|a, b| a.external_id.cmp(&b.external_id));
        let mut warnings = Vec::new();
        if r.organization.is_none() {
            warnings.push("Couldn't read the tenant (GET /organization).".to_owned());
        }
        if r.sign_ins.is_none() {
            warnings.push(if r.reports_unlicensed {
                format!("Apps' sign-in activity couldn't be read: {P1_NEEDED}. Their last use is kept as it was.")
            } else {
                "Sign-in activity couldn't be read (it needs AuditLog.Read.All and Entra ID P1 or P2): last use is kept as it was."
                    .to_owned()
            });
        }
        if apps.len() > super::MAX_APPS {
            warnings.push(format!(
                "Only the first {} of {} apps are mapped.",
                super::MAX_APPS,
                apps.len()
            ));
            apps.truncate(super::MAX_APPS);
        }
        let mut census = Census::default();
        people(r, &apps, &mut census, &mut warnings);
        let complete = r.people.as_ref().is_some_and(|p| p.complete);
        match &r.people {
            None => warnings.push(
                "Admin roles couldn't be read (they need RoleManagement.Read.Directory or Directory.Read.All): users, groups and roles were left as they were."
                    .to_owned(),
            ),
            Some(p) if !p.complete => warnings.push(
                "Some groups' members couldn't be read: users and groups not found were left as they were."
                    .to_owned(),
            ),
            Some(p) if p.registration.is_none() => warnings.push(if r.reports_unlicensed {
                format!("MFA registration couldn't be read: {P1_NEEDED}. Users' MFA is kept as it was.")
            } else {
                "MFA registration couldn't be read (it needs AuditLog.Read.All and Entra ID P1 or P2): users' MFA is kept as it was."
                    .to_owned()
            }),
            Some(_) => {}
        }
        if let Some(p) = &r.people {
            if p.role_eligibilities.is_none() {
                warnings.push(if p.unlicensed {
                    format!("{UNLICENSED}: only active role assignments and group memberships were mapped.")
                } else if p.stale.iter().any(|x| x == "role:") {
                    "PIM-eligible roles couldn't be read just now (Graph timed out or failed): the eligible roles from the last sync are kept, marked stale."
                        .to_owned()
                } else {
                    "PIM-eligible roles couldn't be read (they need RoleEligibilitySchedule.Read.Directory, and Entra ID P2 or ID Governance): only active role assignments were mapped."
                        .to_owned()
                });
            } else if p.role_policies.is_none()
                && p.role_eligibilities.is_some_and(|e| !e.is_empty())
            {
                warnings.push(
                    "PIM activation requirements couldn't be read (they need RoleManagementPolicy.Read.Directory): eligible roles are scored as if activating them needed nothing."
                        .to_owned(),
                );
            }
            if p.stale.iter().any(|x| x.starts_with("group:")) {
                warnings.push(
                    "Some groups' PIM-eligible members couldn't be read just now (Graph timed out or failed): their eligible members from the last sync are kept, marked stale."
                        .to_owned(),
                );
            }
        }
        let (identities, links) = census.finish(&mut warnings);
        let mut dir = Directory {
            provider: Provider::Entra,
            tenant_name,
            tenant_details: json!({
                "provider": "entra",
                "tenantId": tenant_id,
                "domain": domain,
            }),
            licence_needed: None,
            apps,
            identities,
            links,
            identities_complete: complete,
            last_use_complete: r.sign_ins.is_some(),
            keep_unseen: if complete {
                Vec::new()
            } else {
                IDENTITY_PREFIXES.to_vec()
            },
            removed: Vec::new(),
            stale_eligible: r.people.as_ref().map_or_else(Vec::new, |p| p.stale.clone()),
            warnings,
        };
        if r.reports_unlicensed {
            need_licence(&mut dir, P1_UNLICENSED);
        }
        if r.people.as_ref().is_some_and(|p| p.unlicensed) {
            need_licence(&mut dir, UNLICENSED);
        }
        dir
    }

    /// Adds `what` to the licences the tenant lacks, in the summary and on
    /// the tenant's node.
    fn need_licence(dir: &mut Directory, what: &str) {
        let text = match &dir.licence_needed {
            Some(t) if t.contains(what) => return,
            Some(t) => format!("{t}. {what}"),
            None => what.to_owned(),
        };
        dir.tenant_details["licenceNeeded"] = json!(text);
        dir.licence_needed = Some(text);
    }

    /// The licence the sign-in and MFA registration reports need (sc-439).
    pub const P1_NEEDED: &str = "the tenant needs Microsoft Entra ID P1 or P2";
    /// Why they weren't read when Graph says the tenant isn't licensed for
    /// them (sc-439).
    pub const P1_UNLICENSED: &str = "Sign-in activity and MFA registration couldn't be read: the tenant needs Microsoft Entra ID P1 or P2";

    /// Why PIM eligibility wasn't read when Graph says the tenant isn't
    /// licensed for it (sc-435).
    pub const UNLICENSED: &str = "PIM-eligible roles and groups couldn't be read: the tenant needs Microsoft Entra ID P2 or Microsoft Entra ID Governance";

    /// The users whose last sign-in is read (sc-422): their object IDs.
    #[must_use]
    pub fn user_ids(dir: &Directory) -> Vec<String> {
        dir.identities
            .iter()
            .filter(|i| i.kind == NodeKind::Identity)
            .filter_map(|i| i.external_id.strip_prefix("user:").map(str::to_owned))
            .collect()
    }

    /// Users' last sign-in, from `GET /users/{id}?$select=id,signInActivity`
    /// by object ID (sc-422); `None` when it couldn't be read (it needs
    /// AuditLog.Read.All, and Entra ID P1 or P2): their last use is then
    /// kept as it was, and `unlicensed` says Graph refused for want of
    /// the licence (sc-439). The last successful sign-in, interactive or
    /// not, else the later of the last interactive and non-interactive
    /// ones.
    #[allow(clippy::implicit_hasher)]
    pub fn sign_ins(dir: &mut Directory, found: Option<&HashMap<String, Value>>, unlicensed: bool) {
        let Some(found) = found else {
            dir.warnings.push(if unlicensed {
                format!("Users' last sign-in couldn't be read: {P1_NEEDED}. Their last use is kept as it was.")
            } else {
                "Users' last sign-in couldn't be read (it needs AuditLog.Read.All and Entra ID P1 or P2): their last use is kept as it was."
                    .to_owned()
            });
            if unlicensed {
                need_licence(dir, P1_UNLICENSED);
            }
            return;
        };
        for i in &mut dir.identities {
            let Some(a) = i
                .external_id
                .strip_prefix("user:")
                .and_then(|id| found.get(id))
                .map(|u| &u["signInActivity"])
                .filter(|a| a.is_object())
            else {
                continue;
            };
            let interactive = when(&a["lastSignInDateTime"]);
            let non_interactive = when(&a["lastNonInteractiveSignInDateTime"]);
            let successful = when(&a["lastSuccessfulSignInDateTime"]);
            let last = successful.or_else(|| interactive.max(non_interactive));
            if last.is_some() {
                i.last_used_at = last;
            }
            i.details["userSignIns"] = json!({
                "lastSuccessful": successful.map(rfc3339),
                "interactive": interactive.map(rfc3339),
                "nonInteractive": non_interactive.map(rfc3339),
            });
        }
    }
}

/// Google Workspace (Admin SDK Directory and Reports APIs).
pub mod google {
    use std::collections::{HashSet, VecDeque};

    use super::{
        App, AuthMechanism, BTreeMap, BTreeSet, Census, CredentialStorage, Directory, EdgeKind,
        HashMap, IDENTITY_PREFIXES, Mfa, NodeKind, OffsetDateTime, Privilege, Provider, Tenancy,
        Value, clip, json, privilege_from_scopes, put, rfc3339, s, sorted, when,
    };

    /// What the Admin SDK returned.
    #[derive(Debug, Default)]
    pub struct Responses<'a> {
        /// The primary domain, if known.
        pub domain: Option<&'a str>,
        /// The OAuth clients users hold tokens for: [`grants`] of each
        /// user's `tokens.list`, or those kept across runs.
        pub clients: Vec<Grants>,
        /// Admin roles and who holds them; `None` when not read.
        pub people: Option<People<'a>>,
        /// Admin audit events `AUTHORIZE_API_CLIENT_ACCESS` and
        /// `REMOVE_API_CLIENT_ACCESS` (activities, any order); `None` when
        /// they couldn't be read.
        pub delegation: Option<&'a [Value]>,
        /// Token audit `activity` events; `None` when not read.
        pub token_activity: Option<&'a [Value]>,
        pub warnings: Vec<String>,
    }

    /// The tokens users have granted one OAuth client.
    #[derive(Debug, Clone, Default, PartialEq)]
    pub struct Grants {
        pub client_id: String,
        pub name: Option<String>,
        pub scopes: BTreeSet<String>,
        pub users: usize,
        /// Up to 25 of their emails.
        pub some_users: Vec<String>,
        pub native: bool,
        pub anonymous: bool,
    }

    /// The clients of users' `tokens.list` items (each user's email and
    /// items), by client.
    #[must_use]
    pub fn grants(tokens: &[(String, Vec<Value>)]) -> Vec<Grants> {
        let mut clients: BTreeMap<String, (Grants, BTreeSet<String>)> = BTreeMap::new();
        for (user, items) in tokens {
            for t in items {
                let Some(id) = s(&t["clientId"]) else {
                    continue;
                };
                let id = clip(id, 250);
                let (c, users) = clients.entry(id.clone()).or_insert_with(|| {
                    (
                        Grants {
                            client_id: id,
                            ..Grants::default()
                        },
                        BTreeSet::new(),
                    )
                });
                if c.name.is_none() {
                    c.name = s(&t["displayText"]).map(|n| clip(n, 200));
                }
                c.scopes.extend(
                    t["scopes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(s)
                        .map(|x| clip(x, 300)),
                );
                users.insert(user.clone());
                c.native |= t["nativeApp"] == json!(true);
                c.anonymous |= t["anonymous"] == json!(true);
            }
        }
        clients
            .into_values()
            .map(|(mut c, users)| {
                c.users = users.len();
                c.some_users = users.into_iter().take(25).collect();
                c
            })
            .collect()
    }

    /// Who holds Google Workspace's admin roles (sc-415).
    #[derive(Debug, Default)]
    pub struct People<'a> {
        /// Users with `isAdmin=true` or `isDelegatedAdmin=true` (any order,
        /// maybe twice).
        pub admins: &'a [Value],
        /// `roles.list`; `None` when it couldn't be read (the connection
        /// lacks `admin.directory.rolemanagement.readonly`): super admins
        /// still come from `isAdmin`.
        pub roles: Option<&'a [Value]>,
        /// `roleAssignments.list`.
        pub assignments: &'a [Value],
        /// By group ID: the group (`groups.get`) and its members
        /// (`members.list`), for groups holding a role.
        pub groups: HashMap<String, (Value, Vec<Value>)>,
        /// Whether every part was read.
        pub complete: bool,
    }

    /// What a Google admin role gives: super admin owns; a role whose
    /// privileges only retrieve, or named a reader, reads; others
    /// administer.
    #[must_use]
    pub fn role_privilege(role: &Value) -> Privilege {
        if role["isSuperAdminRole"] == json!(true) {
            return Privilege::Owner;
        }
        let privileges: Vec<&str> = role["rolePrivileges"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| s(&p["privilegeName"]))
            .collect();
        let reads = !privileges.is_empty()
            && privileges
                .iter()
                .all(|p| p.ends_with("_RETRIEVE") || p.contains("READ"));
        let name = s(&role["roleName"])
            .unwrap_or_default()
            .to_ascii_lowercase();
        if reads || name.contains("reader") {
            Privilege::Read
        } else {
            Privilege::Admin
        }
    }

    /// A user, from `users.list` (or only a group member's ID and email).
    fn user(c: &mut Census, u: &Value) -> Option<String> {
        let id = s(&u["id"])?;
        let key = format!("user:{id}");
        let email = s(&u["primaryEmail"]).or_else(|| s(&u["email"]));
        let name = s(&u["name"]["fullName"]).or(email).unwrap_or(id);
        let i = c.entry(key.clone(), NodeKind::Identity, name);
        if let Some(suspended) = u["suspended"].as_bool() {
            i.enabled = Some(!suspended);
        }
        if let Some(enrolled) = u["isEnrolledIn2Sv"].as_bool() {
            // Once enrolled, Google asks for the second step at sign-in.
            i.mfa = Some(if enrolled {
                Mfa::Enforced
            } else {
                Mfa::NotEnforced
            });
        }
        // Google says 1970 for never.
        if let Some(t) = when(&u["lastLoginTime"]).filter(|t| t.year() > 1970) {
            i.last_used_at = Some(t);
        }
        let d = &mut i.details;
        d["provider"] = json!("google_workspace");
        d["userId"] = json!(id);
        put(d, "principal", json!(email.map(|t| clip(t, 200))));
        for (field, key) in [
            ("isAdmin", "superAdmin"),
            ("isDelegatedAdmin", "delegatedAdmin"),
            ("isEnrolledIn2Sv", "enrolledIn2Sv"),
            ("isEnforcedIn2Sv", "enforcedIn2Sv"),
        ] {
            put(d, key, json!(u[field].as_bool()));
        }
        Some(key)
    }

    /// The admin roles held, and by whom: users, and groups and their
    /// members.
    #[allow(clippy::too_many_lines)] // admins, assignments, groups
    fn people(p: &People<'_>, census: &mut Census) {
        let by_id: HashMap<&str, &Value> = p
            .admins
            .iter()
            .filter_map(|u| Some((s(&u["id"])?, u)))
            .collect();
        let roles: HashMap<&str, &Value> = p
            .roles
            .into_iter()
            .flatten()
            .filter_map(|r| Some((s(&r["roleId"])?, r)))
            .collect();
        let role_details = |id: &str, r: &Value| {
            json!({
                "provider": "google_workspace",
                "roleId": id,
                "superAdmin": r["isSuperAdminRole"] == json!(true),
                "system": r["isSystemRole"].as_bool(),
            })
        };
        // Super admins, whatever the role assignments say.
        let super_role = roles
            .iter()
            .find(|(_, r)| r["isSuperAdminRole"] == json!(true))
            .map(|(id, r)| (format!("role:{id}"), *r));
        for u in p.admins.iter().filter(|u| u["isAdmin"] == json!(true)) {
            let Some(key) = user(census, u) else {
                continue;
            };
            match &super_role {
                Some((role, r)) => census.role(
                    &key,
                    role,
                    s(&r["roleName"]).unwrap_or("Super Admin"),
                    Privilege::Owner,
                    role_details(&role[5..], r),
                    None,
                ),
                None => census.role(
                    &key,
                    "role:super-admin",
                    "Super Admin",
                    Privilege::Owner,
                    json!({ "provider": "google_workspace", "superAdmin": true }),
                    None,
                ),
            }
        }
        if p.roles.is_none() {
            return;
        }
        for a in p.assignments {
            let (Some(role_id), Some(to)) = (s(&a["roleId"]), s(&a["assignedTo"])) else {
                continue;
            };
            let role = roles.get(role_id).copied().unwrap_or(&Value::Null);
            let name = s(&role["roleName"]).unwrap_or(role_id);
            let from = if s(&a["assigneeType"]) == Some("group") {
                let key = format!("group:{to}");
                let g = p.groups.get(to).map(|(g, _)| g);
                let gname = g
                    .and_then(|g| s(&g["name"]).or_else(|| s(&g["email"])))
                    .unwrap_or(to);
                let i = census.entry(key.clone(), NodeKind::Group, gname);
                i.details["provider"] = json!("google_workspace");
                i.details["groupId"] = json!(to);
                put(
                    &mut i.details,
                    "email",
                    json!(g.and_then(|g| s(&g["email"]))),
                );
                key
            } else if let Some(u) = by_id.get(to) {
                match user(census, u) {
                    Some(k) => k,
                    None => continue,
                }
            } else {
                let key = format!("user:{to}");
                census.entry(key.clone(), NodeKind::Identity, to).details =
                    json!({ "provider": "google_workspace", "userId": to });
                key
            };
            if s(&a["scopeType"]).is_some_and(|t| t != "CUSTOMER") {
                let unit = s(&a["orgUnitId"]).unwrap_or("an organizational unit");
                census.scoped(&from, &format!("{} ({})", clip(name, 150), clip(unit, 120)));
                continue;
            }
            census.role(
                &from,
                &format!("role:{role_id}"),
                name,
                role_privilege(role),
                role_details(role_id, role),
                None,
            );
        }
        // The groups holding a role, then the groups in them (sc-422),
        // each once however they nest.
        let mut queue: VecDeque<String> = p
            .groups
            .keys()
            .filter(|g| census.ids.contains_key(&format!("group:{g}")))
            .cloned()
            .collect();
        let mut done: HashSet<String> = queue.iter().cloned().collect();
        while let Some(gid) = queue.pop_front() {
            let group = format!("group:{gid}");
            let Some((_, members)) = p.groups.get(&gid) else {
                continue;
            };
            for m in members {
                match s(&m["type"]) {
                    Some("GROUP") => {
                        let Some(inner) = s(&m["id"]) else { continue };
                        let key = format!("group:{inner}");
                        let found = p.groups.get(inner).map(|(g, _)| g);
                        let name = found
                            .and_then(|g| s(&g["name"]))
                            .or_else(|| s(&m["email"]))
                            .unwrap_or(inner);
                        let i = census.entry(key.clone(), NodeKind::Group, name);
                        i.details["provider"] = json!("google_workspace");
                        i.details["groupId"] = json!(inner);
                        put(&mut i.details, "email", json!(s(&m["email"])));
                        census.link(&key, &group, EdgeKind::CanActAs, None);
                        if done.insert(inner.to_owned()) {
                            queue.push_back(inner.to_owned());
                        }
                    }
                    Some("USER") | None => {
                        let found = s(&m["id"]).and_then(|id| by_id.get(id).copied());
                        if let Some(u) = user(census, found.unwrap_or(m)) {
                            census.link(&u, &group, EdgeKind::CanActAs, None);
                        }
                    }
                    Some(_) => {}
                }
            }
        }
    }

    /// A domain-wide delegation client reaches every user's data: one
    /// level more than a user's grant of the same scopes.
    pub(super) fn delegated_privilege(scopes: &[String]) -> Option<Privilege> {
        privilege_from_scopes(scopes).map(|p| match p {
            Privilege::Write => Privilege::Admin,
            Privilege::Admin | Privilege::Owner => Privilege::Owner,
            other => other,
        })
    }

    fn param<'v>(event: &'v Value, name: &str) -> Option<&'v Value> {
        event["parameters"]
            .as_array()?
            .iter()
            .find(|p| p["name"].as_str() == Some(name))
    }

    fn param_text(event: &Value, name: &str) -> Option<String> {
        s(&param(event, name)?["value"]).map(str::to_owned)
    }

    fn param_list(event: &Value, name: &str) -> Vec<String> {
        let Some(p) = param(event, name) else {
            return Vec::new();
        };
        if let Some(list) = p["multiValue"].as_array() {
            return list.iter().filter_map(s).map(|t| clip(t, 300)).collect();
        }
        p["value"]
            .as_str()
            .unwrap_or_default()
            .split([',', ' '])
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| clip(t, 300))
            .collect()
    }

    /// Each event of the activities, with its time.
    fn events(activities: &[Value]) -> Vec<(OffsetDateTime, &Value)> {
        let mut out: Vec<(OffsetDateTime, &Value)> = activities
            .iter()
            .filter_map(|a| Some((when(&a["id"]["time"])?, a)))
            .flat_map(|(t, a)| {
                a["events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(move |e| (t, e))
            })
            .collect();
        out.sort_by_key(|(t, _)| *t);
        out
    }

    /// The domain, the OAuth clients users have granted tokens to, and the
    /// domain-wide delegation clients.
    #[must_use]
    #[allow(clippy::too_many_lines)] // tokens, audit log, delegation
    pub fn directory(r: &Responses<'_>, connection_name: &str) -> Directory {
        let tenant_name = r.domain.map_or_else(
            || format!("Google Workspace ({connection_name})"),
            |d| format!("{d} (Google Workspace)"),
        );
        let clients: BTreeMap<&str, &Grants> = r
            .clients
            .iter()
            .map(|c| (c.client_id.as_str(), c))
            .collect();
        // Last use and the APIs called, from the token audit log.
        let mut used: BTreeMap<String, (OffsetDateTime, BTreeSet<String>)> = BTreeMap::new();
        for (t, e) in events(r.token_activity.unwrap_or_default()) {
            if e["name"].as_str() != Some("activity") {
                continue;
            }
            let Some(client) = param_text(e, "client_id") else {
                continue;
            };
            let entry = used.entry(client).or_insert((t, BTreeSet::new()));
            entry.0 = entry.0.max(t);
            if let Some(api) = param_text(e, "api_name")
                && entry.1.len() < 50
            {
                entry.1.insert(clip(&api, 100));
            }
        }
        // Domain-wide delegation, replayed oldest first.
        let mut delegated: BTreeMap<String, (Vec<String>, OffsetDateTime)> = BTreeMap::new();
        let mut removed = Vec::new();
        for (t, e) in events(r.delegation.unwrap_or_default()) {
            let Some(client) = param_text(e, "API_CLIENT_NAME") else {
                continue;
            };
            match e["name"].as_str() {
                Some("AUTHORIZE_API_CLIENT_ACCESS") => {
                    delegated.insert(client, (param_list(e, "API_SCOPES"), t));
                }
                Some("REMOVE_API_CLIENT_ACCESS") => {
                    delegated.remove(&client);
                    removed.push(format!("dwd:{client}"));
                }
                _ => {}
            }
        }
        let mut apps = Vec::new();
        for (id, c) in &clients {
            let last = used.get(*id);
            let scopes = sorted(c.scopes.clone());
            apps.push(App {
                external_id: format!("client:{id}"),
                name: c.name.clone().unwrap_or_else(|| (*id).to_owned()),
                auth: AuthMechanism::OauthDelegated,
                privilege: privilege_from_scopes(&scopes),
                scopes,
                admin_consent: false,
                tenancy: Tenancy::MultiTenant,
                storage: Some(CredentialStorage::Vendor),
                enabled: true,
                last_used_at: last.map(|l| l.0),
                credential: None,
                details: json!({
                    "provider": "google_workspace",
                    "clientId": id,
                    "users": c.users,
                    "someUsers": c.some_users,
                    "nativeApp": c.native,
                    "anonymous": c.anonymous,
                    "usedApis": last.map(|l| l.1.iter().collect::<Vec<_>>()),
                }),
            });
        }
        for (id, (scopes, at)) in &delegated {
            let name = clients
                .get(id.as_str())
                .and_then(|c| c.name.clone())
                .unwrap_or_else(|| id.clone());
            let last = used.get(id);
            let scopes = sorted(scopes.iter().cloned().collect());
            apps.push(App {
                external_id: format!("dwd:{id}"),
                name: format!("{name} (domain-wide delegation)"),
                auth: AuthMechanism::ServiceAccount,
                privilege: delegated_privilege(&scopes),
                scopes,
                admin_consent: true,
                tenancy: Tenancy::SingleClient,
                storage: None,
                enabled: true,
                last_used_at: last.map(|l| l.0),
                credential: None,
                details: json!({
                    "provider": "google_workspace",
                    "clientId": id,
                    "domainWideDelegation": true,
                    "authorizedAt": rfc3339(*at),
                    "usedApis": last.map(|l| l.1.iter().collect::<Vec<_>>()),
                }),
            });
        }
        apps.sort_by(|a, b| a.external_id.cmp(&b.external_id));
        let mut warnings = r.warnings.clone();
        if r.delegation.is_none() {
            warnings.push(
                "Domain-wide delegation couldn't be read from the admin audit log: delegation clients were left as they were."
                    .to_owned(),
            );
        }
        if r.token_activity.is_none() {
            warnings.push(
                "Token activity couldn't be read from the audit log: last use is kept as it was."
                    .to_owned(),
            );
        }
        if apps.len() > super::MAX_APPS {
            warnings.push(format!(
                "Only the first {} of {} apps are mapped.",
                super::MAX_APPS,
                apps.len()
            ));
            apps.truncate(super::MAX_APPS);
        }
        let mut census = Census::default();
        if let Some(p) = &r.people {
            people(p, &mut census);
        }
        let complete = r
            .people
            .as_ref()
            .is_some_and(|p| p.complete && p.roles.is_some());
        match &r.people {
            None => warnings.push(
                "Admins couldn't be read: users, groups and roles were left as they were.".to_owned(),
            ),
            Some(p) if p.roles.is_none() => warnings.push(
                "Admin roles couldn't be read (sign in to the connection again to grant admin.directory.rolemanagement.readonly and admin.directory.group.readonly): only super admins were mapped, and other users, groups and roles were left as they were."
                    .to_owned(),
            ),
            Some(p) if !p.complete => warnings.push(
                "Some groups couldn't be read: users and groups not found were left as they were."
                    .to_owned(),
            ),
            Some(_) => {}
        }
        let (identities, links) = census.finish(&mut warnings);
        let mut keep_unseen = vec!["dwd:"];
        if !complete {
            keep_unseen.extend(IDENTITY_PREFIXES);
        }
        Directory {
            provider: Provider::GoogleWorkspace,
            tenant_name,
            tenant_details: json!({ "provider": "google_workspace", "domain": r.domain }),
            apps,
            identities,
            links,
            identities_complete: complete,
            // The audit log keeps six months, and only a page or so is read.
            last_use_complete: false,
            // Delegation isn't all in the log: keep what it doesn't show
            // removed (and what a person added, sc-415).
            keep_unseen,
            stale_eligible: Vec::new(),
            licence_needed: None,
            removed: if r.delegation.is_some() {
                removed
            } else {
                Vec::new()
            },
            warnings,
        }
    }
}

/// Keeps what one provider connection reported in `org`'s map: a tenant
/// node, a node per app and an edge `app has_scope_on tenant`, refreshed by
/// each sync. Nodes and edges of this connection's that are no longer
/// reported are removed (a node something hand-made points at is disabled
/// instead). Run in system scope; the caller has checked `risk:manage`
/// (or is a workflow).
#[allow(clippy::too_many_lines)] // the nodes, then what's gone
pub async fn apply(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    connection: (Uuid, &str),
    dir: &Directory,
) -> GrcResult<ProviderSummary> {
    let source = dir.provider.source();
    let mut run = Run::new(conn, ctx, org);
    run.edge_ref = Some(connection.0);
    let mut tenant = Facts::new(
        source,
        Some(connection.0),
        NodeKind::Tenant,
        &dir.tenant_name,
    );
    tenant.external_id = Some("tenant");
    tenant.criticality = Some(Criticality::Critical);
    let desc = format!(
        "Read from {} through the {} connection.",
        dir.provider.label(),
        connection.1
    );
    tenant.description = Some(&desc);
    tenant.details = Some(&dir.tenant_details);
    let tenant = run.node(tenant).await?;
    let mut by_ref: HashMap<&str, Uuid> = HashMap::new();
    by_ref.insert("tenant", tenant);
    let app_desc = format!("An app in {}.", dir.tenant_name);
    for app in &dir.apps {
        let mut f = Facts::new(source, Some(connection.0), NodeKind::App, &app.name);
        f.external_id = Some(&app.external_id);
        f.auth = Some(app.auth);
        f.privilege = app.privilege;
        // The grants are the provider's facts: a new one raises it.
        f.privilege_is_fact = true;
        f.scopes = &app.scopes;
        f.tenancy = Some(app.tenancy);
        f.storage = app.storage;
        f.status = Some(if app.enabled {
            NodeStatus::Active
        } else {
            NodeStatus::Disabled
        });
        f.last_used_at = app.last_used_at;
        f.last_used_partial = !dir.last_use_complete;
        f.admin_consent = Some(app.admin_consent);
        f.credential = app.credential;
        f.details = Some(&app.details);
        f.description = Some(&app_desc);
        let node = run.node(f).await?;
        by_ref.insert(&app.external_id, node);
        run.edge(
            node,
            tenant,
            EdgeKind::HasScopeOn,
            app.privilege,
            &app.scopes,
        )
        .await?;
    }
    for i in &dir.identities {
        let mut f = Facts::new(source, Some(connection.0), i.kind, &i.name);
        f.external_id = Some(&i.external_id);
        f.privilege = i.privilege;
        // Roles' privilege is the provider's fact; a user's or group's only
        // when every role was read (and no eligibility was kept stale).
        f.privilege_is_fact =
            i.kind == NodeKind::Role || (dir.identities_complete && dir.stale_eligible.is_empty());
        f.status = i.enabled.map(|e| {
            if e {
                NodeStatus::Active
            } else {
                NodeStatus::Disabled
            }
        });
        f.mfa = i.mfa;
        f.last_used_at = i.last_used_at;
        f.last_used_partial = true;
        f.details = Some(&i.details);
        let desc = format!(
            "{} in {}.",
            match i.kind {
                NodeKind::Role => "An admin role",
                NodeKind::Group => "A group holding an admin role or app roles (or in one)",
                _ =>
                    "A privileged user (holding or eligible for an admin role, in a group with app roles, or owning an app)",
            },
            dir.tenant_name
        );
        f.description = Some(&desc);
        let node = run.node(f).await?;
        by_ref.insert(&i.external_id, node);
    }
    for l in &dir.links {
        if let (Some(&a), Some(&b)) = (by_ref.get(l.from.as_str()), by_ref.get(l.to.as_str())) {
            run.edge_as(
                a,
                b,
                l.kind,
                l.privilege,
                &l.scopes,
                l.eligible,
                l.activation.as_ref(),
                l.stale,
            )
            .await?;
        }
    }
    if !dir.stale_eligible.is_empty() {
        keep_stale(&mut run, org, connection.0, source, &dir.stale_eligible).await?;
    }
    // Kept though not reported (delegation the audit log no longer shows,
    // identities that couldn't be read), with their edges.
    if !dir.keep_unseen.is_empty() {
        let prefixes: Vec<&str> = dir.keep_unseen.clone();
        let kept: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
            "SELECT n.id, e.id FROM grc_access_nodes n \
               LEFT JOIN grc_access_edges e ON (e.from_node = n.id OR e.to_node = n.id) \
                    AND e.imported AND e.source_ref = $2 \
              WHERE n.org_id = $1 AND n.source = $3 AND n.source_ref = $2 \
                AND EXISTS (SELECT 1 FROM unnest($4::text[]) p WHERE starts_with(n.external_id, p)) \
                AND NOT (n.external_id = ANY ($5))",
        )
        .bind(org)
        .bind(connection.0)
        .bind(source)
        .bind(&prefixes)
        .bind(&dir.removed)
        .fetch_all(&mut *run.conn)
        .await?;
        for (node, edge) in kept {
            if !run.nodes.contains(&node) {
                run.nodes.push(node);
            }
            if let Some(e) = edge
                && !run.edges.contains(&e)
            {
                run.edges.push(e);
            }
        }
    }
    let Run {
        conn,
        nodes,
        edges,
        summary: s,
        ..
    } = run;
    let edges_removed = sqlx::query(
        "DELETE FROM grc_access_edges WHERE org_id = $1 AND imported AND source_ref = $2 \
            AND NOT (id = ANY ($3))",
    )
    .bind(org)
    .bind(connection.0)
    .bind(&edges)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    let (removed, disabled) = prune(&mut *conn, org, source, Some(connection.0), &nodes).await?;
    let summary = ProviderSummary {
        connection_id: connection.0,
        connection_name: connection.1.to_owned(),
        provider: source_key(dir.provider).to_owned(),
        synced: true,
        apps: dir.apps.len(),
        identities: dir.identities.len(),
        nodes_added: s.nodes_added,
        nodes_updated: s.nodes_updated,
        nodes_removed: removed,
        nodes_disabled: disabled,
        edges_added: s.edges_added,
        edges_removed,
        warnings: dir.warnings.clone(),
        licence_needed: dir.licence_needed.clone(),
    };
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_access_map.provider_synced")
            .org(org)
            .target("connection", connection.0)
            .details(json!({
                "provider": summary.provider,
                "apps": summary.apps,
                "identities": summary.identities,
                "nodesAdded": summary.nodes_added,
                "nodesUpdated": summary.nodes_updated,
                "nodesRemoved": summary.nodes_removed,
                "nodesDisabled": summary.nodes_disabled,
                "edgesAdded": summary.edges_added,
                "edgesRemoved": summary.edges_removed,
            })),
    )
    .await?;
    Ok(summary)
}

/// The eligible edges from earlier syncs to the roles and groups
/// `prefixes` name (see [`Directory::stale_eligible`], sc-435), with what
/// the census needs to put them back: read before
/// [`entra::directory`], so the holders' details stay in step with the
/// edges kept.
pub async fn stale_links(
    conn: &mut PgConnection,
    org: Uuid,
    connection: Uuid,
    source: Source,
    prefixes: &[String],
) -> GrcResult<Vec<KeptLink>> {
    type Row = (
        String,
        String,
        NodeKind,
        String,
        Option<Privilege>,
        Option<Value>,
        Option<Value>,
        Option<sqlx::types::Json<Activation>>,
    );
    if prefixes.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT f.external_id, t.external_id, t.kind, t.name, t.privilege, t.provider_details, \
                f.provider_details, e.activation \
           FROM grc_access_edges e \
           JOIN grc_access_nodes f ON f.id = e.from_node \
           JOIN grc_access_nodes t ON t.id = e.to_node \
          WHERE e.org_id = $1 AND e.imported AND e.eligible AND e.kind = $4 AND e.source_ref = $2 \
            AND f.source = $3 AND f.source_ref = $2 AND t.source = $3 AND t.source_ref = $2 \
            AND f.external_id IS NOT NULL AND t.external_id IS NOT NULL \
            AND EXISTS (SELECT 1 FROM unnest($5::text[]) p WHERE t.external_id = p OR (right(p, 1) = ':' AND starts_with(t.external_id, p))) \
          ORDER BY f.external_id, t.external_id",
    )
    .bind(org)
    .bind(connection)
    .bind(source)
    .bind(EdgeKind::CanActAs)
    .bind(prefixes)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| KeptLink {
            from: r.0,
            to: r.1,
            to_kind: r.2,
            to_name: r.3,
            to_privilege: r.4,
            to_details: r.5.unwrap_or_else(|| json!({})),
            from_details: r.6.unwrap_or_else(|| json!({})),
            activation: r.7.map(|a| a.0),
        })
        .collect())
}

/// Eligibility that couldn't be read just now (sc-429): the eligible edges
/// to the roles and groups `prefixes` name, from earlier syncs and not
/// reported this time, are kept and marked stale. A node at their ends that
/// wasn't reported is kept as it was, with its edges (a role's to the
/// tenant).
async fn keep_stale(
    run: &mut Run<'_>,
    org: Uuid,
    connection: Uuid,
    source: Source,
    prefixes: &[String],
) -> GrcResult<()> {
    let stale: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT e.id, e.from_node, e.to_node FROM grc_access_edges e \
           JOIN grc_access_nodes t ON t.id = e.to_node \
          WHERE e.org_id = $1 AND e.imported AND e.eligible AND e.source_ref = $2 \
            AND t.source = $3 AND t.source_ref = $2 AND NOT (e.id = ANY ($4)) \
            AND EXISTS (SELECT 1 FROM unnest($5::text[]) p WHERE t.external_id = p OR (right(p, 1) = ':' AND starts_with(t.external_id, p)))",
    )
    .bind(org)
    .bind(connection)
    .bind(source)
    .bind(&run.edges)
    .bind(prefixes)
    .fetch_all(&mut *run.conn)
    .await?;
    if stale.is_empty() {
        return Ok(());
    }
    let ids: Vec<Uuid> = stale.iter().map(|e| e.0).collect();
    sqlx::query("UPDATE grc_access_edges SET stale = true, updated_at = now() WHERE id = ANY ($1)")
        .bind(&ids)
        .execute(&mut *run.conn)
        .await?;
    run.edges.extend(ids);
    let unseen: Vec<Uuid> = stale
        .iter()
        .flat_map(|e| [e.1, e.2])
        .filter(|n| !run.nodes.contains(n))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if unseen.is_empty() {
        return Ok(());
    }
    let edges: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM grc_access_edges WHERE org_id = $1 AND imported AND source_ref = $2 \
            AND (from_node = ANY ($3) OR to_node = ANY ($3))",
    )
    .bind(org)
    .bind(connection)
    .bind(&unseen)
    .fetch_all(&mut *run.conn)
    .await?;
    for e in edges {
        if !run.edges.contains(&e) {
            run.edges.push(e);
        }
    }
    run.nodes.extend(unseen);
    Ok(())
}

/// Removes `source` nodes of `connection` (or, with `None`, of any
/// connection not in `keep_connections`, via [`prune_connections`]) that
/// aren't in `seen`. One with a hand-made edge, or a risk raised from it,
/// is disabled instead, so nothing a person added goes with it. Returns
/// (removed, disabled).
async fn prune(
    conn: &mut PgConnection,
    org: Uuid,
    source: Source,
    connection: Option<Uuid>,
    seen: &[Uuid],
) -> GrcResult<(u64, u64)> {
    let gone: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT n.id, EXISTS (SELECT 1 FROM grc_access_edges e \
                               WHERE (e.from_node = n.id OR e.to_node = n.id) AND NOT e.imported) \
                   OR EXISTS (SELECT 1 FROM grc_risks r WHERE r.source = 'access_map' AND r.source_ref = n.id) \
           FROM grc_access_nodes n \
          WHERE n.org_id = $1 AND n.source = $2 AND ($3::uuid IS NULL OR n.source_ref = $3) \
            AND NOT (n.id = ANY ($4))",
    )
    .bind(org)
    .bind(source)
    .bind(connection)
    .bind(seen)
    .fetch_all(&mut *conn)
    .await?;
    let (keep, drop): (Vec<_>, Vec<_>) = gone.into_iter().partition(|(_, held)| *held);
    let keep: Vec<Uuid> = keep.into_iter().map(|(id, _)| id).collect();
    let drop: Vec<Uuid> = drop.into_iter().map(|(id, _)| id).collect();
    let removed = sqlx::query("DELETE FROM grc_access_nodes WHERE id = ANY ($1)")
        .bind(&drop)
        .execute(&mut *conn)
        .await?
        .rows_affected();
    // Their imported edges go; the hand-made ones stay with the node.
    sqlx::query("DELETE FROM grc_access_edges WHERE imported AND (from_node = ANY ($1) OR to_node = ANY ($1))")
        .bind(&keep)
        .execute(&mut *conn)
        .await?;
    let disabled = sqlx::query(
        "UPDATE grc_access_nodes SET status = 'disabled', disabled_by_import = true, updated_at = now() \
          WHERE id = ANY ($1) AND status = 'active'",
    )
    .bind(&keep)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    Ok((removed, disabled))
}

/// Removes the identity-provider nodes of connections that are no longer
/// read (deleted, or no longer the organization's): those whose
/// connection isn't in `live`. Returns (removed, disabled).
pub async fn prune_connections(
    conn: &mut PgConnection,
    org: Uuid,
    live: &[Uuid],
) -> GrcResult<(u64, u64)> {
    let stale: Vec<(Source, Uuid)> = sqlx::query_as(
        "SELECT DISTINCT source, source_ref FROM grc_access_nodes \
          WHERE org_id = $1 AND source IN ('entra', 'google_workspace') AND source_ref IS NOT NULL \
            AND NOT (source_ref = ANY ($2))",
    )
    .bind(org)
    .bind(live)
    .fetch_all(&mut *conn)
    .await?;
    let mut total = (0, 0);
    for (source, connection) in stale {
        sqlx::query(
            "DELETE FROM grc_access_edges WHERE org_id = $1 AND imported AND source_ref = $2",
        )
        .bind(org)
        .bind(connection)
        .execute(&mut *conn)
        .await?;
        let (r, d) = prune(&mut *conn, org, source, Some(connection), &[]).await?;
        total.0 += r;
        total.1 += d;
    }
    Ok(total)
}

/// A client's kept tokens: its ID, name, scopes, users, some of them, and
/// whether native or anonymous.
type TokenRow = (
    String,
    Option<String>,
    Vec<String>,
    i64,
    Vec<String>,
    bool,
    bool,
);
/// A node's organization, source, connection, `external_id` and name.
type TenantRow = (Uuid, Source, Option<Uuid>, Option<String>, String);

/// Where a connection's read of its users goes on from (sc-415): Google's
/// `users.list` page token, or `None` to start from the first user.
pub async fn user_cursor(conn: &mut PgConnection, connection: Uuid) -> GrcResult<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT user_cursor FROM grc_access_provider_cursors WHERE connection_id = $1",
    )
    .bind(connection)
    .fetch_optional(&mut *conn)
    .await?
    .flatten())
}

/// Keeps one run's slice of Google users' OAuth tokens (each user's email
/// and `tokens.list` items) and where the next run goes on from (`next`;
/// `None` when this run read the last user). When a pass over every user
/// ends, the tokens of users it didn't find (deleted since) go. Returns
/// every user's tokens as kept, by client: the map is built from all of
/// them, not only this run's.
pub async fn save_tokens(
    conn: &mut PgConnection,
    org: Uuid,
    connection: Uuid,
    slice: &[(String, Vec<Value>)],
    next: Option<&str>,
) -> GrcResult<Vec<google::Grants>> {
    sqlx::query(
        "INSERT INTO grc_access_provider_cursors (connection_id, org_id) VALUES ($1, $2) \
         ON CONFLICT (connection_id) DO NOTHING",
    )
    .bind(connection)
    .bind(org)
    .execute(&mut *conn)
    .await?;
    for (user, items) in slice {
        let user: String = clip(user, 320);
        sqlx::query(
            "DELETE FROM grc_access_provider_tokens WHERE connection_id = $1 AND user_key = $2",
        )
        .bind(connection)
        .bind(&user)
        .execute(&mut *conn)
        .await?;
        // One row per client: the user's tokens for it merged.
        let one = google::grants(&[(user.clone(), items.clone())]);
        for g in one.iter().take(500) {
            let scopes = sorted(g.scopes.clone());
            sqlx::query(
                "INSERT INTO grc_access_provider_tokens (connection_id, org_id, user_key, client_id, display_text, \
                    scopes, native_app, anonymous, read_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, clock_timestamp())",
            )
            .bind(connection)
            .bind(org)
            .bind(&user)
            .bind(&g.client_id)
            .bind(&g.name)
            .bind(&scopes)
            .bind(g.native)
            .bind(g.anonymous)
            .execute(&mut *conn)
            .await?;
        }
    }
    if next.is_none() {
        // The pass is over: who it didn't find is gone.
        sqlx::query(
            "DELETE FROM grc_access_provider_tokens t USING grc_access_provider_cursors c \
              WHERE c.connection_id = $1 AND t.connection_id = $1 AND t.read_at < c.pass_started",
        )
        .bind(connection)
        .execute(&mut *conn)
        .await?;
    }
    sqlx::query(
        "UPDATE grc_access_provider_cursors SET user_cursor = $2, updated_at = now(), \
            pass_started = CASE WHEN $2 IS NULL THEN clock_timestamp() ELSE pass_started END \
          WHERE connection_id = $1",
    )
    .bind(connection)
    .bind(next.map(|n| clip(n, 2_000)))
    .execute(&mut *conn)
    .await?;
    let rows: Vec<TokenRow> = sqlx::query_as(
        "SELECT t.client_id, min(t.display_text), \
                (SELECT coalesce((array_agg(DISTINCT x ORDER BY x))[1:200], '{}') \
                   FROM grc_access_provider_tokens u, unnest(u.scopes) x \
                  WHERE u.connection_id = $1 AND u.client_id = t.client_id), \
                count(*), (array_agg(t.user_key ORDER BY t.user_key))[1:25], \
                bool_or(t.native_app), bool_or(t.anonymous) \
           FROM grc_access_provider_tokens t WHERE t.connection_id = $1 \
          GROUP BY t.client_id ORDER BY t.client_id LIMIT $2",
    )
    .bind(connection)
    .bind(i64::try_from(MAX_APPS).unwrap_or(i64::MAX) + 1)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(client_id, name, scopes, users, some, native, anonymous)| google::Grants {
                client_id,
                name,
                scopes: scopes.into_iter().collect(),
                users: usize::try_from(users).unwrap_or(0),
                some_users: some,
                native,
                anonymous,
            },
        )
        .collect())
}

/// A domain-wide delegation client added by hand (sc-415): one authorized
/// before the admin audit log's six months, so the sync can't find it.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccessDelegationClientInput)]
pub struct DelegationClientInput {
    /// The service account's OAuth client ID (Admin console → Security →
    /// API controls → Domain-wide delegation).
    pub client_id: String,
    pub name: Option<String>,
    /// The OAuth scopes it was granted.
    pub scopes: Vec<String>,
}

/// Adds (or refreshes) a domain-wide delegation client in the Google
/// Workspace tenant `tenant`'s connection, as the sync would from the
/// audit log: a `google_workspace` node `dwd:<client id>` with an edge to
/// the tenant. The sync keeps it until the log shows it removed, and
/// refreshes it if the log shows it authorized again. Returns the node.
/// The caller has checked `risk:manage`.
pub async fn add_delegation_client(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    tenant: Uuid,
    input: &DelegationClientInput,
) -> GrcResult<super::AccessNode> {
    let found: Option<TenantRow> = sqlx::query_as(
        "SELECT org_id, source, source_ref, external_id, name FROM grc_access_nodes WHERE id = $1",
    )
    .bind(tenant)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((org, source, Some(connection), Some(external), tenant_name)) = found else {
        return Err(GrcError::invalid(
            "tenant",
            "not a Google Workspace tenant read through a connection",
        ));
    };
    if source != Source::GoogleWorkspace || external != "tenant" {
        return Err(GrcError::invalid(
            "tenant",
            "not a Google Workspace tenant read through a connection",
        ));
    }
    let client = input.client_id.trim();
    if client.is_empty()
        || client.len() > 250
        || !client
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-@".contains(c))
    {
        return Err(GrcError::invalid(
            "clientId",
            "a client ID is up to 250 letters, digits, dots, dashes and underscores",
        ));
    }
    let scopes: BTreeSet<String> = input
        .scopes
        .iter()
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
        .map(|x| clip(x, 300))
        .collect();
    if scopes.is_empty() || scopes.len() > 200 {
        return Err(GrcError::invalid("scopes", "give 1 to 200 scopes"));
    }
    let scopes = sorted(scopes);
    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(client);
    let name = format!("{} (domain-wide delegation)", clip(name, 170));
    let external_id = format!("dwd:{client}");
    let details = json!({
        "provider": "google_workspace",
        "clientId": client,
        "domainWideDelegation": true,
        "addedByHand": true,
    });
    let privilege = google::delegated_privilege(&scopes);
    let mut run = Run::new(conn, ctx, org);
    run.edge_ref = Some(connection);
    let mut f = Facts::new(source, Some(connection), NodeKind::App, &name);
    f.external_id = Some(&external_id);
    f.auth = Some(AuthMechanism::ServiceAccount);
    f.privilege = privilege;
    f.privilege_is_fact = true;
    f.scopes = &scopes;
    f.tenancy = Some(Tenancy::SingleClient);
    f.admin_consent = Some(true);
    f.last_used_partial = true;
    f.details = Some(&details);
    let desc = format!("An app in {tenant_name}, added by hand.");
    f.description = Some(&desc);
    let node = run.node(f).await?;
    run.edge(node, tenant, EdgeKind::HasScopeOn, privilege, &scopes)
        .await?;
    audit::record(
        &mut *run.conn,
        ctx,
        AuditRecord::new("grc_access_map.delegation_client_added")
            .org(org)
            .target("grc_access_node", node)
            .details(json!({ "clientId": client, "scopes": scopes, "connection": connection })),
    )
    .await?;
    super::node(&mut *run.conn, node).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::{date, datetime};

    fn sp(id: &str, app_id: &str, name: &str, owner_org: &str) -> Value {
        json!({ "id": id, "appId": app_id, "displayName": name, "appOwnerOrganizationId": owner_org,
                "servicePrincipalType": "Application", "accountEnabled": true, "appRoles": [] })
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one tenant, every case
    fn entra_apps_get_their_grants_credentials_owners_and_sign_ins() {
        let tenant = "11111111-1111-1111-1111-111111111111";
        let mut graph = sp(
            "graph-sp",
            entra::GRAPH_APP_ID,
            "Microsoft Graph",
            entra::MICROSOFT_TENANTS[0],
        );
        graph["appRoles"] = json!([{ "id": "role-users", "value": "User.Read.All" },
                                   { "id": "role-mail", "value": "Mail.ReadWrite" }]);
        let exchange = sp(
            "exo-sp",
            "00000002-0000-0ff1-ce00-000000000000",
            "Office 365 Exchange Online",
            entra::MICROSOFT_TENANTS[0],
        );
        // Microsoft's own, nothing granted: left out.
        let teams = sp("teams-sp", "teams", "Teams", entra::MICROSOFT_TENANTS[0]);
        let mut backup = sp(
            "backup-sp",
            "backup-app",
            "Acme Backup",
            "99999999-0000-0000-0000-000000000000",
        );
        backup["verifiedPublisher"] = json!({ "displayName": "Acme Inc" });
        backup["keyCredentials"] = json!([{ "displayName": "CN=backup", "usage": "Verify",
            "startDateTime": "2026-01-01T00:00:00Z", "endDateTime": "2027-01-01T00:00:00Z",
            "key": "MIIC-public-cert", "customKeyIdentifier": "THUMB" }]);
        let mut script = sp("script-sp", "script-app", "Our Script", tenant);
        script["accountEnabled"] = json!(false);
        let mut sso = sp(
            "sso-sp",
            "sso-app",
            "Payroll SSO",
            "99999999-0000-0000-0000-000000000000",
        );
        sso["preferredSingleSignOnMode"] = json!("saml");
        let sps = vec![graph, exchange, teams, backup, script, sso];
        let applications = vec![json!({ "appId": "script-app", "passwordCredentials": [
            { "displayName": "old", "hint": "abc", "secretText": "SECRET-VALUE",
              "startDateTime": "2024-01-01T00:00:00Z", "endDateTime": "2025-01-01T00:00:00Z" },
            { "displayName": "ci", "hint": "xyz", "secretText": null,
              "startDateTime": "2026-06-01T00:00:00.1234567Z", "endDateTime": "2028-06-01T00:00:00Z" }
        ]})];
        let grants = vec![
            json!({ "clientId": "backup-sp", "consentType": "AllPrincipals", "resourceId": "exo-sp",
                    "scope": "full_access_as_app" }),
            json!({ "clientId": "script-sp", "consentType": "Principal", "principalId": "u1",
                    "resourceId": "graph-sp", "scope": " User.Read  Mail.Send " }),
        ];
        let mut assignments = HashMap::new();
        assignments.insert(
            "script-sp".to_owned(),
            vec![
                json!({ "appRoleId": "role-users", "resourceId": "graph-sp" }),
                json!({ "appRoleId": "00000000-0000-0000-0000-000000000000", "resourceId": "graph-sp" }),
            ],
        );
        let mut owners = HashMap::new();
        owners.insert(
            "script-sp".to_owned(),
            vec![
                json!({ "@odata.type": "#microsoft.graph.user", "id": "u-ada", "displayName": "Ada",
                         "userPrincipalName": "ada@contoso.example" }),
            ],
        );
        let sign_ins = vec![json!({ "appId": "script-app",
            "lastSignInActivity": { "lastSignInDateTime": "2026-12-20T08:00:00Z" },
            "applicationAuthenticationClientSignInActivity": { "lastSignInDateTime": "2026-12-20T08:00:00Z" } })];
        let organization = json!({ "id": tenant, "displayName": "Contoso",
            "verifiedDomains": [{ "name": "contoso.example", "isDefault": true }] });
        let definitions = vec![
            json!({ "id": entra::OWNER_ROLES[0], "templateId": entra::OWNER_ROLES[0],
                    "displayName": "Global Administrator", "isBuiltIn": true }),
            json!({ "id": "f2ef992c-3afb-46b9-b7cf-a126ee74c451", "displayName": "Global Reader" }),
            json!({ "id": "helpdesk", "displayName": "Helpdesk Administrator" }),
        ];
        let user = |id: &str, name: &str| {
            json!({ "@odata.type": "#microsoft.graph.user", "id": id, "displayName": name,
                    "userPrincipalName": format!("{id}@contoso.example"), "accountEnabled": true })
        };
        let role_assignments = vec![
            json!({ "roleDefinitionId": entra::OWNER_ROLES[0], "directoryScopeId": "/",
                    "principal": user("u-ga", "Grace") }),
            json!({ "roleDefinitionId": "helpdesk", "directoryScopeId": "/",
                    "principal": { "@odata.type": "#microsoft.graph.group", "id": "g1",
                                   "displayName": "Helpdesk Admins" } }),
            json!({ "roleDefinitionId": "f2ef992c-3afb-46b9-b7cf-a126ee74c451", "directoryScopeId": "/",
                    "principal": { "@odata.type": "#microsoft.graph.servicePrincipal", "id": "script-sp" } }),
            json!({ "roleDefinitionId": "helpdesk", "directoryScopeId": "/administrativeUnits/au1",
                    "principal": user("u-unit", "Uma") }),
        ];
        let registration = vec![
            json!({ "id": "u-ga", "isMfaRegistered": true }),
            json!({ "id": "u-hd", "isMfaRegistered": false }),
        ];
        // PIM (sc-422): Pia may activate Global Administrator; Grace holds
        // it already, so hers stays active.
        let eligibilities = vec![
            json!({ "roleDefinitionId": entra::OWNER_ROLES[0], "directoryScopeId": "/",
                    "principal": user("u-pim", "Pia") }),
            json!({ "roleDefinitionId": entra::OWNER_ROLES[0], "directoryScopeId": "/",
                    "principal": user("u-ga", "Grace") }),
        ];
        let mut group_members = HashMap::new();
        group_members.insert(
            "g1".to_owned(),
            vec![user("u-hd", "Hal"), user("u-ga", "Grace")],
        );
        // Activation (sc-429): Global Administrator needs approval and MFA;
        // the group's membership MFA only.
        let rules = |approval: bool, enabled: Value| {
            json!({ "rules": [
                { "id": "Approval_EndUser_Assignment", "setting": { "isApprovalRequired": approval } },
                { "id": "Enablement_EndUser_Assignment", "enabledRules": enabled },
                { "id": "AuthenticationContext_EndUser_Assignment", "isEnabled": false, "claimValue": null },
                { "id": "Expiration_EndUser_Assignment", "maximumDuration": "PT8H" },
                { "id": "Notification_Admin_Admin_Eligibility" }] })
        };
        let role_policies = vec![json!({ "roleDefinitionId": entra::OWNER_ROLES[0],
                    "policy": rules(true, json!(["MultiFactorAuthentication", "Justification"])) })];
        // PIM for Groups (sc-429): Pat may activate membership of the
        // helpdesk group; Hal, a member already, ownership too.
        let mut group_eligibilities = HashMap::new();
        group_eligibilities.insert(
            "g1".to_owned(),
            vec![
                json!({ "groupId": "g1", "accessId": "member", "principalId": "u-pat",
                        "principal": user("u-pat", "Pat") }),
                json!({ "groupId": "g1", "accessId": "owner", "principalId": "u-hd",
                        "principal": user("u-hd", "Hal") }),
            ],
        );
        group_eligibilities.insert("g-none".to_owned(), vec![]);
        let mut group_policies = HashMap::new();
        group_policies.insert(
            "g1".to_owned(),
            vec![
                json!({ "roleDefinitionId": "member", "policy": rules(false, json!(["MultiFactorAuthentication"])) }),
                json!({ "roleDefinitionId": "owner", "policy": rules(true, json!([])) }),
            ],
        );
        let r = entra::Responses {
            organization: Some(&organization),
            service_principals: &sps,
            applications: &applications,
            grants: &grants,
            assignments,
            owners,
            sign_ins: Some(&sign_ins),
            people: Some(entra::People {
                role_definitions: &definitions,
                role_assignments: &role_assignments,
                role_eligibilities: Some(&eligibilities),
                role_policies: Some(&role_policies),
                group_members,
                group_eligibilities,
                group_policies,
                registration: Some(&registration),
                complete: true,
                ..entra::People::default()
            }),
            ..entra::Responses::default()
        };
        let mut d = entra::directory(&r, "Contoso Graph", date!(2026 - 12 - 29));
        assert_eq!(d.stale_eligible, Vec::<String>::new());
        assert_eq!(d.tenant_name, "Contoso (Entra ID)");
        assert_eq!(d.tenant_details["domain"], "contoso.example");
        assert!(d.last_use_complete);
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
        let names: Vec<&str> = d.apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Acme Backup", "Our Script", "Payroll SSO"]);

        let backup = &d.apps[0];
        assert_eq!(
            backup.scopes,
            ["Office 365 Exchange Online: full_access_as_app"]
        );
        assert_eq!(backup.auth, AuthMechanism::OauthDelegated);
        assert!(backup.admin_consent);
        assert_eq!(backup.tenancy, Tenancy::MultiTenant);
        assert_eq!(backup.storage, Some(CredentialStorage::Vendor));
        assert_eq!(
            backup.credential,
            Some((Some(date!(2027 - 01 - 01)), Some(365)))
        );
        assert_eq!(backup.details["publisher"], "Acme Inc");
        assert_eq!(
            privilege_from_scopes(&backup.scopes),
            Some(super::super::Privilege::Owner)
        );

        let script = &d.apps[1];
        assert_eq!(script.external_id, "sp:script-sp");
        assert_eq!(script.auth, AuthMechanism::OauthAppOnly);
        assert_eq!(script.scopes, ["Mail.Send", "User.Read", "User.Read.All"]);
        assert_eq!(
            script.details["applicationPermissions"],
            json!(["User.Read.All"])
        );
        assert_eq!(script.details["consentedUsers"], 1);
        assert!(
            script.admin_consent,
            "application permissions are admin-consented"
        );
        assert_eq!(script.tenancy, Tenancy::SingleClient);
        assert!(!script.enabled);
        assert_eq!(
            script.last_used_at,
            Some(time::macros::datetime!(2026-12-20 08:00 UTC))
        );
        // The valid secret, not the expired one (just under 731 days).
        assert_eq!(
            script.credential,
            Some((Some(date!(2028 - 06 - 01)), Some(730)))
        );
        assert_eq!(
            script.details["owners"][0]["principal"],
            "ada@contoso.example"
        );
        // Metadata only: no secret, hint, key or thumbprint anywhere.
        let all =
            serde_json::to_string(&d.apps.iter().map(|a| &a.details).collect::<Vec<_>>()).unwrap();
        for secret in [
            "SECRET-VALUE",
            "abc",
            "xyz",
            "MIIC-public-cert",
            "THUMB",
            "hint",
        ] {
            assert!(!all.contains(secret), "{secret} leaked: {all}");
        }
        assert_eq!(script.details["credentials"].as_array().unwrap().len(), 2);
        assert_eq!(script.details["credentials"][1]["expiresOn"], "2028-06-01");

        let sso = &d.apps[2];
        assert_eq!(sso.auth, AuthMechanism::SamlApp);
        assert_eq!(sso.scopes.len(), 0);
        assert_eq!(sso.credential, Some((None, None)));

        // Identities (sc-415): role holders, the group's members, owners.
        assert!(d.identities_complete);
        assert_eq!(d.keep_unseen, Vec::<&str>::new());
        let id = |k: &str| d.identities.iter().find(|i| i.external_id == k).unwrap();
        let ga = id("user:u-ga");
        assert_eq!(ga.kind, NodeKind::Identity);
        assert_eq!(ga.privilege, Some(Privilege::Owner));
        assert_eq!(ga.mfa, None, "registered isn't enforced");
        assert_eq!(
            ga.details["roles"],
            json!(["Global Administrator", "Helpdesk Administrator"])
        );
        let hal = id("user:u-hd");
        assert_eq!(hal.privilege, Some(Privilege::Admin), "through the group");
        assert_eq!(hal.mfa, Some(Mfa::NotEnforced));
        assert_eq!(hal.enabled, Some(true));
        assert_eq!(id("group:g1").kind, NodeKind::Group);
        assert_eq!(id("group:g1").privilege, Some(Privilege::Admin));
        let role = id(&format!("role:{}", entra::OWNER_ROLES[0]));
        assert_eq!(
            (role.kind, role.privilege),
            (NodeKind::Role, Some(Privilege::Owner))
        );
        assert_eq!(
            id("role:f2ef992c-3afb-46b9-b7cf-a126ee74c451").privilege,
            Some(Privilege::Read)
        );
        // An owner holds no role; a role over an administrative unit only.
        assert_eq!(id("user:u-ada").privilege, None);
        let uma = id("user:u-unit");
        assert_eq!(uma.privilege, None);
        assert_eq!(
            uma.details["scopedRoles"],
            json!(["Helpdesk Administrator (/administrativeUnits/au1)"])
        );
        let has = |from: &str, to: &str, kind: EdgeKind| {
            d.links
                .iter()
                .any(|l| l.from == from && l.to == to && l.kind == kind)
        };
        let ga_role = format!("role:{}", entra::OWNER_ROLES[0]);
        assert!(has("user:u-ga", &ga_role, EdgeKind::CanActAs));
        assert!(has(&ga_role, "tenant", EdgeKind::HasScopeOn));
        assert!(has("user:u-hd", "group:g1", EdgeKind::CanActAs));
        assert!(has("group:g1", "role:helpdesk", EdgeKind::CanActAs));
        assert!(has(
            "sp:script-sp",
            "role:f2ef992c-3afb-46b9-b7cf-a126ee74c451",
            EdgeKind::CanActAs
        ));
        assert!(has("user:u-ada", "sp:script-sp", EdgeKind::CanActAs));
        assert!(!d.links.iter().any(|l| l.from == "user:u-unit"));
        assert_eq!(d.identities.len(), 10, "{:?}", d.identities);

        // Eligible roles (sc-422): an edge marked eligible; the privilege
        // counts, the role listed apart.
        let eligible = |from: &str| {
            d.links
                .iter()
                .find(|l| l.from == from && l.to == ga_role)
                .map(|l| l.eligible)
        };
        assert_eq!(eligible("user:u-pim"), Some(true));
        assert_eq!(eligible("user:u-ga"), Some(false), "active wins");
        // What activating it needs (sc-429).
        let link = |from: &str, to: &str| {
            d.links
                .iter()
                .find(|l| l.from == from && l.to == to)
                .unwrap()
                .clone()
        };
        let pia_ga = link("user:u-pim", &ga_role);
        assert_eq!(
            pia_ga.activation,
            Some(Activation {
                approval: true,
                mfa: true,
                justification: true,
                max_duration: Some("PT8H".into()),
                ..Activation::default()
            })
        );
        assert_eq!(link("user:u-ga", &ga_role).activation, None);
        // PIM for Groups (sc-429): Pat's eligible membership, MFA to
        // activate; Hal's active membership wins over his eligible
        // ownership.
        let pat = link("user:u-pat", "group:g1");
        assert!(pat.eligible);
        let a = pat.activation.unwrap();
        assert!(a.mfa && !a.approval);
        assert!(!link("user:u-hd", "group:g1").eligible);
        assert_eq!(
            id("user:u-pat").details["eligibleRoles"],
            json!(["Helpdesk Administrator"])
        );
        assert_eq!(
            id("user:u-pat").details["eligibleGroups"],
            json!(["Helpdesk Admins (member)"])
        );
        assert_eq!(id("user:u-pat").privilege, Some(Privilege::Admin));
        let pia = id("user:u-pim");
        assert_eq!(pia.privilege, Some(Privilege::Owner));
        assert_eq!(
            pia.details["eligibleRoles"],
            json!(["Global Administrator"])
        );
        assert_eq!(pia.details.get("roles"), None);
        assert!(id("user:u-ga").details.get("eligibleRoles").is_none());

        // Users' last sign-in (sc-422).
        let ids = entra::user_ids(&d);
        assert!(ids.contains(&"u-pim".to_owned()) && !ids.iter().any(|i| i.contains(':')));
        let mut found = HashMap::new();
        found.insert(
            "u-pim".to_owned(),
            json!({ "id": "u-pim", "signInActivity": {
                "lastSignInDateTime": "2026-12-01T10:00:00Z",
                "lastNonInteractiveSignInDateTime": "2026-12-28T10:00:00Z" } }),
        );
        found.insert(
            "u-ga".to_owned(),
            json!({ "id": "u-ga", "signInActivity": {
                "lastSignInDateTime": "2026-12-27T10:00:00Z",
                "lastSuccessfulSignInDateTime": "2026-12-20T10:00:00Z" } }),
        );
        entra::sign_ins(&mut d, Some(&found), false);
        let id = |k: &str| d.identities.iter().find(|i| i.external_id == k).unwrap();
        assert_eq!(
            id("user:u-pim").last_used_at,
            Some(datetime!(2026-12-28 10:00 UTC)),
            "the later of the two"
        );
        assert_eq!(
            id("user:u-ga").last_used_at,
            Some(datetime!(2026-12-20 10:00 UTC)),
            "the last successful one"
        );
        assert_eq!(
            id("user:u-ga").details["userSignIns"]["interactive"],
            json!("2026-12-27T10:00:00Z")
        );
        assert_eq!(id("user:u-hd").last_used_at, None);
        let before = d.warnings.len();
        entra::sign_ins(&mut d, None, false);
        assert_eq!(d.warnings.len(), before + 1);
    }

    #[test]
    fn eligibility_failing_for_now_is_kept_stale() {
        // sc-429: a timeout keeps the last sync's eligible roles; a refusal
        // doesn't.
        let definitions: Vec<Value> = vec![];
        let dir = |stale: Vec<String>| {
            let r = entra::Responses {
                people: Some(entra::People {
                    role_definitions: &definitions,
                    role_assignments: &[],
                    stale,
                    complete: true,
                    ..entra::People::default()
                }),
                ..entra::Responses::default()
            };
            entra::directory(&r, "Contoso", date!(2026 - 12 - 30))
        };
        let d = dir(vec!["role:".into(), "group:g1".into()]);
        assert_eq!(d.stale_eligible, ["role:", "group:g1"]);
        assert!(
            d.warnings
                .iter()
                .any(|w| w.contains("from the last sync are kept, marked stale"))
        );
        assert!(
            d.warnings
                .iter()
                .any(|w| w.contains("PIM-eligible members couldn't be read just now"))
        );
        let d = dir(vec![]);
        assert_eq!(d.stale_eligible, Vec::<String>::new());
        assert!(
            d.warnings
                .iter()
                .any(|w| w.contains("RoleEligibilitySchedule.Read.Directory"))
        );
    }

    #[test]
    #[allow(clippy::too_many_lines)] // the app, its groups, their members
    fn groups_given_app_roles_are_mapped_with_their_eligible_members() {
        // sc-435: an ordinary group given an app role on an app: its
        // members, and its PIM for Groups eligible members, are mapped.
        let mut payroll = sp(
            "pay-sp",
            "pay-app",
            "Payroll",
            "99999999-0000-0000-0000-000000000000",
        );
        payroll["appRoles"] = json!([
            { "id": "r-admin", "value": "Admin", "allowedMemberTypes": ["User"], "isEnabled": true },
            { "id": "r-view", "value": "Viewer", "allowedMemberTypes": ["User"], "isEnabled": true },
            { "id": "r-owner", "value": "Payroll.Owner", "displayName": "Payroll Owner",
              "allowedMemberTypes": ["User"], "isEnabled": true }]);
        let mut plain = sp(
            "plain-sp",
            "plain-app",
            "Plain",
            "99999999-0000-0000-0000-000000000000",
        );
        plain["appRoles"] =
            json!([{ "id": "x", "value": "Task.Run", "allowedMemberTypes": ["Application"] }]);
        let mut required = plain.clone();
        required["appRoleAssignmentRequired"] = json!(true);
        let ms = sp("ms-sp", "ms-app", "Teams", entra::MICROSOFT_TENANTS[0]);
        assert!(entra::needs_assignees(&payroll));
        assert!(!entra::needs_assignees(&plain), "no app roles for users");
        assert!(entra::needs_assignees(&required), "assignment required");
        assert!(!entra::needs_assignees(&ms), "Microsoft's own");
        let sps = vec![payroll];
        let mut assigned_to = HashMap::new();
        assigned_to.insert(
            "pay-sp".to_owned(),
            vec![
                json!({ "principalType": "Group", "principalId": "g-all", "principalDisplayName": "Everyone",
                        "appRoleId": "00000000-0000-0000-0000-000000000000", "resourceId": "pay-sp" }),
                json!({ "principalType": "Group", "principalId": "g-pay", "principalDisplayName": "Payroll Admins",
                        "appRoleId": "r-admin", "resourceId": "pay-sp" }),
                json!({ "principalType": "Group", "principalId": "g-pay", "principalDisplayName": "Payroll Admins",
                        "appRoleId": "r-view", "resourceId": "pay-sp" }),
                json!({ "principalType": "User", "principalId": "u-x", "principalDisplayName": "Xan",
                        "appRoleId": "r-admin", "resourceId": "pay-sp" }),
                json!({ "principalType": "User", "principalId": "u-x", "principalDisplayName": "Xan",
                        "appRoleId": "r-view", "resourceId": "pay-sp" }),
                json!({ "principalType": "User", "principalId": "u-vi", "principalDisplayName": "Vic",
                        "appRoleId": "r-view", "resourceId": "pay-sp" }),
                json!({ "principalType": "User", "principalId": "u-de", "principalDisplayName": "Dee",
                        "appRoleId": "00000000-0000-0000-0000-000000000000", "resourceId": "pay-sp" }),
                json!({ "principalType": "User", "principalId": "u-ow", "principalDisplayName": "Oli",
                        "appRoleId": "r-owner", "resourceId": "pay-sp" }),
            ],
        );
        let user = |id: &str, name: &str| json!({ "@odata.type": "#microsoft.graph.user", "id": id, "displayName": name });
        let mut group_members = HashMap::new();
        group_members.insert("g-pay".to_owned(), vec![user("u-amy", "Amy")]);
        let mut group_eligibilities = HashMap::new();
        group_eligibilities.insert(
            "g-pay".to_owned(),
            vec![
                json!({ "groupId": "g-pay", "accessId": "member", "principalId": "u-ben",
                         "principal": user("u-ben", "Ben") }),
            ],
        );
        let r = entra::Responses {
            service_principals: &sps,
            assigned_to,
            people: Some(entra::People {
                group_members,
                group_eligibilities,
                complete: true,
                ..entra::People::default()
            }),
            ..entra::Responses::default()
        };
        // The most privileged first: what's read up to the cap.
        assert_eq!(
            entra::assigned_groups(&r),
            [
                ("g-pay".to_owned(), Some(Privilege::Admin)),
                ("g-all".to_owned(), Some(Privilege::Read)),
            ]
        );
        let d = entra::directory(&r, "Contoso", date!(2026 - 12 - 30));
        let id = |k: &str| d.identities.iter().find(|i| i.external_id == k).unwrap();
        let link = |from: &str, to: &str| d.links.iter().find(|l| l.from == from && l.to == to);
        let pay = link("group:g-pay", "sp:pay-sp").unwrap();
        assert_eq!(pay.kind, EdgeKind::HasScopeOn);
        assert_eq!(pay.privilege, Some(Privilege::Admin));
        assert_eq!(pay.scopes, ["Admin", "Viewer"]);
        assert_eq!(id("group:g-pay").name, "Payroll Admins");
        assert_eq!(
            id("group:g-pay").details["appRoles"],
            json!(["Payroll: Admin", "Payroll: Viewer"])
        );
        let all = link("group:g-all", "sp:pay-sp").unwrap();
        assert_eq!(all.privilege, Some(Privilege::Read));
        assert_eq!(all.scopes, ["Default access"]);
        // Members: Amy actively, Ben once he activates it.
        assert!(!link("user:u-amy", "group:g-pay").unwrap().eligible);
        assert!(link("user:u-ben", "group:g-pay").unwrap().eligible);
        assert_eq!(
            id("user:u-ben").details["eligibleGroups"],
            json!(["Payroll Admins (member)"])
        );
        // Users assigned directly (sc-439): only those given a role that
        // controls the app (Admin or Owner); all their roles are its scopes.
        assert_eq!(
            entra::assigned_users(&r),
            [
                ("u-ow".to_owned(), Some(Privilege::Admin)),
                ("u-x".to_owned(), Some(Privilege::Admin)),
            ]
        );
        let xan = link("user:u-x", "sp:pay-sp").unwrap();
        assert_eq!(xan.kind, EdgeKind::HasScopeOn);
        assert_eq!(xan.privilege, Some(Privilege::Admin));
        assert_eq!(xan.scopes, ["Admin", "Viewer"]);
        assert_eq!(id("user:u-x").name, "Xan");
        assert_eq!(
            id("user:u-x").details["appRoles"],
            json!(["Payroll: Admin", "Payroll: Viewer"])
        );
        // An owner role by its name, though `Owner` isn't a permission's.
        assert_eq!(
            link("user:u-ow", "sp:pay-sp").unwrap().privilege,
            Some(Privilege::Admin)
        );
        assert!(link("user:u-vi", "sp:pay-sp").is_none(), "a viewer");
        assert!(link("user:u-de", "sp:pay-sp").is_none(), "default access");
        assert!(!d.identities.iter().any(|i| i.external_id == "user:u-vi"));
    }

    #[test]
    fn users_given_admin_app_roles_directly_are_capped() {
        // sc-439: past the cap, the most privileged are mapped, with a
        // warning.
        let mut app = sp(
            "a-sp",
            "a-app",
            "App",
            "99999999-0000-0000-0000-000000000000",
        );
        app["appRoles"] = json!([
            { "id": "r-admin", "value": "Admin", "allowedMemberTypes": ["User"] },
            { "id": "r-dir", "value": "Directory.ReadWrite.All", "allowedMemberTypes": ["User"] }]);
        let sps = vec![app];
        let mut list: Vec<Value> = (0..super::MAX_APP_USERS + 5)
            .map(|n| json!({ "principalType": "User", "principalId": format!("u{n:04}"),
                             "principalDisplayName": format!("User {n:04}"), "appRoleId": "r-admin" }))
            .collect();
        list.push(json!({ "principalType": "User", "principalId": "u-top",
                          "principalDisplayName": "Zed", "appRoleId": "r-dir" }));
        let mut assigned_to = HashMap::new();
        assigned_to.insert("a-sp".to_owned(), list);
        let r = entra::Responses {
            service_principals: &sps,
            assigned_to,
            ..entra::Responses::default()
        };
        let d = entra::directory(&r, "Contoso", date!(2026 - 12 - 30));
        let users: Vec<&str> = d
            .links
            .iter()
            .filter(|l| l.to == "sp:a-sp" && l.from.starts_with("user:"))
            .map(|l| l.from.as_str())
            .collect();
        assert_eq!(users.len(), super::MAX_APP_USERS);
        assert!(users.contains(&"user:u-top"), "an owner's role first");
        assert!(!users.contains(&"user:u0204"));
        assert!(
            d.warnings.iter().any(|w| w.starts_with(&format!(
                "{} users are given admin app roles",
                super::MAX_APP_USERS + 6
            ))),
            "{:?}",
            d.warnings
        );
    }

    #[test]
    fn a_tenant_without_p1_says_so() {
        // sc-439: the sign-in and MFA registration reports' licence error.
        let definitions: Vec<Value> = vec![];
        let r = entra::Responses {
            reports_unlicensed: true,
            people: Some(entra::People {
                role_definitions: &definitions,
                complete: true,
                ..entra::People::default()
            }),
            ..entra::Responses::default()
        };
        let mut d = entra::directory(&r, "Contoso", date!(2026 - 12 - 30));
        assert_eq!(d.licence_needed.as_deref(), Some(entra::P1_UNLICENSED));
        assert_eq!(d.tenant_details["licenceNeeded"], entra::P1_UNLICENSED);
        for w in ["Apps' sign-in activity", "MFA registration"] {
            assert!(
                d.warnings
                    .iter()
                    .any(|x| x.starts_with(w) && x.contains("Microsoft Entra ID P1 or P2")),
                "{w}: {:?}",
                d.warnings
            );
        }
        assert!(!d.warnings.iter().any(|w| w.contains("AuditLog.Read.All")));
        // Users' sign-ins, refused the same way: said once.
        entra::sign_ins(&mut d, None, true);
        assert!(
            d.warnings
                .last()
                .unwrap()
                .contains("Microsoft Entra ID P1 or P2")
        );
        assert_eq!(d.licence_needed.as_deref(), Some(entra::P1_UNLICENSED));
        // Without P2 too: both, in the summary and on the tenant.
        let r = entra::Responses {
            reports_unlicensed: true,
            people: Some(entra::People {
                role_definitions: &definitions,
                unlicensed: true,
                complete: true,
                ..entra::People::default()
            }),
            ..entra::Responses::default()
        };
        let d = entra::directory(&r, "Contoso", date!(2026 - 12 - 30));
        let needed = d.licence_needed.unwrap();
        assert_eq!(
            needed,
            format!("{}. {}", entra::P1_UNLICENSED, entra::UNLICENSED)
        );
        assert_eq!(d.tenant_details["licenceNeeded"], needed);
        // Only users' sign-ins refused (the reports were read).
        let mut d = entra::directory(
            &entra::Responses::default(),
            "Contoso",
            date!(2026 - 12 - 30),
        );
        assert_eq!(d.licence_needed, None);
        entra::sign_ins(&mut d, None, true);
        assert_eq!(d.licence_needed.as_deref(), Some(entra::P1_UNLICENSED));
        assert_eq!(d.tenant_details["licenceNeeded"], entra::P1_UNLICENSED);
    }

    #[test]
    fn stale_eligibility_stays_in_the_holders_details() {
        // sc-435: eligibility kept from the last sync is put back, marked
        // stale, and the holders' details list it (stale ones named apart).
        let definitions = vec![
            json!({ "id": "reader", "displayName": "Global Reader" }),
            json!({ "id": "helpdesk", "displayName": "Helpdesk Administrator" }),
        ];
        let user = |id: &str, name: &str| json!({ "@odata.type": "#microsoft.graph.user", "id": id, "displayName": name });
        let role_assignments = vec![
            json!({ "roleDefinitionId": "reader", "directoryScopeId": "/", "principal": user("u-pia", "Pia") }),
            json!({ "roleDefinitionId": "reader", "directoryScopeId": "/", "principal": user("u-pat", "Pat") }),
            json!({ "roleDefinitionId": "helpdesk", "directoryScopeId": "/",
                    "principal": { "@odata.type": "#microsoft.graph.group", "id": "g1", "displayName": "Helpdesk Admins" } }),
        ];
        let ga = format!("role:{}", entra::OWNER_ROLES[0]);
        let kept = vec![
            // Pia's eligible Global Administrator: the role comes back too.
            KeptLink {
                from: "user:u-pia".into(),
                to: ga.clone(),
                to_kind: NodeKind::Role,
                to_name: "Global Administrator".into(),
                to_privilege: Some(Privilege::Owner),
                to_details: json!({ "provider": "entra", "roleId": entra::OWNER_ROLES[0] }),
                from_details: json!({}),
                activation: Some(Activation {
                    approval: true,
                    ..Activation::default()
                }),
            },
            // Pat's eligible membership of the helpdesk group.
            KeptLink {
                from: "user:u-pat".into(),
                to: "group:g1".into(),
                to_kind: NodeKind::Group,
                to_name: "Helpdesk Admins".into(),
                to_privilege: Some(Privilege::Admin),
                to_details: json!({}),
                from_details: json!({ "eligibleGroups": ["Other (owner)", "Helpdesk Admins (member)"] }),
                activation: None,
            },
            // Someone not reported this time: left to `apply`.
            KeptLink {
                from: "user:u-gone".into(),
                to: ga.clone(),
                to_kind: NodeKind::Role,
                to_name: "Global Administrator".into(),
                to_privilege: Some(Privilege::Owner),
                to_details: json!({}),
                from_details: json!({}),
                activation: None,
            },
        ];
        let r = entra::Responses {
            people: Some(entra::People {
                role_definitions: &definitions,
                role_assignments: &role_assignments,
                stale: vec!["role:".into(), "group:g1".into()],
                kept,
                complete: true,
                ..entra::People::default()
            }),
            ..entra::Responses::default()
        };
        let d = entra::directory(&r, "Contoso", date!(2026 - 12 - 30));
        let id = |k: &str| d.identities.iter().find(|i| i.external_id == k).unwrap();
        let link = |from: &str, to: &str| d.links.iter().find(|l| l.from == from && l.to == to);
        let pia = link("user:u-pia", &ga).unwrap();
        assert!(pia.eligible && pia.stale);
        assert!(pia.activation.as_ref().is_some_and(|a| a.approval));
        assert!(link(&ga, "tenant").is_some_and(|l| !l.stale));
        assert_eq!(id(&ga).details["roleId"], entra::OWNER_ROLES[0]);
        let p = &id("user:u-pia").details;
        assert_eq!(p["roles"], json!(["Global Reader"]));
        assert_eq!(p["eligibleRoles"], json!(["Global Administrator"]));
        assert_eq!(p["staleEligibleRoles"], json!(["Global Administrator"]));
        assert_eq!(id("user:u-pia").privilege, Some(Privilege::Owner));
        // Pat: the group, and the role it holds, kept stale.
        assert!(link("user:u-pat", "group:g1").is_some_and(|l| l.eligible && l.stale));
        let p = &id("user:u-pat").details;
        assert_eq!(p["eligibleGroups"], json!(["Helpdesk Admins (member)"]));
        assert_eq!(
            p["staleEligibleGroups"],
            json!(["Helpdesk Admins (member)"])
        );
        assert_eq!(p["eligibleRoles"], json!(["Helpdesk Administrator"]));
        assert_eq!(p["staleEligibleRoles"], json!(["Helpdesk Administrator"]));
        assert!(link("user:u-gone", &ga).is_none());
        assert!(!d.identities.iter().any(|i| i.external_id == "user:u-gone"));
        // The group's own role is held actively, not stale.
        assert_eq!(
            id("group:g1").details["roles"],
            json!(["Helpdesk Administrator"])
        );
        assert!(id("group:g1").details.get("staleEligibleRoles").is_none());
    }

    #[test]
    fn a_tenant_without_pim_says_which_licence_it_needs() {
        // sc-435: Graph's licence error (the engine tells it apart).
        let definitions: Vec<Value> = vec![];
        let r = entra::Responses {
            people: Some(entra::People {
                role_definitions: &definitions,
                unlicensed: true,
                complete: true,
                ..entra::People::default()
            }),
            ..entra::Responses::default()
        };
        let d = entra::directory(&r, "Contoso", date!(2026 - 12 - 30));
        let needed = d.licence_needed.as_deref().unwrap();
        assert!(needed.contains("Microsoft Entra ID P2 or Microsoft Entra ID Governance"));
        assert_eq!(d.tenant_details["licenceNeeded"], needed);
        assert!(
            d.warnings.iter().any(|w| w.starts_with(needed)),
            "{:?}",
            d.warnings
        );
        assert!(
            !d.warnings
                .iter()
                .any(|w| w.contains("RoleEligibilitySchedule.Read.Directory"))
        );
        // Licensed: nothing to say.
        let r = entra::Responses::default();
        let d = entra::directory(&r, "Contoso", date!(2026 - 12 - 30));
        assert_eq!(d.licence_needed, None);
        assert!(d.tenant_details["licenceNeeded"].is_null());
    }

    #[test]
    fn activation_rules_are_read() {
        let a = entra::activation(&json!({ "policy": { "rules": [
            { "id": "AuthenticationContext_EndUser_Assignment", "isEnabled": true, "claimValue": "c1" },
            { "id": "Enablement_EndUser_Assignment", "enabledRules": ["Ticketing"] }] } }));
        assert_eq!(a.auth_context.as_deref(), Some("c1"));
        assert!(a.strong_auth() && a.ticketing && !a.approval && !a.mfa);
        assert_eq!(entra::activation(&json!({})), Activation::default());
    }

    #[test]
    fn the_most_privileged_identities_are_kept() {
        let mut c = Census::default();
        c.role(
            "user:boss",
            "role:ga",
            "Global Administrator",
            Privilege::Owner,
            json!({}),
            None,
        );
        c.entry("user:boss".into(), NodeKind::Identity, "Zed");
        for i in 0..MAX_USERS {
            c.entry(
                format!("user:{i:04}"),
                NodeKind::Identity,
                &format!("User {i:04}"),
            );
            c.link(&format!("user:{i:04}"), "sp:app", EdgeKind::CanActAs, None);
        }
        let mut warnings = Vec::new();
        let (ids, links) = c.finish(&mut warnings);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        let users: Vec<&Identity> = ids
            .iter()
            .filter(|i| i.kind == NodeKind::Identity)
            .collect();
        assert_eq!(users.len(), MAX_USERS);
        // The admin is kept, though last by name; the last by name of the rest goes.
        assert!(users.iter().any(|u| u.external_id == "user:boss"));
        assert!(!users.iter().any(|u| u.external_id == "user:0499"));
        assert!(!links.iter().any(|l| l.from == "user:0499"));
        assert_eq!(links.len(), MAX_USERS + 1);
    }

    #[test]
    fn entra_roles_rank() {
        use entra::role_privilege as p;
        assert_eq!(
            p(Some(entra::OWNER_ROLES[1]), "Privileged Role Administrator"),
            Privilege::Owner
        );
        assert_eq!(p(None, "Global Reader"), Privilege::Read);
        assert_eq!(p(None, "Directory Readers"), Privilege::Read);
        assert_eq!(p(None, "Exchange Administrator"), Privilege::Admin);
        assert_eq!(p(None, "Guest Inviter"), Privilege::Write);
    }

    #[test]
    fn entra_without_sign_ins_keeps_last_use() {
        let sps = vec![sp("a", "a-app", "A", "x")];
        let r = entra::Responses {
            service_principals: &sps,
            ..entra::Responses::default()
        };
        let d = entra::directory(&r, "Graph", date!(2026 - 12 - 29));
        assert!(!d.last_use_complete);
        assert_eq!(d.tenant_name, "Entra ID tenant (Graph)");
        // The tenant, sign-ins and roles couldn't be read.
        assert_eq!(d.warnings.len(), 3, "{:?}", d.warnings);
        assert!(!d.identities_complete);
        assert_eq!(d.keep_unseen, IDENTITY_PREFIXES);
        assert_eq!(d.apps[0].details["signIns"], Value::Null);
        assert!(entra::needs_detail(&sps[0]));
        assert!(!entra::needs_detail(&sp(
            "m",
            "m",
            "M",
            entra::MICROSOFT_TENANTS[1]
        )));
    }

    fn activity(time: &str, name: &str, params: &Value) -> Value {
        json!({ "id": { "time": time }, "events": [{ "name": name, "parameters": params }] })
    }

    #[test]
    #[allow(clippy::too_many_lines)] // tokens, delegation, identities
    fn google_tokens_group_by_client_and_delegation_replays() {
        let tokens = vec![
            (
                "ada@acme.example".to_owned(),
                vec![json!({ "clientId": "zoom.apps", "displayText": "Zoom",
                             "scopes": ["https://www.googleapis.com/auth/calendar", "openid"] })],
            ),
            (
                "bob@acme.example".to_owned(),
                vec![
                    json!({ "clientId": "zoom.apps", "displayText": "Zoom",
                            "scopes": ["https://www.googleapis.com/auth/calendar.readonly"] }),
                    json!({ "clientId": "ios", "displayText": "iOS Mail", "nativeApp": true,
                            "scopes": ["https://mail.google.com/"] }),
                ],
            ),
        ];
        let delegation = vec![
            activity(
                "2026-10-01T00:00:00Z",
                "AUTHORIZE_API_CLIENT_ACCESS",
                &json!([
                { "name": "API_CLIENT_NAME", "value": "1234" },
                { "name": "API_SCOPES", "multiValue": ["https://www.googleapis.com/auth/admin.directory.user"] }]),
            ),
            activity(
                "2026-09-01T00:00:00Z",
                "AUTHORIZE_API_CLIENT_ACCESS",
                &json!([
                { "name": "API_CLIENT_NAME", "value": "gone" },
                { "name": "API_SCOPES", "value": "https://mail.google.com/" }]),
            ),
            activity(
                "2026-11-01T00:00:00Z",
                "REMOVE_API_CLIENT_ACCESS",
                &json!([
                { "name": "API_CLIENT_NAME", "value": "gone" }]),
            ),
        ];
        let usage = vec![
            activity(
                "2026-12-01T00:00:00Z",
                "activity",
                &json!([
                { "name": "client_id", "value": "zoom.apps" }, { "name": "api_name", "value": "calendar" }]),
            ),
            activity(
                "2026-12-02T00:00:00Z",
                "activity",
                &json!([
                { "name": "client_id", "value": "zoom.apps" }, { "name": "api_name", "value": "calendar" }]),
            ),
        ];
        let admins = vec![
            json!({ "id": "1", "primaryEmail": "root@acme.example", "name": { "fullName": "Root" },
                    "isAdmin": true, "isEnrolledIn2Sv": true, "lastLoginTime": "2026-12-01T00:00:00.000Z" }),
            json!({ "id": "2", "primaryEmail": "help@acme.example", "isDelegatedAdmin": true,
                    "isEnrolledIn2Sv": false, "suspended": true, "lastLoginTime": "1970-01-01T00:00:00.000Z" }),
        ];
        let roles = vec![
            json!({ "roleId": "10", "roleName": "_SEED_ADMIN_ROLE", "isSuperAdminRole": true, "isSystemRole": true }),
            json!({ "roleId": "11", "roleName": "Help Desk Admin",
                    "rolePrivileges": [{ "privilegeName": "USERS_RETRIEVE" }, { "privilegeName": "USERS_UPDATE" }] }),
            json!({ "roleId": "12", "roleName": "Auditors",
                    "rolePrivileges": [{ "privilegeName": "REPORTS_RETRIEVE" }] }),
        ];
        let role_assignments = vec![
            json!({ "roleId": "10", "assignedTo": "1", "assigneeType": "user", "scopeType": "CUSTOMER" }),
            json!({ "roleId": "11", "assignedTo": "2", "assigneeType": "user", "scopeType": "ORG_UNIT",
                    "orgUnitId": "ou-sales" }),
            json!({ "roleId": "12", "assignedTo": "g-audit", "assigneeType": "group", "scopeType": "CUSTOMER" }),
        ];
        let mut groups = HashMap::new();
        groups.insert(
            "g-audit".to_owned(),
            (
                json!({ "id": "g-audit", "email": "audit@acme.example", "name": "Auditors" }),
                vec![
                    json!({ "id": "3", "email": "eve@acme.example", "type": "USER" }),
                    json!({ "id": "g2", "email": "nested@acme.example", "type": "GROUP" }),
                ],
            ),
        );
        // Nested groups (sc-422), one of them back round to the first.
        groups.insert(
            "g2".to_owned(),
            (
                json!({ "id": "g2", "email": "nested@acme.example", "name": "Nested" }),
                vec![
                    json!({ "id": "g3", "email": "deep@acme.example", "type": "GROUP" }),
                    json!({ "id": "g-audit", "email": "audit@acme.example", "type": "GROUP" }),
                ],
            ),
        );
        groups.insert(
            "g3".to_owned(),
            (
                json!({ "id": "g3", "email": "deep@acme.example", "name": "Deep" }),
                vec![json!({ "id": "4", "email": "dan@acme.example", "type": "USER" })],
            ),
        );
        let r = google::Responses {
            domain: Some("acme.example"),
            clients: google::grants(&tokens),
            people: Some(google::People {
                admins: &admins,
                roles: Some(&roles),
                assignments: &role_assignments,
                groups,
                complete: true,
            }),
            delegation: Some(&delegation),
            token_activity: Some(&usage),
            warnings: vec![],
        };
        let d = google::directory(&r, "Google");
        assert_eq!(d.tenant_name, "acme.example (Google Workspace)");
        let ids: Vec<&str> = d.apps.iter().map(|a| a.external_id.as_str()).collect();
        assert_eq!(ids, ["client:ios", "client:zoom.apps", "dwd:1234"]);
        let zoom = &d.apps[1];
        assert_eq!(zoom.scopes.len(), 3);
        assert_eq!(zoom.details["users"], 2);
        assert_eq!(
            zoom.last_used_at,
            Some(time::macros::datetime!(2026-12-02 00:00 UTC))
        );
        assert_eq!(zoom.details["usedApis"], json!(["calendar"]));
        let dwd = &d.apps[2];
        assert_eq!(dwd.auth, AuthMechanism::ServiceAccount);
        assert!(dwd.admin_consent);
        // Admin SDK scopes over every user: owner, not admin.
        assert_eq!(dwd.privilege, Some(Privilege::Owner));
        assert_eq!(zoom.privilege, Some(Privilege::Write));
        assert_eq!(d.removed, ["dwd:gone"]);
        assert_eq!(d.keep_unseen, ["dwd:"]);
        assert!(!d.last_use_complete);
        assert_eq!(d.warnings, Vec::<String>::new());

        // Identities (sc-415).
        assert!(d.identities_complete);
        let id = |k: &str| d.identities.iter().find(|i| i.external_id == k).unwrap();
        let root = id("user:1");
        assert_eq!(root.name, "Root");
        assert_eq!(root.privilege, Some(Privilege::Owner));
        assert_eq!(root.mfa, Some(Mfa::Enforced));
        assert_eq!(
            root.last_used_at,
            Some(time::macros::datetime!(2026-12-01 00:00 UTC))
        );
        let help = id("user:2");
        assert_eq!(help.privilege, None, "an organizational unit's only");
        assert_eq!(help.enabled, Some(false));
        assert_eq!(help.mfa, Some(Mfa::NotEnforced));
        assert_eq!(help.last_used_at, None);
        assert_eq!(
            help.details["scopedRoles"],
            json!(["Help Desk Admin (ou-sales)"])
        );
        assert_eq!(id("role:10").privilege, Some(Privilege::Owner));
        assert_eq!(id("role:12").privilege, Some(Privilege::Read));
        assert_eq!(id("group:g-audit").name, "Auditors");
        assert_eq!(id("user:3").privilege, Some(Privilege::Read));
        assert!(d.identities.iter().all(|i| i.external_id != "user:g2"));
        // Nested: kept as group → group edges, the role reaching down.
        assert_eq!(id("group:g2").name, "Nested");
        assert_eq!(id("group:g3").privilege, Some(Privilege::Read));
        assert_eq!(id("user:4").privilege, Some(Privilege::Read));
        assert_eq!(id("user:4").details["roles"], json!(["Auditors"]));
        let linked = |from: &str, to: &str| d.links.iter().any(|l| l.from == from && l.to == to);
        assert!(linked("group:g2", "group:g-audit"));
        assert!(linked("group:g3", "group:g2"));
        assert!(linked("user:4", "group:g3"));
        assert!(linked("group:g-audit", "group:g2"), "the cycle, once");
        assert!(
            d.links
                .iter()
                .any(|l| l.from == "user:3" && l.to == "group:g-audit")
        );
        assert!(
            d.links
                .iter()
                .any(|l| l.from == "role:10" && l.to == "tenant")
        );
    }

    #[test]
    fn google_without_the_audit_log_removes_no_delegation() {
        let r = google::Responses::default();
        let d = google::directory(&r, "G");
        assert_eq!(d.apps.len(), 0);
        assert_eq!(d.removed.len(), 0);
        assert_eq!(d.warnings.len(), 3, "{:?}", d.warnings);
        assert_eq!(d.keep_unseen, ["dwd:", "user:", "group:", "role:"]);
    }

    #[test]
    fn google_without_roles_still_maps_super_admins() {
        let admins = vec![
            json!({ "id": "1", "primaryEmail": "root@acme.example", "isAdmin": true }),
            json!({ "id": "2", "primaryEmail": "help@acme.example", "isDelegatedAdmin": true }),
        ];
        let r = google::Responses {
            people: Some(google::People {
                admins: &admins,
                complete: true,
                ..google::People::default()
            }),
            ..google::Responses::default()
        };
        let d = google::directory(&r, "G");
        assert!(!d.identities_complete, "other roles unknown");
        let ids: Vec<&str> = d
            .identities
            .iter()
            .map(|i| i.external_id.as_str())
            .collect();
        assert_eq!(ids, ["role:super-admin", "user:1"]);
        assert_eq!(d.identities[1].privilege, Some(Privilege::Owner));
        assert!(d.warnings.iter().any(|w| w.contains("rolemanagement")));
    }
}
