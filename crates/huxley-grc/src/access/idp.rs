//! Identity providers' own records in the access map (sc-403, ADR-161):
//! Entra ID enterprise apps (service principals) with their app-role
//! assignments, OAuth 2.0 permission grants, owners, credentials and
//! sign-in activity, and Google Workspace's OAuth tokens and domain-wide
//! delegation, read through the organization's `msgraph` and
//! `googleworkspace` connections.
//!
//! The engine fetches (read-only actions, `huxley_engine`'s access sync);
//! [`entra::directory`] and [`google::directory`] turn the responses into
//! a [`Directory`] without a database; [`apply`] keeps it as `entra` or
//! `google_workspace` nodes and edges, one set per connection. A re-sync
//! refreshes them and removes what's gone; hand-entered nodes and edges
//! are never touched. Only credentials' names and dates are kept: never a
//! secret, its hint or a certificate's key.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::format_description::well_known::Rfc3339;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use super::analysis::privilege_from_scopes;
use super::import::{Facts, Run};
use super::{
    AuthMechanism, CredentialStorage, Criticality, EdgeKind, NodeKind, NodeStatus, Source, Tenancy,
};
use crate::GrcResult;

/// Most apps one provider connection adds.
pub const MAX_APPS: usize = 1_000;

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
    /// Whether every app's last use is known (an app without one was never
    /// used); otherwise an app's last use is kept when none was found.
    pub last_use_complete: bool,
    /// Apps not reported but kept, by `external_id` prefix, unless named in
    /// `removed` (domain-wide delegation, read from an audit log that keeps
    /// six months).
    pub keep_unseen: Option<&'static str>,
    pub removed: Vec<String>,
    /// What couldn't be read, in plain words.
    pub warnings: Vec<String>,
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

/// Entra ID (Microsoft Graph).
pub mod entra {
    use super::{
        App, AuthMechanism, BTreeSet, Credential, CredentialStorage, Date, Directory, HashMap,
        Provider, Tenancy, Value, clip, credentials, current, json, rfc3339, s, sorted, when,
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
        /// `GET beta/reports/servicePrincipalSignInActivities`; `None` when
        /// it couldn't be read (it needs Entra ID P1 or P2).
        pub sign_ins: Option<&'a [Value]>,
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
                scopes: sorted(scopes),
                admin_consent: admin_consented || !app_perms.is_empty(),
                tenancy,
                storage: (tenancy == Tenancy::MultiTenant).then_some(CredentialStorage::Vendor),
                enabled: sp["accountEnabled"] != json!(false),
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
            warnings.push(
                "Sign-in activity couldn't be read (it needs AuditLog.Read.All and Entra ID P1 or P2): last use is kept as it was."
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
        Directory {
            provider: Provider::Entra,
            tenant_name,
            tenant_details: json!({
                "provider": "entra",
                "tenantId": tenant_id,
                "domain": domain,
            }),
            apps,
            last_use_complete: r.sign_ins.is_some(),
            keep_unseen: None,
            removed: Vec::new(),
            warnings,
        }
    }
}

/// Google Workspace (Admin SDK Directory and Reports APIs).
pub mod google {
    use super::{
        App, AuthMechanism, BTreeMap, BTreeSet, CredentialStorage, Directory, OffsetDateTime,
        Provider, Tenancy, Value, clip, json, rfc3339, s, sorted, when,
    };

    /// What the Admin SDK returned.
    #[derive(Debug, Default)]
    pub struct Responses<'a> {
        /// The primary domain, if known.
        pub domain: Option<&'a str>,
        /// Each user's primary email and `tokens.list` items.
        pub tokens: Vec<(String, Vec<Value>)>,
        /// Admin audit events `AUTHORIZE_API_CLIENT_ACCESS` and
        /// `REMOVE_API_CLIENT_ACCESS` (activities, any order); `None` when
        /// they couldn't be read.
        pub delegation: Option<&'a [Value]>,
        /// Token audit `activity` events; `None` when not read.
        pub token_activity: Option<&'a [Value]>,
        pub warnings: Vec<String>,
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

    #[derive(Default)]
    struct Client {
        name: Option<String>,
        scopes: BTreeSet<String>,
        users: BTreeSet<String>,
        native: bool,
        anonymous: bool,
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
        let mut clients: BTreeMap<String, Client> = BTreeMap::new();
        for (user, items) in &r.tokens {
            for t in items {
                let Some(id) = s(&t["clientId"]) else {
                    continue;
                };
                let c = clients.entry(clip(id, 250)).or_default();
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
                c.users.insert(user.clone());
                c.native |= t["nativeApp"] == json!(true);
                c.anonymous |= t["anonymous"] == json!(true);
            }
        }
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
            let last = used.get(id);
            let users: Vec<&String> = c.users.iter().take(25).collect();
            apps.push(App {
                external_id: format!("client:{id}"),
                name: c.name.clone().unwrap_or_else(|| id.clone()),
                auth: AuthMechanism::OauthDelegated,
                scopes: sorted(c.scopes.clone()),
                admin_consent: false,
                tenancy: Tenancy::MultiTenant,
                storage: Some(CredentialStorage::Vendor),
                enabled: true,
                last_used_at: last.map(|l| l.0),
                credential: None,
                details: json!({
                    "provider": "google_workspace",
                    "clientId": id,
                    "users": c.users.len(),
                    "someUsers": users,
                    "nativeApp": c.native,
                    "anonymous": c.anonymous,
                    "usedApis": last.map(|l| l.1.iter().collect::<Vec<_>>()),
                }),
            });
        }
        for (id, (scopes, at)) in &delegated {
            let name = clients
                .get(id)
                .and_then(|c| c.name.clone())
                .unwrap_or_else(|| id.clone());
            let last = used.get(id);
            apps.push(App {
                external_id: format!("dwd:{id}"),
                name: format!("{name} (domain-wide delegation)"),
                auth: AuthMechanism::ServiceAccount,
                scopes: sorted(scopes.iter().cloned().collect()),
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
        Directory {
            provider: Provider::GoogleWorkspace,
            tenant_name,
            tenant_details: json!({ "provider": "google_workspace", "domain": r.domain }),
            apps,
            // The audit log keeps six months, and only a page or so is read.
            last_use_complete: false,
            // Unread delegation: keep every delegation node as it is.
            keep_unseen: Some("dwd:"),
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
    let app_desc = format!("An app in {}.", dir.tenant_name);
    for app in &dir.apps {
        let mut f = Facts::new(source, Some(connection.0), NodeKind::App, &app.name);
        f.external_id = Some(&app.external_id);
        f.auth = Some(app.auth);
        f.privilege = privilege_from_scopes(&app.scopes);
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
        run.edge(
            node,
            tenant,
            EdgeKind::HasScopeOn,
            privilege_from_scopes(&app.scopes),
            &app.scopes,
        )
        .await?;
    }
    // Kept though not reported (delegation the audit log no longer shows).
    if let Some(prefix) = dir.keep_unseen {
        let kept: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
            "SELECT n.id, e.id FROM grc_access_nodes n \
               LEFT JOIN grc_access_edges e ON e.from_node = n.id AND e.imported AND e.source_ref = $2 \
              WHERE n.org_id = $1 AND n.source = $3 AND n.source_ref = $2 \
                AND starts_with(n.external_id, $4) AND NOT (n.external_id = ANY ($5))",
        )
        .bind(org)
        .bind(connection.0)
        .bind(source)
        .bind(prefix)
        .bind(&dir.removed)
        .fetch_all(&mut *run.conn)
        .await?;
        for (node, edge) in kept {
            if !run.nodes.contains(&node) {
                run.nodes.push(node);
            }
            if let Some(e) = edge {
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
        nodes_added: s.nodes_added,
        nodes_updated: s.nodes_updated,
        nodes_removed: removed,
        nodes_disabled: disabled,
        edges_added: s.edges_added,
        edges_removed,
        warnings: dir.warnings.clone(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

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
                json!({ "@odata.type": "#microsoft.graph.user", "displayName": "Ada",
                         "userPrincipalName": "ada@contoso.example" }),
            ],
        );
        let sign_ins = vec![json!({ "appId": "script-app",
            "lastSignInActivity": { "lastSignInDateTime": "2026-12-20T08:00:00Z" },
            "applicationAuthenticationClientSignInActivity": { "lastSignInDateTime": "2026-12-20T08:00:00Z" } })];
        let organization = json!({ "id": tenant, "displayName": "Contoso",
            "verifiedDomains": [{ "name": "contoso.example", "isDefault": true }] });
        let r = entra::Responses {
            organization: Some(&organization),
            service_principals: &sps,
            applications: &applications,
            grants: &grants,
            assignments,
            owners,
            sign_ins: Some(&sign_ins),
        };
        let d = entra::directory(&r, "Contoso Graph", date!(2026 - 12 - 29));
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
        assert_eq!(d.warnings.len(), 2);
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
        let r = google::Responses {
            domain: Some("acme.example"),
            tokens,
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
        assert_eq!(d.removed, ["dwd:gone"]);
        assert_eq!(d.keep_unseen, Some("dwd:"));
        assert!(!d.last_use_complete);
        assert_eq!(d.warnings, Vec::<String>::new());
    }

    #[test]
    fn google_without_the_audit_log_removes_no_delegation() {
        let r = google::Responses::default();
        let d = google::directory(&r, "G");
        assert_eq!(d.apps.len(), 0);
        assert_eq!(d.removed.len(), 0);
        assert_eq!(d.warnings.len(), 2);
    }
}
