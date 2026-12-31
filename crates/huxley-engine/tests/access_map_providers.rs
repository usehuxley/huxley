//! The access map's identity-provider sync (sc-403, ADR-161): an Entra ID
//! tenant through the `msgraph` integration and a Google Workspace domain
//! through `googleworkspace`, both mocked on localhost. Their enterprise
//! apps and OAuth clients become `entra` and `google_workspace` nodes with
//! an edge to their tenant; a re-sync refreshes them and removes what's
//! gone, without touching what people added; only GETs are sent; and no
//! secret is kept. Privileged identities (admin roles, who holds them,
//! apps' owners) come too, and Google's tokens are read a slice of users a
//! run (sc-415). PIM-eligible roles, users' last sign-in and nested Google
//! groups since sc-422.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, Request, State};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, post};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::{oauth, store};
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

const MSGRAPH: &str = include_str!("../../../packs/msgraph/integrations/msgraph.yaml");
const GOOGLE: &str =
    include_str!("../../../packs/googleworkspace/integrations/googleworkspace.yaml");
const GOOGLE_OVERLAY: &str =
    include_str!("../../../packs/googleworkspace/integrations/googleworkspace.overlay.json");
const MSGRAPH_OVERLAY: &str =
    include_str!("../../../packs/msgraph/integrations/msgraph.overlay.json");

const TENANT: &str = "11111111-1111-1111-1111-111111111111";
const VENDOR: &str = "99999999-9999-9999-9999-999999999999";
const MICROSOFT: &str = "f8cdef31-a31e-4b4a-93e4-5f571e91255a";

/// The mock providers' data, and every request (method and path) sent.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // one switch per failure mocked
struct Mock {
    service_principals: Vec<Json>,
    grants: Vec<Json>,
    assignments: BTreeMap<String, Vec<Json>>,
    sign_ins_forbidden: bool,
    roles_forbidden: bool,
    /// Users' `signInActivity` (Entra ID P1/P2 and AuditLog.Read.All).
    user_sign_ins_forbidden: bool,
    /// PIM eligibility (roles and groups) fails with this status (sc-429),
    /// and this body (sc-435).
    eligibility_failing: Option<u16>,
    eligibility_body: Option<Json>,
    /// The sign-in and MFA registration reports (and users'
    /// `signInActivity`) refused with this 403 body: Graph's licence error
    /// for a tenant without Entra ID P1 (sc-439).
    reports_unlicensed: Option<Json>,
    /// Who is given each app's app roles (sc-435).
    assigned_to: BTreeMap<String, Vec<Json>>,
    /// Hal may activate Global Administrator too (sc-435).
    hal_eligible: bool,
    /// Google's users, a page each.
    users: Vec<String>,
    tokens: BTreeMap<String, Vec<Json>>,
    requests: Vec<(String, String)>,
}

type Shared = Arc<Mutex<Mock>>;

async fn record(State(state): State<Shared>, req: Request, next: Next) -> Response {
    state
        .lock()
        .unwrap()
        .requests
        .push((req.method().to_string(), req.uri().path().to_owned()));
    next.run(req).await
}

async fn token() -> axum::Json<Json> {
    axum::Json(json!({ "access_token": "graph-token", "expires_in": 3600 }))
}

async fn organization() -> axum::Json<Json> {
    axum::Json(json!({ "value": [{ "id": TENANT, "displayName": "Contoso",
        "verifiedDomains": [{ "name": "contoso.example", "isDefault": true }] }] }))
}

/// Two pages: Microsoft Graph first, the rest after `@odata.nextLink`.
async fn service_principals(
    State(state): State<Shared>,
    Query(q): Query<BTreeMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> axum::Json<Json> {
    let all = state.lock().unwrap().service_principals.clone();
    if q.get("page").map(String::as_str) == Some("2") {
        return axum::Json(json!({ "value": all[1..] }));
    }
    assert!(q["$select"].contains("passwordCredentials"), "{q:?}");
    let host = headers["host"].to_str().unwrap();
    axum::Json(json!({
        "value": all[..1],
        "@odata.nextLink": format!("http://{host}/v1.0/servicePrincipals?page=2"),
    }))
}

async fn assignments(State(state): State<Shared>, Path(id): Path<String>) -> axum::Json<Json> {
    let found = state
        .lock()
        .unwrap()
        .assignments
        .get(&id)
        .cloned()
        .unwrap_or_default();
    axum::Json(json!({ "value": found }))
}

async fn assigned_to(State(state): State<Shared>, Path(id): Path<String>) -> axum::Json<Json> {
    let found = state
        .lock()
        .unwrap()
        .assigned_to
        .get(&id)
        .cloned()
        .unwrap_or_default();
    axum::Json(json!({ "value": found }))
}

/// PIM eligibility failing as the mock says: its status, and its body.
fn eligibility_failure(m: &Mock) -> Option<Response> {
    use axum::response::IntoResponse;
    let status = axum::http::StatusCode::from_u16(m.eligibility_failing?).unwrap();
    Some(match &m.eligibility_body {
        Some(body) => (status, axum::Json(body.clone())).into_response(),
        None => status.into_response(),
    })
}

async fn owners(Path(id): Path<String>) -> axum::Json<Json> {
    let found = if id == "sp-script" {
        json!([{ "@odata.type": "#microsoft.graph.user", "id": "u1", "displayName": "Ada",
                 "userPrincipalName": "ada@contoso.example" }])
    } else {
        json!([])
    };
    axum::Json(json!({ "value": found }))
}

async fn grants(State(state): State<Shared>) -> axum::Json<Json> {
    axum::Json(json!({ "value": state.lock().unwrap().grants.clone() }))
}

async fn applications() -> axum::Json<Json> {
    axum::Json(
        json!({ "value": [{ "id": "app-obj", "appId": "script-app", "displayName": "Our Script",
        "passwordCredentials": [{ "keyId": "k1", "displayName": "ci", "hint": "Qx1",
            "secretText": "TOP-SECRET-VALUE", "startDateTime": "2026-01-01T00:00:00Z",
            "endDateTime": "2027-03-01T00:00:00Z" }],
        "keyCredentials": [{ "keyId": "k2", "displayName": "CN=script", "type": "AsymmetricX509Cert",
            "usage": "Verify", "key": "MIIBASE64CERT", "customKeyIdentifier": "THUMBPRINT",
            "startDateTime": "2026-01-01T00:00:00Z", "endDateTime": "2028-01-01T00:00:00Z" }] }] }),
    )
}

/// The reports refused for want of Entra ID P1, as the mock says (sc-439).
fn reports_failure(m: &Mock) -> Option<Response> {
    use axum::response::IntoResponse;
    let body = m.reports_unlicensed.clone()?;
    Some((axum::http::StatusCode::FORBIDDEN, axum::Json(body)).into_response())
}

async fn sign_ins(State(state): State<Shared>) -> Result<axum::Json<Json>, Response> {
    use axum::response::IntoResponse;
    if let Some(r) = reports_failure(&state.lock().unwrap()) {
        return Err(r);
    }
    if state.lock().unwrap().sign_ins_forbidden {
        return Err(axum::http::StatusCode::FORBIDDEN.into_response());
    }
    Ok(axum::Json(json!({ "value": [{ "appId": "script-app",
        "lastSignInActivity": { "lastSignInDateTime": "2026-12-20T08:00:00Z" } }] })))
}

/// The users, a page each (`pageToken` `p<n>`); admins for a query.
async fn google_users(
    State(state): State<Shared>,
    Query(q): Query<BTreeMap<String, String>>,
) -> Result<axum::Json<Json>, axum::http::StatusCode> {
    assert_eq!(q.get("customer").map(String::as_str), Some("my_customer"));
    match q.get("query").map(String::as_str) {
        Some("isAdmin=true") => {
            return Ok(axum::Json(
                json!({ "users": [{ "id": "100", "primaryEmail": "root@acme.example",
                "name": { "fullName": "Root" }, "isAdmin": true, "isEnrolledIn2Sv": false }] }),
            ));
        }
        Some(_) => return Ok(axum::Json(json!({ "users": [] }))),
        None => {}
    }
    let users = state.lock().unwrap().users.clone();
    let at: usize = match q.get("pageToken") {
        Some(t) => t
            .strip_prefix('p')
            .and_then(|n| n.parse().ok())
            .ok_or(axum::http::StatusCode::BAD_REQUEST)?,
        None => 1,
    };
    let Some(user) = users.get(at - 1) else {
        return Ok(axum::Json(json!({ "users": [] })));
    };
    let mut body = json!({ "users": [{ "primaryEmail": user }] });
    if at < users.len() {
        body["nextPageToken"] = json!(format!("p{}", at + 1));
    }
    Ok(axum::Json(body))
}

async fn role_definitions() -> axum::Json<Json> {
    axum::Json(json!({ "value": [
        { "id": "62e90394-69f5-4237-9190-012177145e10", "templateId": "62e90394-69f5-4237-9190-012177145e10",
          "displayName": "Global Administrator", "isBuiltIn": true },
        { "id": "helpdesk", "displayName": "Helpdesk Administrator", "isBuiltIn": true }] }))
}

async fn role_assignments(
    State(state): State<Shared>,
    Query(q): Query<BTreeMap<String, String>>,
) -> Result<axum::Json<Json>, axum::http::StatusCode> {
    if state.lock().unwrap().roles_forbidden {
        return Err(axum::http::StatusCode::FORBIDDEN);
    }
    assert_eq!(q.get("$expand").map(String::as_str), Some("principal"));
    Ok(axum::Json(json!({ "value": [
        { "roleDefinitionId": "62e90394-69f5-4237-9190-012177145e10", "directoryScopeId": "/",
          "principal": { "@odata.type": "#microsoft.graph.user", "id": "u-ga", "displayName": "Grace",
                         "userPrincipalName": "grace@contoso.example", "accountEnabled": true } },
        { "roleDefinitionId": "helpdesk", "directoryScopeId": "/",
          "principal": { "@odata.type": "#microsoft.graph.group", "id": "g1", "displayName": "Helpdesk Admins" } }] })))
}

/// PIM-eligible assignments: Pia may activate Global Administrator, and
/// Grace (who holds it) may too.
async fn role_eligibilities(
    State(state): State<Shared>,
    Query(q): Query<BTreeMap<String, String>>,
) -> Result<axum::Json<Json>, Response> {
    let hal = {
        let m = state.lock().unwrap();
        if let Some(r) = eligibility_failure(&m) {
            return Err(r);
        }
        m.hal_eligible
    };
    assert_eq!(q.get("$expand").map(String::as_str), Some("principal"));
    let mut value = json!([
        { "roleDefinitionId": "62e90394-69f5-4237-9190-012177145e10", "directoryScopeId": "/", "memberType": "Direct",
          "principal": { "@odata.type": "#microsoft.graph.user", "id": "u-pim", "displayName": "Pia",
                         "userPrincipalName": "pia@contoso.example", "accountEnabled": true } },
        { "roleDefinitionId": "62e90394-69f5-4237-9190-012177145e10", "directoryScopeId": "/", "memberType": "Direct",
          "principal": { "@odata.type": "#microsoft.graph.user", "id": "u-ga", "displayName": "Grace",
                         "userPrincipalName": "grace@contoso.example", "accountEnabled": true } }]);
    if hal {
        value.as_array_mut().unwrap().push(json!(
            { "roleDefinitionId": "62e90394-69f5-4237-9190-012177145e10", "directoryScopeId": "/", "memberType": "Direct",
              "principal": { "@odata.type": "#microsoft.graph.user", "id": "u-hd", "displayName": "Hal",
                             "userPrincipalName": "hal@contoso.example", "accountEnabled": true } }));
    }
    Ok(axum::Json(json!({ "value": value })))
}

/// PIM policies (sc-429): Global Administrator needs approval and MFA to
/// activate; the helpdesk group's membership MFA.
async fn role_policies(Query(q): Query<BTreeMap<String, String>>) -> axum::Json<Json> {
    assert_eq!(
        q.get("$expand").map(String::as_str),
        Some("policy($expand=rules)")
    );
    let rules = |approval: bool| {
        json!({ "rules": [
            { "@odata.type": "#microsoft.graph.unifiedRoleManagementPolicyApprovalRule",
              "id": "Approval_EndUser_Assignment", "setting": { "isApprovalRequired": approval } },
            { "@odata.type": "#microsoft.graph.unifiedRoleManagementPolicyEnablementRule",
              "id": "Enablement_EndUser_Assignment", "enabledRules": ["MultiFactorAuthentication"] },
            { "@odata.type": "#microsoft.graph.unifiedRoleManagementPolicyExpirationRule",
              "id": "Expiration_EndUser_Assignment", "maximumDuration": "PT8H" }] })
    };
    let value = match q.get("$filter").map(String::as_str) {
        Some("scopeId eq '/' and scopeType eq 'DirectoryRole'") => json!([
            { "roleDefinitionId": "62e90394-69f5-4237-9190-012177145e10", "policy": rules(true) }]),
        Some("scopeId eq 'g1' and scopeType eq 'Group'") => json!([
            { "roleDefinitionId": "member", "policy": rules(false) },
            { "roleDefinitionId": "owner", "policy": rules(true) }]),
        Some("scopeId eq 'g-app' and scopeType eq 'Group'") => json!([]),
        other => panic!("policies for {other:?}"),
    };
    axum::Json(json!({ "value": value }))
}

/// PIM for Groups (sc-429): Pat may activate membership of the helpdesk
/// group.
async fn group_eligibilities(
    State(state): State<Shared>,
    Query(q): Query<BTreeMap<String, String>>,
) -> Result<axum::Json<Json>, Response> {
    if let Some(r) = eligibility_failure(&state.lock().unwrap()) {
        return Err(r);
    }
    // sc-435: Ben may activate membership of the group given an app role.
    if q.get("$filter").map(String::as_str) == Some("groupId eq 'g-app'") {
        return Ok(axum::Json(json!({ "value": [
            { "groupId": "g-app", "accessId": "member", "principalId": "u-ben", "memberType": "Direct",
              "principal": { "@odata.type": "#microsoft.graph.user", "id": "u-ben", "displayName": "Ben",
                             "userPrincipalName": "ben@contoso.example", "accountEnabled": true } }] })));
    }
    assert_eq!(
        q.get("$filter").map(String::as_str),
        Some("groupId eq 'g1'")
    );
    Ok(axum::Json(json!({ "value": [
        { "groupId": "g1", "accessId": "member", "principalId": "u-pat", "memberType": "Direct",
          "principal": { "@odata.type": "#microsoft.graph.user", "id": "u-pat", "displayName": "Pat",
                         "userPrincipalName": "pat@contoso.example", "accountEnabled": true } }] })))
}

/// A user's last sign-in.
async fn graph_user(
    State(state): State<Shared>,
    Path(id): Path<String>,
    Query(q): Query<BTreeMap<String, String>>,
) -> Result<axum::Json<Json>, Response> {
    use axum::response::IntoResponse;
    if let Some(r) = reports_failure(&state.lock().unwrap()) {
        return Err(r);
    }
    if state.lock().unwrap().user_sign_ins_forbidden {
        return Err(axum::http::StatusCode::FORBIDDEN.into_response());
    }
    assert_eq!(
        q.get("$select").map(String::as_str),
        Some("id,signInActivity")
    );
    let activity = if id == "u-pim" {
        json!({ "lastSignInDateTime": "2026-12-01T09:00:00Z",
                "lastNonInteractiveSignInDateTime": "2026-12-26T09:00:00Z",
                "lastSuccessfulSignInDateTime": "2026-12-26T09:00:00Z" })
    } else {
        json!({ "lastSignInDateTime": null })
    };
    Ok(axum::Json(json!({ "id": id, "signInActivity": activity })))
}

/// Google groups: g-a holds a role and has g-b in it, which has g-a back.
async fn google_group(Path(key): Path<String>) -> axum::Json<Json> {
    let name = if key == "g-a" { "Help Desk" } else { "Tier 2" };
    axum::Json(json!({ "id": key, "email": format!("{key}@acme.example"), "name": name }))
}

async fn google_group_members(Path(key): Path<String>) -> axum::Json<Json> {
    let members = match key.as_str() {
        "g-a" => json!([{ "id": "200", "email": "gina@acme.example", "type": "USER" },
                        { "id": "g-b", "email": "g-b@acme.example", "type": "GROUP" }]),
        "g-b" => json!([{ "id": "201", "email": "ben@acme.example", "type": "USER" },
                        { "id": "g-a", "email": "g-a@acme.example", "type": "GROUP" }]),
        other => panic!("group {other}"),
    };
    axum::Json(json!({ "members": members }))
}

async fn group_members(Path(id): Path<String>) -> axum::Json<Json> {
    if id == "g-app" {
        return axum::Json(
            json!({ "value": [{ "@odata.type": "#microsoft.graph.user", "id": "u-amy",
            "displayName": "Amy", "userPrincipalName": "amy@contoso.example", "accountEnabled": true }] }),
        );
    }
    assert_eq!(id, "g1");
    axum::Json(
        json!({ "value": [{ "@odata.type": "#microsoft.graph.user", "id": "u-hd",
        "displayName": "Hal", "userPrincipalName": "hal@contoso.example", "accountEnabled": true }] }),
    )
}

async fn registration(State(state): State<Shared>) -> Result<axum::Json<Json>, Response> {
    if let Some(r) = reports_failure(&state.lock().unwrap()) {
        return Err(r);
    }
    Ok(axum::Json(
        json!({ "value": [{ "id": "u-hd", "isMfaRegistered": false }] }),
    ))
}

async fn google_roles() -> axum::Json<Json> {
    axum::Json(
        json!({ "items": [{ "roleId": "10", "roleName": "_SEED_ADMIN_ROLE", "isSuperAdminRole": true },
                          { "roleId": "11", "roleName": "Help Desk Admin",
                            "rolePrivileges": [{ "privilegeName": "USERS_UPDATE" }] }] }),
    )
}

async fn google_role_assignments() -> axum::Json<Json> {
    axum::Json(
        json!({ "items": [{ "roleId": "10", "assignedTo": "100", "assigneeType": "user",
        "scopeType": "CUSTOMER" },
        { "roleId": "11", "assignedTo": "g-a", "assigneeType": "group", "scopeType": "CUSTOMER" }] }),
    )
}

async fn google_tokens(State(state): State<Shared>, Path(user): Path<String>) -> axum::Json<Json> {
    let found = state
        .lock()
        .unwrap()
        .tokens
        .get(&user)
        .cloned()
        .unwrap_or_default();
    axum::Json(json!({ "items": found }))
}

async fn google_activities(
    Path((user, app)): Path<(String, String)>,
    Query(q): Query<BTreeMap<String, String>>,
) -> axum::Json<Json> {
    assert_eq!(user, "all");
    let items = match (app.as_str(), q.get("eventName").map(String::as_str)) {
        ("admin", Some("AUTHORIZE_API_CLIENT_ACCESS")) => {
            json!([{ "id": { "time": "2026-11-01T00:00:00Z" },
            "events": [{ "name": "AUTHORIZE_API_CLIENT_ACCESS", "parameters": [
                { "name": "API_CLIENT_NAME", "value": "1029384756" },
                { "name": "API_SCOPES", "multiValue": ["https://www.googleapis.com/auth/admin.directory.user"] }] }] }])
        }
        ("token", Some("activity")) => json!([{ "id": { "time": "2026-12-27T10:00:00Z" },
            "events": [{ "name": "activity", "parameters": [
                { "name": "client_id", "value": "zoom.apps" }, { "name": "api_name", "value": "calendar" }] }] }]),
        _ => json!([]),
    };
    axum::Json(json!({ "items": items }))
}

async fn mock(state: Shared) -> u16 {
    let app = axum::Router::new()
        .route("/token", post(token))
        .route("/v1.0/organization", get(organization))
        .route("/v1.0/servicePrincipals", get(service_principals))
        .route(
            "/v1.0/servicePrincipals/{id}/appRoleAssignments",
            get(assignments),
        )
        .route("/v1.0/servicePrincipals/{id}/owners", get(owners))
        .route(
            "/v1.0/servicePrincipals/{id}/appRoleAssignedTo",
            get(assigned_to),
        )
        .route("/v1.0/oauth2PermissionGrants", get(grants))
        .route("/v1.0/applications", get(applications))
        .route(
            "/beta/reports/servicePrincipalSignInActivities",
            get(sign_ins),
        )
        .route("/admin/directory/v1/users", get(google_users))
        .route(
            "/v1.0/roleManagement/directory/roleDefinitions",
            get(role_definitions),
        )
        .route(
            "/v1.0/roleManagement/directory/roleAssignments",
            get(role_assignments),
        )
        .route("/v1.0/groups/{id}/members", get(group_members))
        .route(
            "/v1.0/roleManagement/directory/roleEligibilityScheduleInstances",
            get(role_eligibilities),
        )
        .route(
            "/v1.0/policies/roleManagementPolicyAssignments",
            get(role_policies),
        )
        .route(
            "/v1.0/identityGovernance/privilegedAccess/group/eligibilityScheduleInstances",
            get(group_eligibilities),
        )
        .route("/v1.0/users/{id}", get(graph_user))
        .route("/admin/directory/v1/groups/{key}", get(google_group))
        .route(
            "/admin/directory/v1/groups/{key}/members",
            get(google_group_members),
        )
        .route(
            "/v1.0/reports/authenticationMethods/userRegistrationDetails",
            get(registration),
        )
        .route(
            "/admin/directory/v1/customer/{customer}/roles",
            get(google_roles),
        )
        .route(
            "/admin/directory/v1/customer/{customer}/roleassignments",
            get(google_role_assignments),
        )
        .route(
            "/admin/directory/v1/users/{user}/tokens",
            get(google_tokens),
        )
        .route(
            "/admin/reports/v1/activity/users/{user}/applications/{app}",
            get(google_activities),
        )
        .layer(middleware::from_fn_with_state(state.clone(), record))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    port
}

fn sp(id: &str, app_id: &str, name: &str, owner: &str) -> Json {
    json!({ "id": id, "appId": app_id, "displayName": name, "appOwnerOrganizationId": owner,
            "servicePrincipalType": "Application", "accountEnabled": true, "appRoles": [] })
}

fn seed(m: &mut Mock) {
    let mut graph = sp(
        "sp-graph",
        "00000003-0000-0000-c000-000000000000",
        "Microsoft Graph",
        MICROSOFT,
    );
    graph["appRoles"] = json!([{ "id": "r-users", "value": "User.Read.All" },
                               { "id": "r-dir", "value": "Directory.ReadWrite.All" }]);
    m.service_principals = vec![
        graph,
        sp("sp-teams", "teams-app", "Teams", MICROSOFT),
        sp("sp-script", "script-app", "Our Script", TENANT),
        sp("sp-backup", "backup-app", "Acme Backup", VENDOR),
        sp("sp-old", "old-app", "Old Tool", VENDOR),
        sp("sp-trial", "trial-app", "Trial App", VENDOR),
    ];
    m.grants = vec![
        json!({ "clientId": "sp-backup", "consentType": "AllPrincipals", "resourceId": "sp-graph",
                "scope": "Mail.Read Files.Read.All" }),
        json!({ "clientId": "sp-old", "consentType": "Principal", "principalId": "u2",
                "resourceId": "sp-graph", "scope": "User.Read" }),
    ];
    m.assignments.insert(
        "sp-script".into(),
        vec![json!({ "appRoleId": "r-users", "resourceId": "sp-graph" })],
    );
    m.users = vec!["ada@acme.example".into(), "bob@acme.example".into()];
    m.tokens.insert(
        "ada@acme.example".into(),
        vec![json!({ "clientId": "zoom.apps", "displayText": "Zoom",
                     "scopes": ["https://www.googleapis.com/auth/calendar"] })],
    );
    m.tokens.insert(
        "bob@acme.example".into(),
        vec![
            json!({ "clientId": "zoom.apps", "displayText": "Zoom",
                    "scopes": ["https://www.googleapis.com/auth/calendar.readonly"] }),
            json!({ "clientId": "notes.apps", "displayText": "Notes App",
                    "scopes": ["https://www.googleapis.com/auth/drive"] }),
        ],
    );
}

/// The two integrations at `root`, pointed at the mock, and a connection to
/// each (Google's signed in).
async fn connect(pools: &TestPools, crypto: &Crypto, root: Uuid, port: u16) -> (Uuid, Uuid) {
    let ctx = RequestContext::system(Via::System);
    let base = format!("http://localhost:{port}");
    let graph = MSGRAPH
        .replace("https://graph.microsoft.com/v1.0", &format!("{base}/v1.0"))
        .replace(
            "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token",
            &format!("{base}/token"),
        );
    let google = GOOGLE
        .replace("https://admin.googleapis.com", &base)
        .replace(
            "https://oauth2.googleapis.com/token",
            &format!("{base}/token"),
        );
    let mut ids = Vec::new();
    for (key, spec, overlay, scheme, name) in [
        ("msgraph", graph, MSGRAPH_OVERLAY, "app", "Contoso Graph"),
        (
            "googleworkspace",
            google,
            GOOGLE_OVERLAY,
            "admin",
            "Acme Google",
        ),
    ] {
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        let integration = store::create(&mut tx, &ctx, root, Some(key), &spec)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        // The overlay's pagination, as the pack installs it.
        sqlx::query("UPDATE integrations SET overlay = $2 WHERE id = $1")
            .bind(integration.summary.id)
            .bind(serde_json::from_str::<Json>(overlay).unwrap())
            .execute(&pools.owner)
            .await
            .unwrap();
        let mut settings = Map::new();
        settings.insert("client_id".into(), json!("huxley"));
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        let c = connections::create(
            &mut tx,
            crypto,
            &ctx,
            root,
            integration.summary.id,
            &ConnectionInput {
                name: name.into(),
                key: Some(key.into()),
                auth_scheme: Some(scheme.into()),
                settings,
                secrets: [("client_secret".to_owned(), "s3cret".to_owned())].into(),
                ..ConnectionInput::default()
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        ids.push(c.id);
    }
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    oauth::store_tokens(
        &mut tx,
        crypto,
        ids[1],
        root,
        oauth::Tokens {
            access_token: "google-token".into(),
            refresh_token: Some("refresh".into()),
        },
        Some(3600),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (ids[0], ids[1])
}

#[derive(Debug, sqlx::FromRow)]
struct Row {
    id: Uuid,
    name: String,
    kind: String,
    privilege: Option<String>,
    mfa: Option<String>,
    source: String,
    external_id: Option<String>,
    status: String,
    granted_scopes: Vec<String>,
    admin_consent: bool,
    credential_expires_on: Option<time::Date>,
    last_used_at: Option<time::OffsetDateTime>,
    notes: Option<String>,
    provider_details: Option<Json>,
}

async fn nodes(pools: &TestPools, org: Uuid) -> BTreeMap<String, Row> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, name, kind, privilege, mfa, source, external_id, status, granted_scopes, admin_consent, credential_expires_on, \
                last_used_at, notes, provider_details FROM grc_access_nodes WHERE org_id = $1",
    )
    .bind(org)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    rows.into_iter().map(|r| (r.name.clone(), r)).collect()
}

async fn edge(pools: &TestPools, from: Uuid, to: Uuid, kind: &str) -> Option<Option<String>> {
    sqlx::query_scalar(
        "SELECT privilege FROM grc_access_edges WHERE from_node = $1 AND to_node = $2 AND kind = $3",
    )
    .bind(from)
    .bind(to)
    .bind(kind)
    .fetch_optional(&pools.owner)
    .await
    .unwrap()
}

async fn edge_scopes(pools: &TestPools, from: Uuid) -> Option<(String, Vec<String>, bool)> {
    sqlx::query_as(
        "SELECT coalesce(privilege, ''), scopes, imported FROM grc_access_edges WHERE from_node = $1 AND kind = 'has_scope_on'",
    )
    .bind(from)
    .fetch_optional(&pools.owner)
    .await
    .unwrap()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // two syncs, checked in full
async fn identity_providers_sync_into_the_access_map() {
    let Some(db) = isolated("access_map_providers").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let state: Shared = Arc::default();
    seed(&mut state.lock().unwrap());
    let port = mock(state.clone()).await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (graph, google) = connect(&pools, &crypto, root, port).await;
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto, &config);
    let ctx = RequestContext::system(Via::System);

    // A node added by hand.
    let manual = Uuid::now_v7();
    sqlx::query("INSERT INTO grc_access_nodes (id, org_id, kind, name, notes) VALUES ($1, $2, 'identity', 'Global admin', 'by hand')")
        .bind(manual)
        .bind(root)
        .execute(&pools.owner)
        .await
        .unwrap();

    let first = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    assert_eq!(first.len(), 2, "{first:?}");
    let (g, w) = (&first[0], &first[1]);
    assert_eq!(
        (g.provider.as_str(), g.synced),
        ("google_workspace", true),
        "{g:?}"
    );
    assert_eq!((w.provider.as_str(), w.synced), ("entra", true), "{w:?}");
    assert_eq!(w.connection_id, graph);
    assert_eq!(g.connection_id, google);
    // Graph (granted nothing) and Teams are Microsoft's own: left out.
    assert_eq!(w.apps, 4, "{w:?}");
    // Grace, Hal, Pia (eligible), Pat (eligible for the group), Ada (an
    // owner), the group and two roles.
    assert_eq!(w.identities, 8, "{w:?}");
    assert_eq!(w.nodes_added, 13); // and the tenant
    assert_eq!(w.warnings, Vec::<String>::new());
    assert_eq!(g.apps, 3, "{g:?}"); // Zoom, Notes App, the delegation client

    let n = nodes(&pools, root).await;
    let tenant = &n["Contoso (Entra ID)"];
    assert_eq!(tenant.external_id.as_deref(), Some("tenant"));
    assert_eq!(tenant.source, "entra");
    assert_eq!(
        tenant.provider_details.as_ref().unwrap()["domain"],
        "contoso.example"
    );
    let script = &n["Our Script"];
    assert_eq!(script.external_id.as_deref(), Some("sp:sp-script"));
    assert_eq!(script.granted_scopes, ["User.Read.All"]);
    assert!(script.admin_consent);
    assert_eq!(
        script.credential_expires_on,
        Some(time::macros::date!(2027 - 03 - 01))
    );
    assert_eq!(
        script.last_used_at,
        Some(time::macros::datetime!(2026-12-20 08:00 UTC))
    );
    let details = script.provider_details.as_ref().unwrap();
    assert_eq!(details["owners"][0]["principal"], "ada@contoso.example");
    assert_eq!(details["credentials"].as_array().unwrap().len(), 2);
    let backup = &n["Acme Backup"];
    assert_eq!(backup.granted_scopes, ["Files.Read.All", "Mail.Read"]);
    assert_eq!(
        edge_scopes(&pools, backup.id).await,
        Some((
            "read".into(),
            vec!["Files.Read.All".into(), "Mail.Read".into()],
            true
        ))
    );
    let zoom = &n["Zoom"];
    assert_eq!(zoom.source, "google_workspace");
    assert_eq!(zoom.granted_scopes.len(), 2);
    assert_eq!(zoom.provider_details.as_ref().unwrap()["users"], 2);
    assert_eq!(
        zoom.last_used_at,
        Some(time::macros::datetime!(2026-12-27 10:00 UTC))
    );
    assert_eq!(
        edge_scopes(&pools, zoom.id).await.map(|e| e.0),
        Some("write".into())
    );
    assert!(
        n.contains_key("1029384756 (domain-wide delegation)"),
        "{:?}",
        n.keys()
    );
    assert!(n.contains_key("acme.example (Google Workspace)"));

    // Identities (sc-415): who holds the roles, and owners.
    let grace = &n["Grace"];
    assert_eq!(
        (grace.kind.as_str(), grace.privilege.as_deref()),
        ("identity", Some("owner"))
    );
    assert_eq!(grace.external_id.as_deref(), Some("user:u-ga"));
    let ga = &n["Global Administrator"];
    assert_eq!(ga.kind, "role");
    assert_eq!(
        edge(&pools, grace.id, ga.id, "can_act_as").await,
        Some(None)
    );
    assert_eq!(
        edge(&pools, ga.id, tenant.id, "has_scope_on").await,
        Some(Some("owner".into()))
    );
    let hal = &n["Hal"];
    assert_eq!(hal.privilege.as_deref(), Some("admin"));
    assert_eq!(hal.mfa.as_deref(), Some("not_enforced"));
    assert_eq!(n["Helpdesk Admins"].kind, "group");
    assert!(
        edge(&pools, hal.id, n["Helpdesk Admins"].id, "can_act_as")
            .await
            .is_some()
    );
    // An app's owner can act as it.
    assert!(
        edge(&pools, n["Ada"].id, script.id, "can_act_as")
            .await
            .is_some()
    );
    // PIM-eligible (sc-422): an edge marked eligible; Grace's stays active.
    let eligible = |from: Uuid, to: Uuid| {
        let pools = pools.clone();
        async move {
            sqlx::query_scalar::<_, bool>(
                "SELECT eligible FROM grc_access_edges WHERE from_node = $1 AND to_node = $2 AND kind = 'can_act_as'",
            )
            .bind(from)
            .bind(to)
            .fetch_optional(&pools.owner)
            .await
            .unwrap()
        }
    };
    let pia = &n["Pia"];
    assert_eq!(pia.privilege.as_deref(), Some("owner"));
    assert_eq!(eligible(pia.id, ga.id).await, Some(true));
    assert_eq!(eligible(grace.id, ga.id).await, Some(false));
    assert_eq!(
        pia.provider_details.as_ref().unwrap()["eligibleRoles"],
        json!(["Global Administrator"])
    );
    // Users' last sign-in (sc-422).
    assert_eq!(
        pia.last_used_at,
        Some(time::macros::datetime!(2026-12-26 09:00 UTC))
    );
    assert_eq!(grace.last_used_at, None);
    // Nested Google groups (sc-422): both groups, their edges both ways
    // (the cycle), and the role reaching the inner group's member.
    let (outer, inner) = (&n["Help Desk"], &n["Tier 2"]);
    assert_eq!(
        (outer.kind.as_str(), inner.kind.as_str()),
        ("group", "group")
    );
    assert!(
        edge(&pools, inner.id, outer.id, "can_act_as")
            .await
            .is_some()
    );
    assert!(
        edge(&pools, outer.id, inner.id, "can_act_as")
            .await
            .is_some()
    );
    let ben = n
        .values()
        .find(|r| r.external_id.as_deref() == Some("user:201"))
        .unwrap();
    assert_eq!(ben.privilege.as_deref(), Some("admin"));
    assert!(edge(&pools, ben.id, inner.id, "can_act_as").await.is_some());
    assert!(g.warnings.is_empty(), "{g:?}");
    let super_admin = &n["Root"];
    assert_eq!(super_admin.source, "google_workspace");
    assert_eq!(super_admin.privilege.as_deref(), Some("owner"));
    assert_eq!(super_admin.mfa.as_deref(), Some("not_enforced"));
    assert_eq!(n["_SEED_ADMIN_ROLE"].kind, "role");

    // Never a secret: not the value, its hint, the certificate or its thumbprint.
    let all: Vec<Json> =
        sqlx::query_scalar("SELECT to_jsonb(n) FROM grc_access_nodes n WHERE org_id = $1")
            .bind(root)
            .fetch_all(&pools.owner)
            .await
            .unwrap();
    let text = serde_json::to_string(&all).unwrap();
    for secret in ["TOP-SECRET-VALUE", "Qx1", "MIIBASE64CERT", "THUMBPRINT"] {
        assert!(!text.contains(secret), "{secret} was kept");
    }
    // Only reads went to the providers.
    {
        let m = state.lock().unwrap();
        let calls: Vec<&(String, String)> =
            m.requests.iter().filter(|(_, p)| p != "/token").collect();
        assert!(calls.iter().all(|(method, _)| method == "GET"), "{calls:?}");
        assert!(
            calls
                .iter()
                .any(|(_, p)| p == "/beta/reports/servicePrincipalSignInActivities")
        );
    }

    // Huxley's own import leaves the providers' nodes and edges alone.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_grc::access::import::run(&mut tx, &ctx, root)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let after_import = nodes(&pools, root).await;
    assert_eq!(after_import["Our Script"].status, "active");
    assert!(edge_scopes(&pools, after_import["Zoom"].id).await.is_some());

    // People's own: notes on an imported node, and a hand-made edge to Old Tool.
    let old = n["Old Tool"].id;
    sqlx::query("UPDATE grc_access_nodes SET notes = 'reviewed' WHERE id = $1")
        .bind(script.id)
        .execute(&pools.owner)
        .await
        .unwrap();
    sqlx::query("INSERT INTO grc_access_edges (id, org_id, from_node, to_node, kind) VALUES ($1, $2, $3, $4, 'can_act_as')")
        .bind(Uuid::now_v7())
        .bind(root)
        .bind(manual)
        .bind(old)
        .execute(&pools.owner)
        .await
        .unwrap();

    // The tenant changes: Old Tool and Trial App are gone, the backup app
    // can write mail now, Notes App's token was revoked, sign-ins can't be
    // read.
    {
        let mut m = state.lock().unwrap();
        m.service_principals
            .retain(|s| s["id"] != "sp-old" && s["id"] != "sp-trial");
        m.grants.retain(|g| g["clientId"] != "sp-old");
        m.grants[0]["scope"] = json!("Mail.ReadWrite");
        m.sign_ins_forbidden = true;
        m.roles_forbidden = true;
        m.user_sign_ins_forbidden = true;
        m.tokens.get_mut("bob@acme.example").unwrap().pop();
    }
    let second = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let (g, w) = (&second[0], &second[1]);
    assert_eq!(
        (w.nodes_added, w.nodes_removed, w.nodes_disabled),
        (0, 1, 1),
        "{w:?}"
    );
    // Apps' and users' sign-ins, and roles, couldn't be read.
    assert_eq!(w.warnings.len(), 3, "{w:?}");
    assert_eq!((g.nodes_removed, g.nodes_disabled), (1, 0), "{g:?}");

    let n = nodes(&pools, root).await;
    assert!(!n.contains_key("Trial App"));
    assert!(!n.contains_key("Notes App"));
    // Kept, disabled: a person's edge points at it.
    assert_eq!(n["Old Tool"].status, "disabled");
    assert_eq!(edge_scopes(&pools, old).await, None);
    let manual_edges: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM grc_access_edges WHERE from_node = $1 AND NOT imported",
    )
    .bind(manual)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(manual_edges, 1);
    assert_eq!(n["Global admin"].notes.as_deref(), Some("by hand"));
    assert_eq!(n["Our Script"].notes.as_deref(), Some("reviewed"));
    // Last use kept while sign-ins can't be read.
    assert_eq!(
        n["Our Script"].last_used_at,
        Some(time::macros::datetime!(2026-12-20 08:00 UTC))
    );
    assert_eq!(
        edge_scopes(&pools, n["Acme Backup"].id).await,
        Some(("write".into(), vec!["Mail.ReadWrite".into()], true))
    );
    // Delegation is kept: the audit log only keeps six months.
    assert!(n.contains_key("1029384756 (domain-wide delegation)"));
    // Roles unread: identities kept as they were, with their edges.
    assert_eq!(n["Grace"].privilege.as_deref(), Some("owner"));
    assert_eq!(
        n["Pia"].last_used_at,
        Some(time::macros::datetime!(2026-12-26 09:00 UTC)),
        "last sign-in kept"
    );
    assert_eq!(n["Hal"].status, "active");
    assert!(
        edge(
            &pools,
            n["Grace"].id,
            n["Global Administrator"].id,
            "can_act_as"
        )
        .await
        .is_some()
    );

    // A connection gone takes its nodes with it.
    sqlx::query("DELETE FROM connections WHERE id = $1")
        .bind(google)
        .execute(&pools.owner)
        .await
        .unwrap();
    let third = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    assert_eq!(third.len(), 1);
    let left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM grc_access_nodes WHERE org_id = $1 AND source = 'google_workspace'",
    )
    .bind(root)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(left, 0);

    // PIM eligibility failing for now (sc-429): the eligible edges from
    // the last good sync are kept, marked stale; refused, they go.
    let pim = |pools: TestPools| async move {
        let rows: Vec<(String, String, bool, Option<Json>)> = sqlx::query_as(
            "SELECT f.name, t.name, e.stale, e.activation FROM grc_access_edges e \
               JOIN grc_access_nodes f ON f.id = e.from_node JOIN grc_access_nodes t ON t.id = e.to_node \
              WHERE e.eligible ORDER BY f.name",
        )
        .fetch_all(&pools.owner)
        .await
        .unwrap();
        rows
    };
    // sc-435: a group given an app role on Acme Backup, with a member and
    // an eligible member; and Hal (in the helpdesk group) eligible for
    // Global Administrator.
    {
        let mut m = state.lock().unwrap();
        m.roles_forbidden = false;
        m.hal_eligible = true;
        m.service_principals[3]["appRoles"] = json!([{ "id": "r-admin", "value": "Admin",
            "allowedMemberTypes": ["User"], "isEnabled": true }]);
        m.assigned_to.insert(
            "sp-backup".into(),
            vec![
                json!({ "principalType": "Group", "principalId": "g-app",
                         "principalDisplayName": "Backup Operators", "appRoleId": "r-admin",
                         "resourceId": "sp-backup" }),
                // Given app roles directly (sc-439): Una an admin one, Vic
                // only default access.
                json!({ "principalType": "User", "principalId": "u-una",
                         "principalDisplayName": "Una", "appRoleId": "r-admin",
                         "resourceId": "sp-backup" }),
                json!({ "principalType": "User", "principalId": "u-vic",
                         "principalDisplayName": "Vic",
                         "appRoleId": "00000000-0000-0000-0000-000000000000",
                         "resourceId": "sp-backup" }),
            ],
        );
    }
    let good = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    assert!(
        good[0].warnings.iter().all(|w| !w.contains("PIM")),
        "{good:?}"
    );
    let rows = pim(pools.clone()).await;
    let names: Vec<(&str, &str, bool)> = rows
        .iter()
        .map(|(f, t, s, _)| (f.as_str(), t.as_str(), *s))
        .collect();
    assert_eq!(
        names,
        [
            ("Ben", "Backup Operators", false),
            ("Hal", "Global Administrator", false),
            ("Pat", "Helpdesk Admins", false),
            ("Pia", "Global Administrator", false)
        ]
    );
    // What activating them needs.
    assert_eq!(rows[3].3.as_ref().unwrap()["approval"], json!(true));
    assert_eq!(rows[2].3.as_ref().unwrap()["approval"], json!(false));
    assert_eq!(rows[2].3.as_ref().unwrap()["mfa"], json!(true));
    assert_eq!(rows[2].3.as_ref().unwrap()["maxDuration"], json!("PT8H"));
    let n = nodes(&pools, root).await;
    assert_eq!(n["Pat"].privilege.as_deref(), Some("admin"));
    // The group given an app role (sc-435): its edge to the app, its
    // member.
    assert_eq!(n["Backup Operators"].kind, "group");
    assert_eq!(
        edge_scopes(&pools, n["Backup Operators"].id).await,
        Some(("admin".into(), vec!["Admin".to_owned()], true))
    );
    assert!(
        edge(&pools, n["Amy"].id, n["Backup Operators"].id, "can_act_as")
            .await
            .is_some()
    );
    // The user given the admin app role directly (sc-439); not the one
    // given default access.
    assert_eq!(n["Una"].kind, "identity");
    assert_eq!(
        edge_scopes(&pools, n["Una"].id).await,
        Some(("admin".into(), vec!["Admin".to_owned()], true))
    );
    assert_eq!(
        n["Una"].provider_details.as_ref().unwrap()["appRoles"],
        json!(["Acme Backup: Admin"])
    );
    assert!(!n.contains_key("Vic"));
    assert_eq!(
        n["Hal"].provider_details.as_ref().unwrap()["eligibleRoles"],
        json!(["Global Administrator"])
    );

    state.lock().unwrap().eligibility_failing = Some(503);
    let failing = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    assert!(
        failing[0]
            .warnings
            .iter()
            .any(|w| w.contains("from the last sync are kept, marked stale")),
        "{failing:?}"
    );
    assert_eq!(failing[0].nodes_removed, 0, "{failing:?}");
    let flags: Vec<bool> = pim(pools.clone()).await.iter().map(|r| r.2).collect();
    assert_eq!(flags, [true, true, true, true]);
    let n = nodes(&pools, root).await;
    // Hal, reported (he's in the helpdesk group), keeps his stale
    // eligible role in his details, named apart (sc-435); so does Ben.
    let hal = n["Hal"].provider_details.as_ref().unwrap();
    assert_eq!(hal["eligibleRoles"], json!(["Global Administrator"]));
    assert_eq!(hal["staleEligibleRoles"], json!(["Global Administrator"]));
    let ben = n["Ben"].provider_details.as_ref().unwrap();
    assert_eq!(ben["eligibleGroups"], json!(["Backup Operators (member)"]));
    assert_eq!(
        n["Pia"].privilege.as_deref(),
        Some("owner"),
        "kept as it was"
    );
    assert!(
        edge(
            &pools,
            n["Global Administrator"].id,
            n["Contoso (Entra ID)"].id,
            "has_scope_on"
        )
        .await
        .is_some()
    );

    // Read again: no longer stale.
    state.lock().unwrap().eligibility_failing = None;
    engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let flags: Vec<bool> = pim(pools.clone()).await.iter().map(|r| r.2).collect();
    assert_eq!(flags, [false, false, false, false]);
    let n = nodes(&pools, root).await;
    let hal = n["Hal"].provider_details.as_ref().unwrap();
    assert!(hal.get("staleEligibleRoles").is_none(), "{hal}");

    // Refused (no licence or permission): only active assignments.
    state.lock().unwrap().eligibility_failing = Some(403);
    let refused = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    assert!(
        refused[0]
            .warnings
            .iter()
            .any(|w| w.contains("RoleEligibilitySchedule.Read.Directory")),
        "{refused:?}"
    );
    assert!(
        refused[0]
            .warnings
            .iter()
            .any(|w| w.contains("PrivilegedEligibilitySchedule.Read.AzureADGroup")),
        "{refused:?}"
    );
    assert_eq!(pim(pools.clone()).await.len(), 0);
    let n = nodes(&pools, root).await;
    assert!(!n.contains_key("Pia") && !n.contains_key("Pat"));
    assert_eq!(refused[0].licence_needed, None);

    // No licence for PIM (sc-435): Graph's error, as Graph sends it. PIM
    // for Groups isn't tried, and the summary says which licence.
    {
        let mut m = state.lock().unwrap();
        m.eligibility_failing = Some(400);
        m.eligibility_body = Some(json!({ "error": {
            "code": "AadPremiumLicenseRequired",
            "message": "The tenant needs to have Microsoft Entra ID P2 or Microsoft Entra ID Governance license.",
            "innerError": { "date": "2026-12-30T10:00:00", "request-id": "r1", "client-request-id": "r1" } } }));
        m.requests.clear();
    }
    let unlicensed = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let needed = unlicensed[0].licence_needed.as_deref().unwrap();
    assert!(needed.contains("Microsoft Entra ID P2 or Microsoft Entra ID Governance"));
    assert!(
        !unlicensed[0]
            .warnings
            .iter()
            .any(|w| w.contains("RoleEligibilitySchedule.Read.Directory")),
        "{unlicensed:?}"
    );
    assert!(
        !state
            .lock()
            .unwrap()
            .requests
            .iter()
            .any(|(_, p)| p.contains("privilegedAccess")),
        "PIM for Groups isn't tried"
    );
    let n = nodes(&pools, root).await;
    assert_eq!(
        n["Contoso (Entra ID)"].provider_details.as_ref().unwrap()["licenceNeeded"],
        needed
    );

    // No Entra ID P1 either (sc-439): the reports' licence error, as
    // Graph sends it. The sign-in and MFA warnings say which licence, and
    // users' sign-ins aren't tried.
    {
        let mut m = state.lock().unwrap();
        m.reports_unlicensed = Some(json!({ "error": {
            "code": "Authentication_RequestFromNonPremiumTenantOrB2CTenant",
            "message": "Neither tenant is B2C or tenant doesn't have premium license",
            "innerError": { "date": "2026-12-31T10:00:00", "request-id": "r2", "client-request-id": "r2" } } }));
        m.requests.clear();
    }
    let no_p1 = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let needed = no_p1[0].licence_needed.as_deref().unwrap();
    assert!(
        needed.starts_with("Sign-in activity and MFA registration couldn't be read: the tenant needs Microsoft Entra ID P1 or P2. "),
        "{needed}"
    );
    assert!(needed.contains("Microsoft Entra ID P2 or Microsoft Entra ID Governance"));
    for w in [
        "Apps' sign-in activity",
        "MFA registration",
        "Users' last sign-in",
    ] {
        assert!(
            no_p1[0]
                .warnings
                .iter()
                .any(|x| x.starts_with(w) && x.contains("Microsoft Entra ID P1 or P2")),
            "{w}: {no_p1:?}"
        );
    }
    let requests = state.lock().unwrap().requests.clone();
    assert!(
        requests
            .iter()
            .any(|(_, p)| p == "/beta/reports/servicePrincipalSignInActivities")
    );
    assert!(
        !requests
            .iter()
            .any(|(_, p)| p.starts_with("/v1.0/users/") || p.contains("userRegistrationDetails")),
        "reads needing the same licence aren't tried: {requests:?}"
    );
    let n = nodes(&pools, root).await;
    assert_eq!(
        n["Contoso (Entra ID)"].provider_details.as_ref().unwrap()["licenceNeeded"],
        needed
    );
}

#[tokio::test]
async fn a_provider_that_cant_be_read_changes_nothing() {
    let Some(db) = isolated("access_map_providers_fail").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let state: Shared = Arc::default();
    seed(&mut state.lock().unwrap());
    let port = mock(state.clone()).await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (_, google) = connect(&pools, &crypto, root, port).await;
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto, &config);
    let ctx = RequestContext::system(Via::System);
    engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let before = nodes(&pools, root).await.len();
    // Google's sign-in is lost.
    sqlx::query("UPDATE connections SET status = 'needs_auth', tokens_sealed = NULL WHERE id = $1")
        .bind(google)
        .execute(&pools.owner)
        .await
        .unwrap();
    let again = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let g = again.iter().find(|s| s.connection_id == google).unwrap();
    assert!(!g.synced);
    assert_eq!(g.warnings.len(), 1, "{g:?}");
    assert_eq!(nodes(&pools, root).await.len(), before);
}

/// A big domain: a run reads two pages of users (500 each in production, a
/// user each here) and the next goes on from there; apps come from every
/// user's tokens as last read; users gone are dropped when a pass ends.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn google_tokens_resume_where_the_last_run_stopped() {
    let Some(db) = isolated("access_map_providers_cursor").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let state: Shared = Arc::default();
    {
        let mut m = state.lock().unwrap();
        seed(&mut m);
        m.users.push("carol@acme.example".into());
        m.tokens.insert(
            "carol@acme.example".into(),
            vec![
                json!({ "clientId": "carol.apps", "displayText": "Carol's App",
                         "scopes": ["https://www.googleapis.com/auth/drive.readonly"] }),
            ],
        );
    }
    let port = mock(state.clone()).await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (_, google) = connect(&pools, &crypto, root, port).await;
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto, &config);
    let ctx = RequestContext::system(Via::System);
    let cursor = async || -> Option<String> {
        sqlx::query_scalar(
            "SELECT user_cursor FROM grc_access_provider_cursors WHERE connection_id = $1",
        )
        .bind(google)
        .fetch_one(&pools.owner)
        .await
        .unwrap()
    };
    let google_apps = async || -> Vec<String> {
        let mut v: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM grc_access_nodes WHERE org_id = $1 AND source = 'google_workspace' AND kind = 'app'",
        )
        .bind(root)
        .fetch_all(&pools.owner)
        .await
        .unwrap();
        v.sort();
        v
    };

    // Run 1: Ada and Bob; Carol's turn is next.
    let first = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let g = first.iter().find(|s| s.connection_id == google).unwrap();
    assert!(g.synced, "{g:?}");
    assert!(
        g.warnings
            .iter()
            .any(|w| w.contains("going on where the last stopped")),
        "{g:?}"
    );
    assert_eq!(cursor().await.as_deref(), Some("p3"));
    assert_eq!(
        google_apps().await,
        ["1029384756 (domain-wide delegation)", "Notes App", "Zoom"]
    );

    // Run 2: Carol; Ada's and Bob's apps stay, as last read.
    let tokens_read = |m: &Mock| {
        m.requests
            .iter()
            .filter(|(_, p)| p.ends_with("/tokens"))
            .count()
    };
    let before = tokens_read(&state.lock().unwrap());
    engine.access_map_provider_sync(&ctx, root).await.unwrap();
    assert_eq!(
        tokens_read(&state.lock().unwrap()) - before,
        1,
        "only Carol's"
    );
    assert_eq!(cursor().await, None, "the pass is over");
    assert_eq!(
        google_apps().await,
        [
            "1029384756 (domain-wide delegation)",
            "Carol's App",
            "Notes App",
            "Zoom"
        ]
    );

    // Bob leaves; the next pass (Ada, Carol) ends without him, and his
    // Notes App goes.
    state
        .lock()
        .unwrap()
        .users
        .retain(|u| u != "bob@acme.example");
    engine.access_map_provider_sync(&ctx, root).await.unwrap();
    assert_eq!(cursor().await, None);
    assert_eq!(
        google_apps().await,
        ["1029384756 (domain-wide delegation)", "Carol's App", "Zoom"]
    );
    let zoom_users: Json = sqlx::query_scalar(
        "SELECT provider_details -> 'users' FROM grc_access_nodes WHERE org_id = $1 AND name = 'Zoom'",
    )
    .bind(root)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(zoom_users, json!(1));

    // A place Google no longer takes: start over.
    sqlx::query(
        "UPDATE grc_access_provider_cursors SET user_cursor = 'stale' WHERE connection_id = $1",
    )
    .bind(google)
    .execute(&pools.owner)
    .await
    .unwrap();
    let again = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let g = again.iter().find(|s| s.connection_id == google).unwrap();
    assert!(g.synced, "{g:?}");
    assert!(g.warnings.iter().any(|w| w.contains("expired")), "{g:?}");
    assert_eq!(cursor().await, None);
}

/// A domain-wide delegation client older than the audit log, added by
/// hand: the sync keeps it until the log shows it removed.
#[tokio::test]
async fn delegation_added_by_hand_is_kept_by_the_sync() {
    let Some(db) = isolated("access_map_providers_dwd").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let state: Shared = Arc::default();
    seed(&mut state.lock().unwrap());
    let port = mock(state.clone()).await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (graph, google) = connect(&pools, &crypto, root, port).await;
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto, &config);
    let ctx = RequestContext::system(Via::System);
    engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let tenant = |connection: Uuid| {
        let pools = pools.clone();
        async move {
            sqlx::query_scalar::<_, Uuid>(
                "SELECT id FROM grc_access_nodes WHERE source_ref = $1 AND external_id = 'tenant'",
            )
            .bind(connection)
            .fetch_one(&pools.owner)
            .await
            .unwrap()
        }
    };
    let input = huxley_grc::access::idp::DelegationClientInput {
        client_id: "5556667778".into(),
        name: Some("Old Backup".into()),
        scopes: vec!["https://mail.google.com/".into(), " ".into()],
    };
    // Only to a Google Workspace tenant.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let entra_tenant = tenant(graph).await;
    assert!(
        huxley_grc::access::idp::add_delegation_client(&mut tx, &ctx, entra_tenant, &input)
            .await
            .is_err()
    );
    drop(tx);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let node =
        huxley_grc::access::idp::add_delegation_client(&mut tx, &ctx, tenant(google).await, &input)
            .await
            .unwrap()
            .id;
    tx.commit().await.unwrap();
    let found = nodes(&pools, root).await;
    let old = &found["Old Backup (domain-wide delegation)"];
    assert_eq!(old.id, node);
    assert_eq!(old.external_id.as_deref(), Some("dwd:5556667778"));
    // Every user's mail: more than one user's grant of it.
    assert_eq!(old.privilege.as_deref(), Some("admin"));
    assert_eq!(old.granted_scopes, ["https://mail.google.com/"]);
    assert_eq!(old.provider_details.as_ref().unwrap()["addedByHand"], true);

    engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let found = nodes(&pools, root).await;
    assert!(found.contains_key("Old Backup (domain-wide delegation)"));
    assert!(
        edge_scopes(&pools, node).await.is_some(),
        "its edge is kept too"
    );
}
