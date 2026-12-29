//! The access map's identity-provider sync (sc-403, ADR-161): reads each
//! of an organization's `msgraph` (Entra ID) and `googleworkspace`
//! connections with read-only (GET) actions, and keeps what they report as
//! the map's `entra` and `google_workspace` nodes and edges
//! ([`huxley_grc::access::idp`]). Run by Import From Huxley and by
//! `core.grc.access_map_sync`, after Huxley's own import.

use std::collections::HashMap;

use futures_util::future::BoxFuture;
use futures_util::stream::{self, StreamExt};
use huxley_core::RequestContext;
use huxley_db::{OrgScope, begin_scoped};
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
/// Google users whose tokens are read (two pages of 500).
const USER_PAGES: u64 = 2;

const SP_FIELDS: &str = "id,appId,displayName,appOwnerOrganizationId,servicePrincipalType,accountEnabled,\
    appRoles,publisherName,verifiedPublisher,preferredSingleSignOnMode,passwordCredentials,keyCredentials";
const APP_FIELDS: &str = "id,appId,displayName,passwordCredentials,keyCredentials";

/// One connection's read: what it says, or why it couldn't be read.
type Fetched = Result<Directory, String>;
/// A Google user's email and OAuth tokens.
type Tokens = Result<(String, Vec<Json>), String>;
/// A service principal's ID, app role assignments and owners.
type Detail = Result<(String, Vec<Json>, Vec<Json>), String>;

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
                (Provider::Entra, self.read_entra(org, key, name).await)
            } else {
                (
                    Provider::GoogleWorkspace,
                    self.read_google(org, key, name).await,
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
    /// (`{items, truncated}`). The failure's message otherwise.
    async fn idp_call(
        &self,
        c: &Conn<'_>,
        action: &str,
        inputs: Json,
        pages: Option<u64>,
    ) -> Result<Json, String> {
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
            Ok(Err(failure)) => Err(format!(
                "{action}: {}",
                failure["message"].as_str().unwrap_or("the call failed")
            )),
            Err(e) => Err(format!("{action}: {e}")),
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
    ) -> Result<Vec<Json>, String> {
        let body = self.idp_call(c, action, inputs, Some(max_pages)).await?;
        if body["truncated"] == json!(true) {
            warnings.push(format!(
                "{action}: only the first {max_pages} pages were read."
            ));
        }
        Ok(items(&body["items"]))
    }

    async fn read_entra(&self, org: Uuid, key: &str, name: &str) -> Fetched {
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
        let sign_ins = self
            .idp_list(
                &c,
                "listServicePrincipalSignInActivities",
                json!({}),
                100,
                &mut warnings,
            )
            .await
            .ok();
        let r = entra::Responses {
            organization: organization.as_ref(),
            service_principals: &sps,
            applications: &applications,
            grants: &grants,
            assignments,
            owners,
            sign_ins: sign_ins.as_deref(),
        };
        let mut dir = entra::directory(&r, name, OffsetDateTime::now_utc().date());
        dir.warnings.extend(warnings);
        Ok(dir)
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
                    json!({ "servicePrincipal": id, "$select": "id,displayName,userPrincipalName" }),
                    2,
                    &mut w,
                )
                .await?;
            Ok((id.to_owned(), assigned, owners))
        })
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

    async fn read_google(&self, org: Uuid, key: &str, name: &str) -> Fetched {
        let c = Conn {
            integration: GOOGLE_INTEGRATION,
            key,
            org,
        };
        let mut warnings = Vec::new();
        let users = self
            .idp_list(
                &c,
                "listUsers",
                json!({ "customer": "my_customer", "maxResults": 500,
                        "fields": "users(primaryEmail,suspended),nextPageToken" }),
                USER_PAGES,
                &mut warnings,
            )
            .await?;
        let emails: Vec<String> = users
            .iter()
            .filter_map(|u| u["primaryEmail"].as_str().map(str::to_owned))
            .collect();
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
        let domain = main_domain(&emails);
        let r = google::Responses {
            domain: domain.as_deref(),
            tokens,
            delegation: delegation_read.then_some(delegation.as_slice()),
            token_activity: activity.as_deref(),
            warnings,
        };
        Ok(google::directory(&r, name))
    }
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
}
