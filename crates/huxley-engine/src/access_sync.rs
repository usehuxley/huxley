//! The access map's identity-provider sync (sc-403, ADR-161): reads each
//! of an organization's `msgraph` (Entra ID) and `googleworkspace`
//! connections with read-only (GET) actions, and keeps what they report as
//! the map's `entra` and `google_workspace` nodes and edges
//! ([`huxley_grc::access::idp`]). Run by Import From Huxley and by
//! `core.grc.access_map_sync`, after Huxley's own import. Since sc-415 it
//! reads the privileged identities too (admin roles, who holds them, apps'
//! owners), and Google's OAuth tokens a slice of users a run, going on
//! from where the last run stopped.

use std::collections::HashMap;

use futures_util::future::BoxFuture;
use futures_util::stream::{self, StreamExt};
use huxley_core::RequestContext;
use huxley_db::{OrgScope, begin_scoped};
use huxley_grc::access::Source;
use huxley_grc::access::idp::{self, Directory, Provider, ProviderSummary, entra, google};
use serde_json::{Value as Json, json};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Engine, EngineError, EngineResult};

/// The integrations read, by key.
pub const ENTRA_INTEGRATION: &str = "msgraph";
pub const GOOGLE_INTEGRATION: &str = "googleworkspace";

/// Calls made at once for per-app (Entra) or per-user (Google) details.
const PARALLEL: usize = 8;
/// Most service principals whose assignments and owners are read.
const MAX_DETAILED: usize = 500;
/// Google users whose tokens are read a run (two pages of 500); the next
/// run goes on from there.
const USER_PAGES: usize = 2;
/// Most groups holding a role whose members are read.
const MAX_GROUPS: usize = 50;
/// Most other groups (given an app role on an app, sc-435) whose members
/// and PIM-eligible members are read: the most privileged roles first.
const MAX_APP_GROUPS: usize = 50;
/// Google groups nested in those (sc-422): how deep, and how many more,
/// are read.
const MAX_NESTING: usize = 5;
const MAX_NESTED: usize = 100;

const SP_FIELDS: &str = "id,appId,displayName,appOwnerOrganizationId,servicePrincipalType,accountEnabled,\
    appRoles,appRoleAssignmentRequired,publisherName,verifiedPublisher,preferredSingleSignOnMode,passwordCredentials,keyCredentials";
const APP_FIELDS: &str = "id,appId,displayName,passwordCredentials,keyCredentials";

/// One connection's read: what it says, or why it couldn't be read.
type Fetched = Result<Directory, String>;
/// A Google user's email and OAuth tokens.
type Tokens = Result<(String, Vec<Json>), String>;
/// A service principal's ID, app role assignments and owners.
type Detail = Result<(String, Vec<Json>, Vec<Json>), String>;
/// A service principal's ID, and who is given its app roles (sc-435).
type Assignees = Result<(String, Vec<Json>), Failed>;
/// A group's ID, the group (Google) and its members.
type Members = Result<(String, Json, Vec<Json>), String>;

struct Conn<'a> {
    integration: &'a str,
    key: &'a str,
    org: Uuid,
}

impl Engine {
    /// Reads `org`'s identity-provider connections and keeps what they
    /// report in its access map; then removes the nodes of connections
    /// gone since. A connection that can't be read is left as it was.
    pub async fn access_map_provider_sync(
        &self,
        ctx: &RequestContext,
        org: Uuid,
    ) -> EngineResult<Vec<ProviderSummary>> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let found: Vec<(Uuid, String, String, String)> = sqlx::query_as(
            "SELECT c.id, c.key, c.name, i.key FROM connections c JOIN integrations i ON i.id = c.integration_id \
              WHERE c.org_id = $1 AND i.key IN ($2, $3) ORDER BY lower(c.name), c.id LIMIT 20",
        )
        .bind(org)
        .bind(ENTRA_INTEGRATION)
        .bind(GOOGLE_INTEGRATION)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let mut done = Vec::new();
        for (id, key, name, integration) in &found {
            let (provider, fetched) = if integration == ENTRA_INTEGRATION {
                (Provider::Entra, self.read_entra(org, *id, key, name).await)
            } else {
                (
                    Provider::GoogleWorkspace,
                    self.read_google(org, *id, key, name).await,
                )
            };
            let summary = match fetched {
                Ok(dir) => {
                    let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
                    let s = idp::apply(&mut tx, ctx, org, (*id, name), &dir)
                        .await
                        .map_err(|e| EngineError::Document(e.to_string()))?;
                    tx.commit().await?;
                    s
                }
                Err(why) => ProviderSummary::failed(*id, name, provider, why),
            };
            done.push(summary);
        }
        let live: Vec<Uuid> = found.iter().map(|c| c.0).collect();
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        idp::prune_connections(&mut tx, org, &live)
            .await
            .map_err(|e| EngineError::Document(e.to_string()))?;
        tx.commit().await?;
        Ok(done)
    }

    /// One call: the body, or with `pages` every page's items
    /// (`{items, truncated}`). The failure otherwise.
    async fn idp_call(
        &self,
        c: &Conn<'_>,
        action: &str,
        inputs: Json,
        pages: Option<u64>,
    ) -> Result<Json, Failed> {
        let mut request = json!({
            "action": format!("{}/{action}", c.integration),
            "connection": c.key,
            "inputs": inputs,
        });
        if let Some(max) = pages {
            request["all_pages"] = json!(true);
            request["max_pages"] = json!(max);
        }
        match self.poll_action(c.org, &request).await {
            Ok(Ok(body)) => Ok(body),
            Ok(Err(failure)) => Err(Failed {
                message: format!(
                    "{action}: {}",
                    failure["message"].as_str().unwrap_or("the call failed")
                ),
                transient: transient(&failure),
                licence: licence(&failure),
            }),
            Err(e) => Err(Failed {
                message: format!("{action}: {e}"),
                transient: true,
                licence: false,
            }),
        }
    }

    /// Every page's items.
    async fn idp_list(
        &self,
        c: &Conn<'_>,
        action: &str,
        inputs: Json,
        max_pages: u64,
        warnings: &mut Vec<String>,
    ) -> Result<Vec<Json>, Failed> {
        let body = self.idp_call(c, action, inputs, Some(max_pages)).await?;
        if body["truncated"] == json!(true) {
            warnings.push(format!(
                "{action}: only the first {max_pages} pages were read."
            ));
        }
        Ok(items(&body["items"]))
    }

    #[allow(clippy::too_many_lines)] // apps, then identities
    async fn read_entra(&self, org: Uuid, connection: Uuid, key: &str, name: &str) -> Fetched {
        let c = Conn {
            integration: ENTRA_INTEGRATION,
            key,
            org,
        };
        let mut warnings = Vec::new();
        let organization = self
            .idp_call(&c, "getOrganization", json!({}), None)
            .await
            .ok()
            .and_then(|b| b["value"].get(0).cloned());
        let sps = self
            .idp_list(
                &c,
                "listServicePrincipals",
                json!({ "$select": SP_FIELDS, "$top": 999 }),
                100,
                &mut warnings,
            )
            .await?;
        let grants = self
            .idp_list(
                &c,
                "listOauth2PermissionGrants",
                json!({ "$top": 999 }),
                100,
                &mut warnings,
            )
            .await?;
        let applications = match self
            .idp_list(
                &c,
                "listApplications",
                json!({ "$select": APP_FIELDS, "$top": 999 }),
                100,
                &mut warnings,
            )
            .await
        {
            Ok(a) => a,
            Err(why) => {
                warnings.push(format!(
                    "App registrations' credentials couldn't be read ({why})."
                ));
                Vec::new()
            }
        };
        let detailed: Vec<String> = sps
            .iter()
            .filter(|sp| entra::needs_detail(sp))
            .filter_map(|sp| sp["id"].as_str().map(str::to_owned))
            .take(MAX_DETAILED)
            .collect();
        if detailed.len() == MAX_DETAILED {
            warnings.push(format!(
                "Only the first {MAX_DETAILED} apps' permissions and owners were read."
            ));
        }
        // A missing app role assignment would understate what an app can
        // do: any failure here fails the read, and nothing changes.
        // The futures made first: a stream mapping with a closure here
        // makes the engine's own futures fail to be `Send`.
        let calls: Vec<BoxFuture<'_, Detail>> = detailed
            .iter()
            .map(|id| self.entra_detail(&c, id))
            .collect();
        let details: Vec<Detail> = stream::iter(calls)
            .buffer_unordered(PARALLEL)
            .collect()
            .await;
        let mut assignments = HashMap::new();
        let mut owners = HashMap::new();
        for d in details {
            let (id, a, o) = d?;
            assignments.insert(id.clone(), a);
            owners.insert(id, o);
        }
        // Who is assigned to the apps (sc-435): the groups given an app
        // role are mapped, with their members and PIM-eligible members.
        let assignees: Vec<String> = sps
            .iter()
            .filter(|sp| entra::needs_assignees(sp))
            .filter_map(|sp| sp["id"].as_str().map(str::to_owned))
            .take(MAX_DETAILED)
            .collect();
        let calls: Vec<BoxFuture<'_, Assignees>> = assignees
            .iter()
            .map(|id| self.entra_assignees(&c, id))
            .collect();
        let found: Vec<Assignees> = stream::iter(calls)
            .buffer_unordered(PARALLEL)
            .collect()
            .await;
        let mut assigned_to = HashMap::new();
        let mut unread = 0;
        for a in found {
            match a {
                Ok((id, list)) => {
                    assigned_to.insert(id, list);
                }
                Err(_) => unread += 1,
            }
        }
        if unread > 0 {
            warnings.push(format!(
                "Who is assigned to {unread} app{} couldn't be read: the groups given their app roles may be missing, and users and groups not found were left as they were.",
                if unread == 1 { "" } else { "s" }
            ));
        }
        let app_groups: Vec<String> = {
            let all = entra::assigned_groups(&entra::Responses {
                service_principals: &sps,
                assigned_to: assigned_to.clone(),
                ..entra::Responses::default()
            });
            if all.len() > MAX_APP_GROUPS {
                warnings.push(format!(
                    "{} groups are given app roles: only the {MAX_APP_GROUPS} with the most privileged roles had their members and PIM-eligible members read.",
                    all.len()
                ));
            }
            all.into_iter().take(MAX_APP_GROUPS).map(|g| g.0).collect()
        };
        // The sign-in and MFA registration reports need Entra ID P1 or P2:
        // Graph's licence errors are told apart (sc-439), and the reads
        // that need the same licence aren't tried after one.
        let mut reports_unlicensed = false;
        let sign_ins = match self
            .idp_list(
                &c,
                "listServicePrincipalSignInActivities",
                json!({}),
                100,
                &mut warnings,
            )
            .await
        {
            Ok(list) => Some(list),
            Err(f) => {
                reports_unlicensed = f.licence;
                None
            }
        };
        let mut roles = self.entra_roles(&c, &app_groups, &mut warnings).await;
        if let Some(r) = roles.as_mut() {
            r.complete &= unread == 0;
            // Eligibility kept stale (sc-435): its edges from the last sync,
            // so the holders' details match them.
            if !r.stale.is_empty() {
                let mut tx = begin_scoped(self.db(), &OrgScope::System)
                    .await
                    .map_err(|e| e.to_string())?;
                r.kept = idp::stale_links(&mut tx, org, connection, Source::Entra, &r.stale)
                    .await
                    .map_err(|e| e.to_string())?;
                tx.commit().await.map_err(|e| e.to_string())?;
            }
        }
        let registration = match &roles {
            Some(_) if !reports_unlicensed => match self
                .idp_list(
                    &c,
                    "listUserRegistrationDetails",
                    json!({ "$top": 999 }),
                    20,
                    &mut Vec::new(),
                )
                .await
            {
                Ok(list) => Some(list),
                Err(f) => {
                    reports_unlicensed |= f.licence;
                    None
                }
            },
            _ => None,
        };
        let people = roles.as_ref().map(|r| entra::People {
            role_definitions: &r.definitions,
            role_assignments: &r.assigned,
            role_eligibilities: r.eligible.as_deref(),
            role_policies: r.policies.as_deref(),
            group_members: r.members.clone(),
            group_eligibilities: r.pim.eligible.clone(),
            group_policies: r.pim.policies.clone(),
            stale: r.stale.clone(),
            kept: r.kept.clone(),
            unlicensed: r.unlicensed,
            registration: registration.as_deref(),
            complete: r.complete,
        });
        let r = entra::Responses {
            organization: organization.as_ref(),
            service_principals: &sps,
            applications: &applications,
            grants: &grants,
            assignments,
            owners,
            assigned_to,
            sign_ins: sign_ins.as_deref(),
            reports_unlicensed,
            people,
        };
        let mut dir = entra::directory(&r, name, OffsetDateTime::now_utc().date());
        let (found, unlicensed) = if reports_unlicensed {
            (None, true)
        } else {
            self.entra_sign_ins(&c, &entra::user_ids(&dir)).await
        };
        entra::sign_ins(&mut dir, found.as_ref(), unlicensed);
        dir.warnings.extend(warnings);
        Ok(dir)
    }

    /// The users' last sign-in (`signInActivity`), by object ID (sc-422).
    /// `None` when the first can't be read (it needs AuditLog.Read.All
    /// and Entra ID P1 or P2): the rest aren't tried; and whether Graph
    /// refused it for want of the licence (sc-439). A user who can't be
    /// read after that is left out.
    async fn entra_sign_ins(
        &self,
        c: &Conn<'_>,
        users: &[String],
    ) -> (Option<HashMap<String, Json>>, bool) {
        let Some((first, rest)) = users.split_first() else {
            return (None, false);
        };
        let mut found = HashMap::new();
        let one = match self.entra_sign_in(c, first).await {
            Ok(one) => one,
            Err(f) => return (None, f.licence),
        };
        found.insert(one.0, one.1);
        let calls: Vec<BoxFuture<'_, Result<(String, Json), Failed>>> =
            rest.iter().map(|u| self.entra_sign_in(c, u)).collect();
        let read: Vec<Result<(String, Json), Failed>> = stream::iter(calls)
            .buffer_unordered(PARALLEL)
            .collect()
            .await;
        found.extend(read.into_iter().flatten());
        (Some(found), false)
    }

    fn entra_sign_in<'a>(
        &'a self,
        c: &'a Conn<'a>,
        user: &'a str,
    ) -> BoxFuture<'a, Result<(String, Json), Failed>> {
        Box::pin(async move {
            let body = self
                .idp_call(
                    c,
                    "getUser",
                    json!({ "user": user, "$select": "id,signInActivity" }),
                    None,
                )
                .await?;
            Ok((user.to_owned(), body))
        })
    }

    /// Who is given a service principal's app roles (sc-435).
    fn entra_assignees<'a>(&'a self, c: &'a Conn<'a>, id: &'a str) -> BoxFuture<'a, Assignees> {
        Box::pin(async move {
            let list = self
                .idp_list(
                    c,
                    "listServicePrincipalAppRoleAssignedTo",
                    json!({ "servicePrincipal": id, "$top": 999 }),
                    5,
                    &mut Vec::new(),
                )
                .await?;
            Ok((id.to_owned(), list))
        })
    }

    /// A service principal's app role assignments and owners. Boxed, so
    /// the calls made at once stay `Send`.
    fn entra_detail<'a>(&'a self, c: &'a Conn<'a>, id: &'a str) -> BoxFuture<'a, Detail> {
        Box::pin(async move {
            let mut w = Vec::new();
            let assigned = self
                .idp_list(
                    c,
                    "listServicePrincipalAppRoleAssignments",
                    json!({ "servicePrincipal": id, "$top": 999 }),
                    10,
                    &mut w,
                )
                .await?;
            let owners = self
                .idp_list(
                    c,
                    "listServicePrincipalOwners",
                    json!({ "servicePrincipal": id,
                            "$select": "id,displayName,userPrincipalName,accountEnabled" }),
                    2,
                    &mut w,
                )
                .await?;
            Ok((id.to_owned(), assigned, owners))
        })
    }

    /// Entra's role definitions, active and PIM-eligible role assignments
    /// (with who holds them) and the members of the groups among them, and
    /// whether every group's were read; the same for `app_groups` (given an
    /// app role, sc-435). `None` when the roles couldn't be read.
    #[allow(clippy::too_many_lines)] // roles, eligibility, groups
    async fn entra_roles(
        &self,
        c: &Conn<'_>,
        app_groups: &[String],
        warnings: &mut Vec<String>,
    ) -> Option<EntraRoles> {
        let definitions = self
            .idp_list(
                c,
                "listRoleDefinitions",
                json!({ "$select": "id,displayName,templateId,isBuiltIn" }),
                10,
                warnings,
            )
            .await
            .ok()?;
        let assigned = self
            .idp_list(
                c,
                "listRoleAssignments",
                json!({ "$expand": "principal" }),
                50,
                warnings,
            )
            .await
            .ok()?;
        // Without Entra ID P2 (or ID Governance), or without
        // RoleEligibilitySchedule.Read.Directory, Graph refuses: only the
        // active assignments are mapped. A timeout or server error keeps
        // the last sync's eligible roles, marked stale (sc-429). Graph's
        // licence errors are told apart (sc-435): PIM for Groups isn't
        // tried then, as it needs the same licence.
        let mut stale = Vec::new();
        let mut unlicensed = false;
        let eligible = match self
            .idp_list(
                c,
                "listRoleEligibilityScheduleInstances",
                json!({ "$expand": "principal" }),
                50,
                warnings,
            )
            .await
        {
            Ok(list) => Some(list),
            Err(f) => {
                if f.transient {
                    stale.push("role:".to_owned());
                }
                unlicensed = f.licence;
                None
            }
        };
        // What activating each needs (sc-429): read when someone is eligible.
        let policies = match &eligible {
            Some(list) if !list.is_empty() => self
                .idp_list(
                    c,
                    "listRoleManagementPolicyAssignments",
                    json!({ "$filter": "scopeId eq '/' and scopeType eq 'DirectoryRole'",
                            "$expand": "policy($expand=rules)" }),
                    10,
                    warnings,
                )
                .await
                .ok(),
            _ => None,
        };
        let mut groups: Vec<String> = assigned
            .iter()
            .chain(eligible.iter().flatten())
            .filter(|a| a["principal"]["@odata.type"] == json!("#microsoft.graph.group"))
            .filter_map(|a| a["principal"]["id"].as_str().map(str::to_owned))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .take(MAX_GROUPS)
            .collect();
        for g in app_groups {
            if !groups.contains(g) {
                groups.push(g.clone());
            }
        }
        let calls: Vec<BoxFuture<'_, Members>> =
            groups.iter().map(|g| self.entra_members(c, g)).collect();
        let found: Vec<Members> = stream::iter(calls)
            .buffer_unordered(PARALLEL)
            .collect()
            .await;
        let mut members = HashMap::new();
        let mut complete = true;
        for m in found {
            match m {
                Ok((id, _, list)) => {
                    members.insert(id, list);
                }
                Err(_) => complete = false,
            }
        }
        let pim = if unlicensed {
            PimGroups::default()
        } else {
            self.entra_pim_groups(c, &groups, &mut stale, warnings)
                .await
        };
        Some(EntraRoles {
            definitions,
            assigned,
            eligible,
            policies,
            members,
            pim,
            stale,
            kept: Vec::new(),
            unlicensed,
            complete,
        })
    }

    /// PIM for Groups (sc-429): the eligible members and owners of each
    /// group holding a role or given an app role (sc-435), and what
    /// activating them needs. A group whose eligibility timed out or
    /// failed on Graph's side is named in `stale` (`group:<id>`); one Graph
    /// refuses (no permission, no licence) has none, with a warning.
    async fn entra_pim_groups(
        &self,
        c: &Conn<'_>,
        groups: &[String],
        stale: &mut Vec<String>,
        warnings: &mut Vec<String>,
    ) -> PimGroups {
        let calls: Vec<BoxFuture<'_, PimGroup>> =
            groups.iter().map(|g| self.entra_pim_group(c, g)).collect();
        let found: Vec<PimGroup> = stream::iter(calls)
            .buffer_unordered(PARALLEL)
            .collect()
            .await;
        let mut pim = PimGroups::default();
        let (mut refused, mut unlicensed, mut no_policy) = (0, 0, 0);
        for (id, eligible, policies) in found {
            match eligible {
                Ok(list) => {
                    match policies {
                        Some(Ok(p)) => {
                            pim.policies.insert(id.clone(), p);
                        }
                        Some(Err(_)) => no_policy += 1,
                        None => {}
                    }
                    pim.eligible.insert(id, list);
                }
                Err(f) if f.transient => stale.push(format!("group:{id}")),
                Err(f) if f.licence => unlicensed += 1,
                Err(_) => refused += 1,
            }
        }
        stale.sort();
        if refused > 0 {
            warnings.push(format!(
                "PIM for Groups eligibility couldn't be read for {refused} group{} (it needs PrivilegedEligibilitySchedule.Read.AzureADGroup): only their active members were mapped.",
                if refused == 1 { "" } else { "s" }
            ));
        }
        if unlicensed > 0 {
            warnings.push(format!(
                "PIM for Groups eligibility couldn't be read for {unlicensed} group{}: the tenant needs Microsoft Entra ID P2 or Microsoft Entra ID Governance. Only their active members were mapped.",
                if unlicensed == 1 { "" } else { "s" }
            ));
        }
        if no_policy > 0 {
            warnings.push(format!(
                "PIM for Groups activation requirements couldn't be read for {no_policy} group{} (they need RoleManagementPolicy.Read.AzureADGroup): their eligible members are scored as if activating needed nothing.",
                if no_policy == 1 { "" } else { "s" }
            ));
        }
        pim
    }

    fn entra_pim_group<'a>(&'a self, c: &'a Conn<'a>, group: &'a str) -> BoxFuture<'a, PimGroup> {
        Box::pin(async move {
            let mut w = Vec::new();
            let eligible = self
                .idp_list(
                    c,
                    "listGroupEligibilityScheduleInstances",
                    json!({ "$filter": format!("groupId eq '{group}'"), "$expand": "principal" }),
                    5,
                    &mut w,
                )
                .await;
            let policies = match &eligible {
                Ok(list) if !list.is_empty() => Some(
                    self.idp_list(
                        c,
                        "listRoleManagementPolicyAssignments",
                        json!({ "$filter": format!("scopeId eq '{group}' and scopeType eq 'Group'"),
                                "$expand": "policy($expand=rules)" }),
                        2,
                        &mut w,
                    )
                    .await,
                ),
                _ => None,
            };
            (group.to_owned(), eligible, policies)
        })
    }

    fn entra_members<'a>(&'a self, c: &'a Conn<'a>, group: &'a str) -> BoxFuture<'a, Members> {
        Box::pin(async move {
            let list = self
                .idp_list(
                    c,
                    "listGroupMembers",
                    json!({ "group": group, "$top": 999,
                            "$select": "id,displayName,userPrincipalName,accountEnabled,userType" }),
                    2,
                    &mut Vec::new(),
                )
                .await?;
            Ok((group.to_owned(), Json::Null, list))
        })
    }

    /// A Google group (for its name) and its members.
    fn google_members<'a>(&'a self, c: &'a Conn<'a>, group: &'a str) -> BoxFuture<'a, Members> {
        Box::pin(async move {
            let found = self
                .idp_call(c, "getGroup", json!({ "groupKey": group }), None)
                .await?;
            let list = self
                .idp_list(
                    c,
                    "listGroupMembers",
                    json!({ "groupKey": group, "maxResults": 200 }),
                    10,
                    &mut Vec::new(),
                )
                .await?;
            Ok((group.to_owned(), found, list))
        })
    }

    /// Google's admins, roles, role assignments and the groups holding a
    /// role. `None` when not even the admins could be read.
    async fn google_people(
        &self,
        c: &Conn<'_>,
        warnings: &mut Vec<String>,
    ) -> Option<GooglePeople> {
        let mut admins = Vec::new();
        for query in ["isAdmin=true", "isDelegatedAdmin=true"] {
            let found = self
                .idp_list(
                    c,
                    "listUsers",
                    json!({ "customer": "my_customer", "query": query, "maxResults": 500,
                            "fields": "users(id,primaryEmail,name/fullName,suspended,isAdmin,isDelegatedAdmin,isEnrolledIn2Sv,isEnforcedIn2Sv,lastLoginTime),nextPageToken" }),
                    2,
                    warnings,
                )
                .await
                .ok()?;
            admins.extend(found);
        }
        let roles = self
            .idp_list(
                c,
                "listRoles",
                json!({ "customer": "my_customer", "maxResults": 100 }),
                10,
                &mut Vec::new(),
            )
            .await
            .ok();
        let mut assignments = Vec::new();
        let mut complete = true;
        if roles.is_some() {
            match self
                .idp_list(
                    c,
                    "listRoleAssignments",
                    json!({ "customer": "my_customer", "maxResults": 200 }),
                    20,
                    warnings,
                )
                .await
            {
                Ok(a) => assignments = a,
                Err(_) => complete = false,
            }
        }
        let groups: Vec<String> = assignments
            .iter()
            .filter(|a| a["assigneeType"] == json!("group"))
            .filter_map(|a| a["assignedTo"].as_str().map(str::to_owned))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .take(MAX_GROUPS)
            .collect();
        let (by_group, read) = self.google_groups(c, groups, warnings).await;
        complete &= read;
        Some(GooglePeople {
            admins,
            roles,
            assignments,
            groups: by_group,
            complete,
        })
    }

    /// The groups holding a role (each with its members), then the groups
    /// in them, a level at a time (sc-422): each group once, however they
    /// nest. And whether every one was read.
    async fn google_groups(
        &self,
        c: &Conn<'_>,
        groups: Vec<String>,
        warnings: &mut Vec<String>,
    ) -> (HashMap<String, (Json, Vec<Json>)>, bool) {
        let mut complete = true;
        let mut by_group = HashMap::new();
        let mut asked: std::collections::HashSet<String> = groups.iter().cloned().collect();
        let mut level = groups;
        let mut nested = 0;
        for depth in 0..=MAX_NESTING {
            if level.is_empty() {
                break;
            }
            let calls: Vec<BoxFuture<'_, Members>> =
                level.iter().map(|g| self.google_members(c, g)).collect();
            let found: Vec<Members> = stream::iter(calls)
                .buffer_unordered(PARALLEL)
                .collect()
                .await;
            let mut next = Vec::new();
            for m in found {
                match m {
                    Ok((id, group, list)) => {
                        for inner in list
                            .iter()
                            .filter(|m| m["type"] == json!("GROUP"))
                            .filter_map(|m| m["id"].as_str())
                        {
                            if !asked.contains(inner) {
                                next.push(inner.to_owned());
                            }
                        }
                        by_group.insert(id, (group, list));
                    }
                    Err(_) => complete = false,
                }
            }
            next.sort();
            next.dedup();
            if next.is_empty() {
                break;
            }
            let room = MAX_NESTED - nested;
            if depth == MAX_NESTING || next.len() > room {
                warnings.push(format!(
                    "Groups nested more than {MAX_NESTING} deep, or more than {MAX_NESTED} nested groups, weren't all read: users and groups not found were left as they were."
                ));
                complete = false;
                if depth == MAX_NESTING {
                    break;
                }
                next.truncate(room);
            }
            nested += next.len();
            asked.extend(next.iter().cloned());
            level = next;
        }
        (by_group, complete)
    }

    /// One run's slice of users (their emails) from `cursor`, and where
    /// the next run goes on from (`None`: this was the last).
    async fn google_users(
        &self,
        c: &Conn<'_>,
        mut cursor: Option<String>,
    ) -> Result<(Vec<String>, Option<String>), String> {
        let mut emails = Vec::new();
        for _ in 0..USER_PAGES {
            let mut inputs = json!({ "customer": "my_customer", "maxResults": 500, "orderBy": "email",
                                     "fields": "users(primaryEmail,suspended),nextPageToken" });
            if let Some(token) = &cursor {
                inputs["pageToken"] = json!(token);
            }
            let body = self.idp_call(c, "listUsers", inputs, None).await?;
            emails.extend(
                items(&body["users"])
                    .iter()
                    .filter_map(|u| u["primaryEmail"].as_str().map(str::to_owned)),
            );
            cursor = body["nextPageToken"]
                .as_str()
                .filter(|t| !t.is_empty())
                .map(str::to_owned);
            if cursor.is_none() {
                break;
            }
        }
        Ok((emails, cursor))
    }

    /// A Google user's OAuth tokens.
    fn google_tokens<'a>(&'a self, c: &'a Conn<'a>, email: &'a str) -> BoxFuture<'a, Tokens> {
        Box::pin(async move {
            let body = self
                .idp_call(c, "listUserTokens", json!({ "userKey": email }), None)
                .await?;
            Ok((email.to_owned(), items(&body["items"])))
        })
    }

    async fn read_google(&self, org: Uuid, id: Uuid, key: &str, name: &str) -> Fetched {
        let c = Conn {
            integration: GOOGLE_INTEGRATION,
            key,
            org,
        };
        let mut warnings = Vec::new();
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(|e| e.to_string())?;
        let cursor = idp::user_cursor(&mut tx, id)
            .await
            .map_err(|e| e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())?;
        let resumed = cursor.is_some();
        let (emails, next) = match self.google_users(&c, cursor).await {
            Ok(found) => found,
            // A page token Google no longer takes: start over.
            Err(_) if resumed => {
                warnings.push(
                    "The last run's place in the user list had expired: this run started from the first user."
                        .to_owned(),
                );
                self.google_users(&c, None).await?
            }
            Err(why) => return Err(why),
        };
        // A user's tokens missed would remove their apps: any failure
        // fails the read, and nothing changes.
        let calls: Vec<BoxFuture<'_, Tokens>> = emails
            .iter()
            .map(|email| self.google_tokens(&c, email))
            .collect();
        let tokens: Vec<Tokens> = stream::iter(calls)
            .buffer_unordered(PARALLEL)
            .collect()
            .await;
        let tokens = tokens.into_iter().collect::<Result<Vec<_>, String>>()?;
        if next.is_some() || resumed {
            warnings.push(format!(
                "The domain has more users than one run reads ({}): their OAuth tokens are read {} a night, each run going on where the last stopped, and apps are mapped from every user's tokens as last read.",
                USER_PAGES * 500,
                USER_PAGES * 500
            ));
        }
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(|e| e.to_string())?;
        let clients = idp::save_tokens(&mut tx, org, id, &tokens, next.as_deref())
            .await
            .map_err(|e| e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())?;
        let mut delegation = Vec::new();
        let mut delegation_read = true;
        for event in ["AUTHORIZE_API_CLIENT_ACCESS", "REMOVE_API_CLIENT_ACCESS"] {
            match self
                .idp_list(
                    &c,
                    "listActivities",
                    json!({ "userKey": "all", "applicationName": "admin", "eventName": event, "maxResults": 1000 }),
                    10,
                    &mut warnings,
                )
                .await
            {
                Ok(found) => delegation.extend(found),
                Err(_) => delegation_read = false,
            }
        }
        let activity = self
            .idp_list(
                &c,
                "listActivities",
                json!({ "userKey": "all", "applicationName": "token", "eventName": "activity", "maxResults": 1000 }),
                3,
                &mut Vec::new(),
            )
            .await
            .ok();
        let people = self.google_people(&c, &mut warnings).await;
        let domain = main_domain(&emails);
        let r = google::Responses {
            domain: domain.as_deref(),
            clients,
            people: people.as_ref().map(|p| google::People {
                admins: &p.admins,
                roles: p.roles.as_deref(),
                assignments: &p.assignments,
                groups: p.groups.clone(),
                complete: p.complete,
            }),
            delegation: delegation_read.then_some(delegation.as_slice()),
            token_activity: activity.as_deref(),
            warnings,
        };
        Ok(google::directory(&r, name))
    }
}

/// What [`Engine::entra_roles`] read.
struct EntraRoles {
    definitions: Vec<Json>,
    assigned: Vec<Json>,
    /// `None`: PIM-eligible assignments couldn't be read.
    eligible: Option<Vec<Json>>,
    /// The roles' PIM policies (sc-429); `None`: not read.
    policies: Option<Vec<Json>>,
    members: HashMap<String, Vec<Json>>,
    pim: PimGroups,
    /// Eligibility that failed for now (sc-429): see
    /// [`entra::People::stale`].
    stale: Vec<String>,
    /// Its edges from the last sync (sc-435): [`entra::People::kept`].
    kept: Vec<idp::KeptLink>,
    /// Graph said PIM needs a licence the tenant lacks (sc-435).
    unlicensed: bool,
    complete: bool,
}

/// PIM for Groups, by group ID (sc-429): eligible members and owners, and
/// the groups' policies.
#[derive(Default)]
struct PimGroups {
    eligible: HashMap<String, Vec<Json>>,
    policies: HashMap<String, Vec<Json>>,
}

/// A group's ID, its PIM eligibility, and (when someone is eligible) its
/// policies.
type PimGroup = (
    String,
    Result<Vec<Json>, Failed>,
    Option<Result<Vec<Json>, Failed>>,
);

/// A failed call (sc-429): its message, and whether it may work next time
/// (a timeout, a network error, a rate limit, or a 5xx) rather than being
/// refused (403, a missing licence, a bad request); and whether Graph
/// refused it for want of a licence (sc-435).
#[derive(Debug)]
struct Failed {
    message: String,
    transient: bool,
    licence: bool,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<Failed> for String {
    fn from(f: Failed) -> Self {
        f.message
    }
}

/// Whether an action's failure may pass: see [`Failed`].
fn transient(failure: &Json) -> bool {
    match failure["kind"].as_str() {
        Some("timeout" | "network" | "rate_limited" | "internal") => true,
        Some("http") => failure["status"]
            .as_u64()
            .is_none_or(|s| s >= 500 || s == 408 || s == 429),
        _ => false,
    }
}

/// Graph's error codes for a tenant without the licence a feature needs
/// (sc-435). Microsoft's docs say to code against `error.code` (and the
/// inner errors' codes), not the message, but they don't list the codes
/// the PIM or reports APIs return for an unlicensed tenant.
///
/// UNVERIFIED (sc-439): these come from forum posts and community write-ups,
/// not Microsoft's docs, and haven't been checked against an unlicensed
/// tenant. `AadPremiumLicenseRequired` ("The tenant needs to have Microsoft
/// Entra ID P2 or Microsoft Entra ID Governance license.") from the role
/// management and PIM APIs; `Authentication_RequestFromNonPremiumTenantOrB2CTenant`
/// ("Neither tenant is B2C or tenant doesn't have premium license") from
/// `signInActivity` and the reports needing P1 or P2; `MissingLicense` and
/// `TenantNotLicensed` seen from other Graph workloads. Hence the message
/// fallback in [`licence`]. Matched without regard to case.
const LICENCE_CODES: [&str; 4] = [
    "AadPremiumLicenseRequired",
    "Authentication_RequestFromNonPremiumTenantOrB2CTenant",
    "MissingLicense",
    "TenantNotLicensed",
];

/// Codes that say no more than the status: a licence error may come with
/// one of these and only its message to tell it apart.
const GENERIC_CODES: [&str; 6] = [
    "badrequest",
    "forbidden",
    "unknownerror",
    "accessdenied",
    "authorization_requestdenied",
    "unauthorized",
];

/// Whether a failed call is Graph refusing for want of a licence (sc-435):
/// a 400 or 403 (Graph's docs: 403 is "does not have enough permission or
/// does not have a required license") whose `error.code`, or a nested
/// inner error's, or one of its `details`' (sc-439), is one of
/// [`LICENCE_CODES`]; or, when the codes say nothing more than the status
/// ([`GENERIC_CODES`]), whose message names a licence, subscription or SKU
/// and a Premium, P1, P2 or Governance one. A permission error's message
/// ("Insufficient privileges…") names neither, so it isn't taken for one.
fn licence(failure: &Json) -> bool {
    if failure["kind"] != json!("http") || !matches!(failure["status"].as_u64(), Some(400 | 403)) {
        return false;
    }
    let error = &failure["body"]["error"];
    let mut codes = Vec::new();
    let mut messages = Vec::new();
    let tops = std::iter::once(error).chain(error["details"].as_array().into_iter().flatten());
    for top in tops.take(10) {
        let mut at = top;
        for _ in 0..5 {
            if let Some(c) = at["code"].as_str() {
                codes.push(c);
            }
            if let Some(m) = at["message"].as_str() {
                messages.push(m.to_ascii_lowercase());
            }
            at = if at["innerError"].is_object() {
                &at["innerError"]
            } else {
                &at["innererror"]
            };
            if !at.is_object() {
                break;
            }
        }
    }
    if codes
        .iter()
        .any(|c| LICENCE_CODES.iter().any(|l| l.eq_ignore_ascii_case(c)))
    {
        return true;
    }
    let generic = codes
        .iter()
        .all(|c| GENERIC_CODES.contains(&c.to_ascii_lowercase().as_str()));
    generic
        && messages.iter().any(|m| {
            ["license", "licence", "subscription", "sku"]
                .iter()
                .any(|w| m.contains(w))
                && (["premium", "governance"].iter().any(|w| m.contains(w))
                    || m.split(|c: char| !c.is_ascii_alphanumeric())
                        .any(|w| w == "p1" || w == "p2"))
        })
}

/// What [`Engine::google_people`] read.
struct GooglePeople {
    admins: Vec<Json>,
    roles: Option<Vec<Json>>,
    assignments: Vec<Json>,
    groups: HashMap<String, (Json, Vec<Json>)>,
    complete: bool,
}

fn items(v: &Json) -> Vec<Json> {
    v.as_array().cloned().unwrap_or_default()
}

/// The domain most users' addresses are in.
fn main_domain(emails: &[String]) -> Option<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for e in emails {
        if let Some((_, d)) = e.rsplit_once('@') {
            *counts.entry(d).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(d, _)| d.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_main_domain_is_the_most_common() {
        let e = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(main_domain(&[]), None);
        assert_eq!(
            main_domain(&e(&["a@b.example", "c@acme.example", "d@acme.example"])).as_deref(),
            Some("acme.example")
        );
        assert_eq!(
            main_domain(&e(&["a@z.example", "b@a.example"])).as_deref(),
            Some("a.example")
        );
    }

    /// The failure an action returns for an HTTP error: its status and the
    /// response's body.
    fn http(status: u16, body: &Json) -> Json {
        json!({ "kind": "http", "message": format!("the server responded {status}"),
                "status": status, "body": body })
    }

    #[test]
    fn graphs_licence_errors_are_told_apart() {
        // sc-435: Graph's error format (learn.microsoft.com/graph/errors):
        // `error.code`, `error.message`, `error.innerError`.
        let pim = json!({ "error": {
            "code": "AadPremiumLicenseRequired",
            "message": "The tenant needs to have Microsoft Entra ID P2 or Microsoft Entra ID Governance license.",
            "innerError": { "date": "2026-12-30T10:00:00", "request-id": "r1", "client-request-id": "r1" } } });
        assert!(licence(&http(400, &pim)));
        assert!(licence(&http(403, &pim)));
        // The reports' premium error (signInActivity, registration details).
        let premium = json!({ "error": {
            "code": "Authentication_RequestFromNonPremiumTenantOrB2CTenant",
            "message": "Neither tenant is B2C or tenant doesn't have premium license",
            "innerError": { "date": "2026-12-30T10:00:00", "request-id": "r2" } } });
        assert!(licence(&http(403, &premium)));
        // The code in an inner error, lower-case `innererror` too.
        let inner = json!({ "error": { "code": "BadRequest", "message": "Bad request.",
            "innererror": { "code": "MissingLicense" } } });
        assert!(licence(&http(400, &inner)));
        // A generic code whose message names the licence.
        let generic = json!({ "error": { "code": "UnknownError",
            "message": "The tenant needs an Azure AD Premium P2 license to use PIM." } });
        assert!(licence(&http(400, &generic)));
        // sc-439: tolerant of what hasn't been seen from a real tenant: a
        // P1 subscription named in a 403's message, a code in `details`.
        let p1 = json!({ "error": { "code": "Forbidden",
            "message": "This request requires a Microsoft Entra ID P1 subscription." } });
        assert!(licence(&http(403, &p1)));
        let sku = json!({ "error": { "code": "AccessDenied",
            "message": "Tenant does not have a SKU with Entra ID Premium." } });
        assert!(licence(&http(403, &sku)));
        let details = json!({ "error": { "code": "BadRequest", "message": "One or more errors.",
            "details": [{ "code": "TenantNotLicensed", "message": "x" }] } });
        assert!(licence(&http(400, &details)));
        // A licence named, but no premium tier (`p1` must be a word).
        let tier = json!({ "error": { "code": "Forbidden",
            "message": "The app1 license is invalid for this ap1 resource." } });
        assert!(!licence(&http(403, &tier)));

        // Not licence errors: a missing permission, a 5xx, another 4xx, a
        // specific code that isn't a licence's, a timeout.
        let denied = json!({ "error": { "code": "Authorization_RequestDenied",
            "message": "Insufficient privileges to complete the operation." } });
        assert!(!licence(&http(403, &denied)));
        let consent = json!({ "error": { "code": "PermissionScopeNotGranted",
            "message": "Authorization failed due to missing permission scope RoleEligibilitySchedule.Read.Directory." } });
        assert!(!licence(&http(403, &consent)));
        assert!(!licence(&http(503, &pim)));
        assert!(!licence(&http(404, &pim)));
        let other = json!({ "error": { "code": "Request_UnsupportedQuery",
            "message": "A P2 license filter isn't supported." } });
        assert!(!licence(&http(400, &other)));
        assert!(!licence(
            &json!({ "kind": "timeout", "message": "timed out" })
        ));
        assert!(!licence(&http(403, &json!("Forbidden"))));
        // And a licence error is a refusal, not a passing failure.
        assert!(!transient(&http(400, &pim)));
    }
}
