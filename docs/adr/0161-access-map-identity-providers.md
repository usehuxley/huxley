# ADR-161: The access map reads identity providers: Entra ID enterprise apps and Google Workspace OAuth grants

- **Status:** Accepted (implementer's design)
- **Date:** 2026-12-29 (sc-403)
- **Extends:** ADR-160 (the access map), ADR-118 (integrations are registry packs), ADR-128 (pagination)

## Context

ADR-160 left "pulling effective scopes and sign-in activity from identity providers' APIs" for later: the map's apps, their granted scopes and their last use were entered by hand, and no integration in Huxley read those APIs. sc-403 asks for Entra ID service principals and enterprise apps with their app-role assignments, OAuth 2.0 permission grants, owners, credentials (secret and certificate expiry) and sign-in activity, and Google Workspace's OAuth tokens per user and domain-wide delegation clients, imported as nodes and edges (`app has_scope_on tenant`), with read-only permissions. The decisions of sc-397 stay: nightly plus a manual sync, `grc:read` reads, no portal view.

## Decision

### Through the organization's own connections

The sync reads each connection the organization **owns** (not ones shared from above: a client's tenant is the client's) to the `msgraph` integration (Entra ID) or the `googleworkspace` integration (Google Workspace). It calls the integrations' actions like any workflow does, so the connection's credentials, token refresh, egress rules and rate limit apply, and every call is a GET.

- `huxley/msgraph` 1.7.0 adds `getOrganization`, `listServicePrincipals`, `listServicePrincipalAppRoleAssignments`, `listServicePrincipalOwners`, `listOauth2PermissionGrants`, `listApplications` and `listServicePrincipalSignInActivities`. The last is only in Graph's beta API; its path is `/../beta/reports/servicePrincipalSignInActivities`, which the URL parser resolves against the v1.0 server to `https://graph.microsoft.com/beta/…`, the same host.
- `huxley/googleworkspace` 1.0.0 is a new pack: `listUsers`, `listUserTokens` and `listActivities` (the Reports API), OAuth authorization code with a super admin signing in (`access_type=offline&prompt=consent` in the authorization URL, so Google sends a refresh token). Its scopes are `admin.directory.user.readonly`, `admin.directory.user.security` (Google has no read-only scope for `tokens.list`) and `admin.reports.audit.readonly`.

Entra needs `Application.Read.All`, `Directory.Read.All` and `AuditLog.Read.All` (application permissions); docs/compliance.md lists them.

### Where it runs

`Engine::access_map_provider_sync` (`huxley_engine::access_sync`) fetches; `huxley_grc::access::idp` turns the responses into a `Directory` (`entra::directory`, `google::directory`: pure, unit-tested) and keeps it (`apply`). **Import From Huxley** (`POST /api/v1/grc/access-map/import`) and `core.grc.access_map_sync` run it after Huxley's own import, and the import's summary lists each connection's result (`providers`). No new endpoint, permission or schedule.

### What becomes a node

- One **tenant** node per connection (`external_id` `tenant`), critical when added.
- **Entra:** a node per service principal (`sp:<object id>`), except Microsoft's first-party apps (owned by Microsoft's tenants) that hold no grants: they're in every tenant and would bury the rest. Assignments and owners are read per app (one call each, 8 at a time, at most 500 apps), skipping Microsoft's own. Scopes: application permissions (app roles, resolved to their values through the resource's `appRoles`) and delegated ones (grants' `scope`), Graph's named bare, other APIs' prefixed with the API's name. Auth: app-only with application permissions, delegated with only delegated ones, else SAML or OIDC from the single sign-on mode, a managed identity as a service account, else unknown. Admin consent: an `AllPrincipals` grant or any application permission. Tenancy: single-client when the tenant owns the app, else multi-tenant with storage `vendor`. Status: disabled when `accountEnabled` is false (the provider's fact, like an agent's). Last use: `lastSignInActivity`.
- **Google:** a node per OAuth client users hold tokens for (`client:<client id>`; the first 1,000 users), scopes unioned, and per domain-wide delegation client (`dwd:<client id>`, auth `service_account`, admin consent), replayed from the admin audit log's `AUTHORIZE_API_CLIENT_ACCESS` and `REMOVE_API_CLIENT_ACCESS`, as Google has no API listing them. Last use and the APIs called, from the token audit log's latest events (up to 3,000).
- Each app gets `app has_scope_on tenant` with its scopes and the privilege `privilege_from_scopes` gives. That function now knows Google's scopes: read-only, metadata and user-info ones read, `admin.*` and `apps.*` administer, `cloud-platform` and `admin.directory.rolemanagement` own, the rest (Gmail, Drive, Calendar…) write. Since sc-415 it ranks Microsoft's read-only permissions as read (a reporting app holding `Directory.Read.All` scored as an owner before), and only permissions that can change who holds what as owner (see ADR-160 § Seeding); a name another API's permission is prefixed with, and a permission's resource name (`AdministrativeUnit`, `DeviceManagementApps`), no longer count.
- Neither API says which granted scopes were used, so used scopes are left to people.

### Telling imported from hand-entered, and re-syncs

- New sources `entra` and `google_workspace`; `source_ref` is the connection, and a new `external_id` the provider's record. The unique index on imported nodes now includes `external_id`. Imported edges carry the connection in a new `grc_access_edges.source_ref` (NULL for Huxley's own import), so each sync, and Huxley's import, only touches its own.
- A re-sync refreshes what the provider says (name, auth, scopes and the privilege they give, admin consent, tenancy, credential expiry and lifetime, last use, status, `provider_details`) and keeps what people set, as ADR-160's import does. A changed imported edge is left alone, as before.
- What's no longer reported is **deleted**, with its imported edges, unlike Huxley's import, which disables: the story asks for removal, and provider records come and go far more than connections. The exception keeps hand-entered data: a node with a hand-made edge, or a risk raised from it, is disabled instead (`disabled_by_import`), its imported edges removed.
- A connection that can't be read changes nothing (its summary says why). So that partial data can't remove or downgrade apps, any failure in listing apps, grants, per-app assignments and owners, users or their tokens fails the whole read. Optional parts degrade instead, with a warning: sign-in activity (needs P1/P2: last use kept), app registrations' credentials, Google's audit logs (delegation clients and last use kept).
- Domain-wide delegation clients not in the log are kept until the log shows them removed: the log keeps six months.
- Nodes of connections that are gone (deleted, or moved) are removed the same way on the next sync.

### Only metadata about credentials

`provider_details` (jsonb) holds what's shown on a node's page and not scored: app and object IDs, publisher, owners (name, UPN), permissions, consent, sign-ins, credentials. A credential is copied field by field: kind, display name, where it is (app registration or enterprise app), usage, start and expiry dates. Never `secretText` (Graph returns it only on creation anyway), `hint` (the secret's first characters), `key` or `customKeyIdentifier`. A test checks none of them reach the database.

## Consequences

- Entra apps' and Google clients' grants, consent, credentials' expiry and last use are kept up to date nightly without anyone typing them, and score as ADR-160 says (unused for 90 days, expired credentials, long lifetimes, admin consent).
- Big tenants cost calls: two per non-Microsoft service principal and one per Google user, eight at a time. The caps (500 detailed apps, 1,000 users, 1,000 apps per connection) are warnings when hit.
- Identities aren't imported (users, admins, groups, role assignments), nor delegated grants' per-user detail beyond a count; those stay by hand. Google clients older than the audit log's six months need adding by hand.
- The Graph beta endpoint may change; a failure only loses last use. Checked again for sc-415 (2026-12-29): Graph v1.0 still has no `servicePrincipalSignInActivities` (its documentation is beta only), so the pack keeps the beta path.
- The new pack and the msgraph bump need publishing from huxley-packs (`.huxley-rev`).
