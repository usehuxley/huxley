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

## Amendment (sc-415): identities, resumed token reads, older delegation clients

**Privileged identities.** The sync now adds the people and roles behind the apps, so that escalation paths run through them. The new node kinds are `role` and `group` (users are `identity` nodes). `external_id` takes the forms `user:<id>`, `group:<id>` and `role:<id>`. Edges:

- `user can_act_as role` and `group can_act_as role`, for each active role assignment over the whole tenant (Entra's `directoryScopeId` `/`, Google's `scopeType` `CUSTOMER`);
- `user can_act_as group`, for each member of a group holding a role;
- `role has_scope_on tenant`, at the role's privilege;
- Entra apps holding a role: `app can_act_as role`;
- an app's owners: `owner can_act_as app`, since an owner can add a credential and sign in as the app.

Assignments over part of the tenant (an administrative unit or organizational unit) are listed on the identity's page without an edge: drawing one would make the holder look tenant-wide. PIM-eligible assignments aren't read (since sc-422 they are: see below).

Privilege is assigned as follows:

- **Owner**: Global Administrator, Privileged Role Administrator, Privileged Authentication Administrator, Partner Tier2 Support and Google's super admin.
- **Read**: roles named "Reader", and Google roles whose privileges only retrieve.
- **Admin**: other administrators, and Directory Synchronization Accounts.
- **Write**: anything else.

A user's or group's privilege is the highest of its roles. A role holder is therefore no escalation source, but an app owner who holds no role is one.

The reads:

- **Entra**: `listRoleDefinitions`, `listRoleAssignments` (`$expand=principal`, one list), `listGroupMembers` for up to 50 groups, and `listUserRegistrationDetails` for MFA. Only a user who hasn't registered is marked `not_enforced`, because registration doesn't mean MFA is enforced. These need no new permission: `Directory.Read.All` covers roles.
- **Google**: `listUsers` with `isAdmin=true` and `isDelegatedAdmin=true`, `listRoles`, `listRoleAssignments`, and `getGroup` plus `listGroupMembers` for up to 50 groups. 2-step verification enrollment gives MFA, and `lastLoginTime` gives last use. These need two new read-only scopes, `admin.directory.rolemanagement.readonly` and `admin.directory.group.readonly`. Existing connections must sign in again. Until they do, super admins still come from `isAdmin`.

The same rules as the apps apply:

- Caps of 500 users and 50 groups keep the most privileged, with a warning.
- Nodes no longer reported are deleted, or disabled when something hand-made points at them.
- Only metadata is kept.
- Identities are an optional part. When the roles, or a group's members, can't be read, every identity node not reported is kept with its edges, and users' and groups' privilege isn't lowered (it isn't treated as a fact). A missing permission then never empties the map.

The packs are `huxley/msgraph` 1.8.0 and `huxley/googleworkspace` 1.1.0, both still to be published.

**Google tokens across runs.** Reading `tokens.list` costs one call per user, so a run reads two pages of `users.list` (1,000 users, ordered by email). The rest is stored:

- `grc_access_provider_cursors` holds the page token the next run starts from, and when the current pass over every user began.
- `grc_access_provider_tokens` holds each user's clients, scopes and flags as last read (metadata only; Google never returns token values).

The map's OAuth clients are built from all stored rows, not from this run's slice. When a pass ends (no next page), rows read before it began belong to users who are gone, and are deleted. A page token Google rejects restarts from the first user, with a warning. Small domains read everyone every run, as before.

**Older delegation clients.** Clients older than the six-month audit log are added by hand: **Add a Delegation Client** on a Google Workspace tenant node calls `POST /api/v1/grc/access-nodes/{id}/delegation-clients` (`risk:manage`). It creates the same `dwd:<client id>` node, owned by the connection, that the sync would make from the log (marked `addedByHand`). The sync's existing rule then keeps it until the log shows it removed, and refreshes it if the log shows it authorized again.

A one-time CSV import was the other option, and it is not simpler:

- Google has no export to feed it.
- It needs a file format, parsing and error reporting.
- It ends up creating the same nodes.

Manual entry fits the sync model with no new state.

**Delegation's reach.** A domain-wide delegation client acts for every user, so its privilege is one level above what its scopes give one user: write becomes admin, and admin becomes owner.

**Graph sign-in activity** stays on beta: v1.0 still has no `servicePrincipalSignInActivities` (checked 2026-12-29).

## Amendment (sc-422): eligible roles, users' last sign-in, nested Google groups

**PIM-eligible roles.** Entra's `listRoleEligibilityScheduleInstances` (`$expand=principal`) is read next to the active assignments. Each eligible assignment over the whole tenant becomes the same `can_act_as` edge to the role, marked by a new edge column, `eligible` (migration `20270301000680`). A separate edge kind was considered and rejected: an eligible role reaches the same thing by the same means once activated, and every analysis that walks `can_act_as` should keep doing so. The rules:

- When a principal is both active and eligible for a role, the edge is active.
- An eligible role counts in the holder's privilege, in the blast radius and in escalation paths, because activation is the holder's to do (approval and MFA on activation aren't read). The edge's score factor says "once activated (eligible)". The identity's details list `eligibleRoles` apart from `roles`.
- A user who reaches a role only through an eligible edge somewhere on the way holds it eligibly.
- The graph draws eligible edges dashed, and edge lists add "(eligible)".
- Eligible assignments over an administrative unit are listed with the scoped roles, marked eligible.
- The read needs `RoleEligibilitySchedule.Read.Directory`, the least-privileged read-only permission (or `RoleManagement.Read.Directory`), and Entra ID P2 or ID Governance. When Graph refuses, the sync warns and maps active assignments only. That doesn't make the identities incomplete: a tenant without P2 has no eligibility to keep, so earlier eligible edges go.
- Imported edges keep `eligible` up to date; an edge added by hand is never eligible.

**Users' last sign-in.** After the directory is built, each Entra user on the map is read with `getUser` (`$select=id,signInActivity`), eight at a time. The first call decides: when it fails (no `AuditLog.Read.All`, or no Entra ID P1 or P2), the rest aren't tried, the sync warns, and users' last use stays as it was. Last use is the last successful sign-in, interactive or not, else the later of the last interactive and non-interactive ones. The three are kept in the details (`userSignIns`). Google's last login (`lastLoginTime`) already gave last use. The user's page shows it as **Last sign-in** for both providers.

**Nested Google groups.** `members.list` returns direct members, with `type` `GROUP` for groups. The sync now reads the groups inside a group holding a role, a level at a time: up to 5 levels deep and 100 nested groups, each group once. A cycle doesn't loop. Each nested group becomes a `group` node with `group can_act_as group`, so the map shows the nesting. Roles reach through any depth when users' and groups' privilege is worked out. Past the limits the sync warns and treats the identities as incomplete, so nothing it didn't reach is removed. The group cap on the map goes from 50 to 150. Members aren't read with `includeDerivedMembership`, because that flattens the nesting away. Entra's role-assignable groups can't contain groups, so Entra needs no such read.

The msgraph pack gains `listRoleEligibilityScheduleInstances` and notes `signInActivity` on `getUser`. Both fold into the still-unpublished 1.8.0. The googleworkspace pack is unchanged (`admin.directory.group.readonly` already covers nested members).

## Amendment (sc-429): activation requirements, PIM for Groups, stale eligibility

**Activation requirements.** sc-422 scored an eligible role as held, since approval and MFA on activation weren't read. Now each eligible role's PIM policy is read with `listRoleManagementPolicyAssignments` (`$filter=scopeId eq '/' and scopeType eq 'DirectoryRole'`, `$expand=policy($expand=rules)`), once per sync and only when someone is eligible. The end-user assignment rules give the requirement: `Approval_EndUser_Assignment` (approval), `Enablement_EndUser_Assignment` (MFA, justification, ticketing), `AuthenticationContext_EndUser_Assignment` (a Conditional Access authentication context) and `Expiration_EndUser_Assignment` (the longest activation). It's kept on the edge in a new column, `activation` (jsonb; migration `20270301000710`). The rules:

- An eligible `can_act_as` edge that needs approval scores the new weight `edge_eligible_approval` (15) instead of `edge_control` (30). One that needs MFA or an authentication context, but no approval, scores `edge_eligible_mfa` (22). One that needs neither, or whose policy wasn't read, scores `edge_control` as before. Both weights can be tuned like the others.
- Along a compromise path, activating adds effort: 2 for approval, 1 for MFA, on top of the step's usual cost.
- A node's own privilege doesn't change: what the role gives once activated is still what's at stake. Only the edge, and so the paths through it, are scored lower.
- The edge label says *eligible (needs approval)* or *eligible (needs MFA)*. The node's edge list gives the whole requirement and the longest activation.
- The read needs `RoleManagementPolicy.Read.Directory`, the least-privileged read-only permission. When Graph refuses, the sync warns and eligible roles score as held.

**PIM for Groups.** For each group holding a role (active or eligible; at most 50, as for members), `listGroupEligibilityScheduleInstances` (`/identityGovernance/privilegedAccess/group/eligibilityScheduleInstances?$filter=groupId eq '{id}'&$expand=principal`) gives its eligible members and owners. Graph requires the `groupId` filter, so there's no tenant-wide read. Groups that hold no role aren't read, since eligibility for them gives no admin privilege. Each eligible user gets an eligible `user can_act_as group` edge, for owners too, since an owner can add themselves as a member. The group's policies (`scopeId eq '{id}' and scopeType eq 'Group'`, `roleDefinitionId` `member` or `owner`) give the requirement, as for roles. A user who is an active member keeps the active edge. The user's details list `eligibleGroups` (for example *Helpdesk Admins (member)*), and the roles reached through the group are eligible roles. The reads need `PrivilegedEligibilitySchedule.Read.AzureADGroup` and `RoleManagementPolicy.Read.AzureADGroup`. When Graph refuses them, the sync warns and maps active members only.

**Stale eligibility.** Before sc-429, a failed eligibility read dropped the eligible edges until the next good run. Now failures are sorted. A timeout, a network error, a rate limit or a 5xx is transient. A 4xx (403, or Graph's licence errors) is a refusal.

- A refusal behaves as before: a tenant without P2, or without the permission, has no eligibility to keep, so the earlier eligible edges go.
- After a transient failure, the eligible edges that this connection's earlier syncs made to the roles (all of them, when the role read failed) or to the group (when that group's read failed) are kept. They're marked with a new column, `stale`. A node at either end that wasn't reported this time is kept as it was, with its imported edges (a role's edge to the tenant, for example). Users' and groups' privilege isn't lowered in that sync. The sync warns. The graph draws stale edges faded and the edge list adds *stale*. Writing the edge again (the next good read) clears it.

The msgraph pack gains `listRoleManagementPolicyAssignments` and `listGroupEligibilityScheduleInstances`, and lists the three new permissions in its description, as 1.9.0 (1.8.0 is published).

## Amendment (sc-435): groups given app roles, stale details, licence errors

**Groups given app roles.** sc-429 read PIM for Groups only for groups holding a role. A group given an app role on an enterprise app matters to the map too: its members can sign in to the app with that role. The sync now reads `listServicePrincipalAppRoleAssignedTo` (`/servicePrincipals/{id}/appRoleAssignedTo`, `Application.Read.All`) for the apps it details whose `appRoleAssignmentRequired` is true or that have an enabled app role with `allowedMemberTypes` `User` (one call each, within the 500-app cap). Each group assigned gets a `group has_scope_on app` edge: its scopes are the roles' values (the all-zero role is *Default access*), its privilege the best they give (`privilege_from_scopes`, so *Admin* is admin and *Default access* read). The group's details list `appRoles`. The 50 groups with the most privileged roles have their members and PIM for Groups eligibility read like a role group's; past 50 the sync warns. A failed read warns and counts as incomplete identities, so nothing unread is removed. Users assigned directly aren't mapped (there can be thousands; see sc-439 below). Microsoft doesn't support groups as owners of applications or service principals ("groups can't be assigned as owners", learn.microsoft.com, *Overview of enterprise application ownership*), so there are no group-owned apps to read.

**Stale details.** After a transient eligibility failure, sc-429 kept the stale edges but rebuilt a reported user's `eligibleRoles` and `eligibleGroups` without them. Now, before building the directory, the sync reads the stale edges this connection made earlier (`idp::stale_links`: from and to `external_id`, the target's kind, name, privilege and details, the holder's old details, the activation) and puts them back in the census as eligible links marked stale. Roles are worked out over them as over any link. A role reached only through a stale link is listed in `eligibleRoles` and also in `staleEligibleRoles`; a kept group membership goes in `eligibleGroups` (with its old *(member)* or *(owner)* entry) and `staleEligibleGroups`. The node page marks those *(stale)*. A role node only they reach comes back as it was, with its edge to the tenant. Edges are written with `stale` set, so they don't flip to fresh. A holder not reported this time is still kept as it was by `keep_stale`.

**Licence errors.** Graph's error format puts a machine-readable `error.code` (and nested `innerError` codes) in the body, and Microsoft says to code against those, not the message (learn.microsoft.com/graph/errors). Microsoft doesn't list the codes the PIM APIs return for an unlicensed tenant. The codes seen from Graph are `AadPremiumLicenseRequired` ("The tenant needs to have Microsoft Entra ID P2 or Microsoft Entra ID Governance license.") and, from the premium reports, `Authentication_RequestFromNonPremiumTenantOrB2CTenant`. A 400 or 403 whose code, or an inner code, is one of these (or `MissingLicense`, `TenantNotLicensed`), case aside, is a licence error. When the codes say no more than the status (`BadRequest`, `Forbidden`, `UnknownError`, `AccessDenied`, `Authorization_RequestDenied`), a message naming a Premium, P2 or Governance licence counts too. A licence error on the role eligibility read sets the directory's `licence_needed`, which the provider summary carries (`licenceNeeded`) to the import's message and the tenant node's details. PIM for Groups isn't tried then, since it needs the same licence. A licence error on one group's read is warned about apart from a missing permission. The tests build these bodies in Graph's documented error format. Microsoft doesn't document them for these endpoints, so they come from Graph's responses reported elsewhere, and a real unlicensed tenant's responses are still to be checked against them.

**Weights.** `edge_eligible_approval` (15) and `edge_eligible_mfa` (22) stay first guesses. docs/compliance.md now says they're to be tuned in **Scoring** once there's real data.

The msgraph pack gains `listServicePrincipalAppRoleAssignedTo`, and `$select`s `appRoleAssignmentRequired` on service principals. Both fold into the still-unpublished 1.9.0.

## Amendment (sc-439): users given admin app roles, P1 licence errors

**Users assigned directly.** The `appRoleAssignedTo` reads already return users assigned to an app directly. They're now mapped, but only for a privileged app role: one whose privilege is Admin or Owner, which the blast-radius paths count as taking control (ADR-160's `Gained::Control`), as an Entra role named for administering is Admin. An app role's privilege is `privilege_from_scopes` of its value, raised to Admin when its value or display name contains *admin*, *owner* or *superuser* (app roles are free text: `Owner` or `GlobalAdmin` say nothing to the permission parser). This also applies to groups' app roles. Each such user gets a `user has_scope_on app` edge for each app where they hold one, with all their roles on that app as scopes, and `appRoles` in their details. *Default access* (Read) and ordinary roles aren't mapped. No extra Graph calls are made. At most 200 users (`MAX_APP_USERS`) per connection, the most privileged first, then by name, with a warning past that. They count towards the 500-user cap. Their node's privilege is still only from admin roles, as a group given app roles is. The edge carries the app privilege.

**`MAX_APP_GROUPS` stays 50.** Each of these groups costs two or three calls (members, PIM for Groups, its policies), on top of up to 50 role groups. Together they stay under the 150-group node cap. Raising it would mostly spend calls and node slots on groups whose roles are ordinary, as the most privileged are read first.

**P1 licence errors.** The sign-in report (`servicePrincipalSignInActivities`), MFA registration (`userRegistrationDetails`) and users' `signInActivity` need Entra ID P1 or P2. Their failures are now classified like PIM's. On a licence error the warnings say *the tenant needs Microsoft Entra ID P1 or P2*, and `licence_needed` gets *Sign-in activity and MFA registration couldn't be read: the tenant needs Microsoft Entra ID P1 or P2* (joined with the P2 one when both apply). Once a licence error is seen, the registration and per-user sign-in reads aren't tried. The classifier now also reads codes in `error.details` (Graph's docs define it) and, for generic codes only, a message naming a licence, subscription or SKU with Premium, P1, P2 or Governance (`p1`/`p2` as whole words). Graph's docs say a 403 means "does not have enough permission or does not have a required license", so the status can't tell the two apart. The four codes are still unverified against an unlicensed tenant, and the code says so.
