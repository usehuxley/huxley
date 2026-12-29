# ADR-160: The access map: SaaS connections and endpoint agents as a graph, scored and searched for blast radius and privilege escalation

- **Status:** Accepted (implementer's design)
- **Date:** 2026-12-28 (sc-390)
- **Extends:** ADR-096 (the grc module), ADR-101 (risk register), ADR-106 (vendor risk), ADR-027 (per-organization connections), ADR-117 / ADR-123 (Huxley Agent)

## Context

sc-390 asks the compliance module to map the SaaS API connections an organization depends on (identity provider OAuth grants, enterprise apps, API keys, service accounts) and its endpoint agents, record what each can do (auth mechanism, effective scope, tenancy boundary, credential storage and so on), score their risk, and simulate compromise: out-degree ("hub") analysis and privilege-escalation paths.

The risk register (ADR-101) scores *risks*, statements about what could go wrong. It doesn't know how things connect, so it can't say that a leaked API key for the PSA reaches every client's tenant through a shared partner connection. Vendor risk (ADR-106) knows the vendor and its documents, not the access it holds. What's missing is a model of **who can act as, or reach, what**, and analysis on top of it.

Huxley already holds much of that data:

- **Connections** (`connections`, ADR-027): an integration, an auth scheme whose kind (API key, basic, bearer, OAuth client credentials, OAuth authorization code, OpenID Connect, token exchange) and OAuth scopes are in the integration's current definition, `shared` (usable by every organization below), the tenant a signed-in connection works in, and when a workflow last used it. Its secrets are sealed in Huxley.
- **Agent devices** (`agent_devices`, ADR-123): the client, the hostname, the reported local *ceiling* (`inventory`, `scripts`, `scripts+adhoc`), whether the identity key is TPM-bound (`tpm_ek_hash`), the CMDB asset, status and last seen. A Huxley server compromise can't make an agent run code: dispatch needs scripts approved by a quorum of hardware-key approvers (docs/agent-threat-model.md). A local admin on the device owns the agent.
- **Vendors** in the vendor-risk register (`grc_vendors`), with criticality and the data they handle.
- **CMDB assets** of type `saas_tenant` and `application`.

## Decision

### A graph per organization

The access map of an organization (a client, or the MSP itself) is a directed graph, kept in `grc_access_nodes` and `grc_access_edges`, both tenant-scoped with the GRC module's RLS policy (`org_id` in scope). Nodes and edges belong to one organization and can't point across organizations: an MSP-wide connection appears in each client's map (with tenancy `msp_wide`) and in the MSP's own.

**Node kinds:** `identity` (a user, admin or service account), `app` (a SaaS product, enterprise app or OAuth app registration), `connection` (an API connection: one credential and its grant), `agent` (an endpoint agent), `tenant` (an identity provider or cloud tenant), `system` (a server, workstation, SaaS platform, or Huxley itself) and `data_store` (mailboxes, file shares, databases, backups).

**Node attributes** (all optional except kind and name; unknown is a value, and it scores):

| Attribute | Values | Why |
| --- | --- | --- |
| Auth mechanism | `oauth_delegated`, `oauth_app_only`, `api_key`, `basic`, `bearer_token`, `service_account`, `saml_app`, `oidc_app`, `agent_certificate`, `certificate`, `ssh_key`, `password`, `none`, `unknown` | Static secrets and app-only grants (no user in the loop) are easier to steal and use |
| Privilege | `none`, `read`, `write`, `admin`, `owner` (tenant-wide or global admin) | What the node itself holds; the start and end of escalation paths |
| Granted / used scopes | text lists; used is unknown when empty | Granted but unused scopes are over-privilege |
| Tenancy boundary | `single_client`, `multi_tenant` (a vendor's multi-tenant app), `msp_wide` (reaches every client) | Whether a compromise stays within one client |
| Credential storage | `huxley_vault`, `huxley_connection` (sealed in a connection), `vendor`, `local_device`, `hardware_backed` (TPM, secure enclave, FIDO2), `none`, `unknown` | Where an attacker has to be to take it |
| Credential lifetime, rotation interval, last rotated, expires on | days, days, date, date | Long-lived, never-rotated secrets |
| MFA / conditional access | `enforced`, `conditional_access`, `not_enforced`, `not_applicable`, `unknown` | Whether a stolen password alone is enough |
| Admin consent | yes / no | A tenant-wide grant made by an admin for everyone |
| Data classification reached | `none`, `public`, `internal`, `confidential`, `restricted` (regulated: PHI, PCI, CUI) | How bad a breach of it is |
| Criticality | `low`, `medium`, `high`, `critical` | Its value as a target, beside data |
| Internet exposed | yes / no | Reachable without a foothold |
| Owner, vendor (vendor-risk register), asset (CMDB), status (`active`, `disabled`), last used, notes | | Accountability and staleness |

**Edge kinds** (from → to), each with a privilege and optional scopes:

| Edge | Meaning | If *from* is compromised |
| --- | --- | --- |
| `can_act_as` | from can act as, impersonate or sign in as to | to is controlled |
| `has_scope_on` | from has a grant on to, at the edge's privilege | to is controlled when the privilege is `admin` or `owner`; with `read` or `write` it's reached (its data is exposed) but control goes no further |
| `stores_credential_for` | from holds a credential for to | to is controlled |
| `runs_on` | from (an agent, an app) runs on to (a system) | to is reached at the edge's privilege (an agent with the `scripts` ceiling: `admin`; `inventory`: `read`). And the reverse: whoever controls the system controls what runs on it |
| `federates` | from (an identity provider) signs users in to | to is controlled (forged sign-ins, the "Golden SAML" path) |

Disabled nodes are kept but not traversed.

### Scores are worked out when read, with their reasons

Like risk bands (ADR-101), nothing computed is stored: changing an attribute rescores at once. All of it is pure Rust in `huxley_grc::access::analysis`, unit-tested, with no database.

**Node risk score** (0–100, the sum of factors, capped), each factor shown with its points:

- Auth mechanism: `password` 15, `api_key`/`basic`/`bearer_token` 15, `service_account` 12, `oauth_app_only` 10, `unknown` 10, `ssh_key`/`certificate` 8, `agent_certificate` 8 unless hardware-backed (0), `oauth_delegated`/`saml_app`/`oidc_app` 5.
- Privilege: `owner` 25, `admin` 20, `write` 10, `read` 3.
- Tenancy: `msp_wide` 20, `multi_tenant` 10.
- Credential storage: `local_device` 12, `unknown` 10, `vendor` 6, `huxley_vault`/`huxley_connection` 2.
- Rotation (for credentials that are secrets): no rotation interval 8, or rotation overdue 8; a lifetime over a year 5; expired 5.
- MFA: `not_enforced` 12, `unknown` 6 (identities, and apps signed in to interactively).
- Admin consent 5.
- Over-privilege: 2 per granted scope not in the used scopes (when used scopes are known), at most 10.
- Data classification: `restricted` 15, `confidential` 10, `internal` 3.
- Internet exposed 8. No owner 5. Unused for 90 days while active 5.

Bands: under 25 **Low**, under 50 **Medium**, under 75 **High**, else **Critical**.

**Edge risk score** (0–100): the edge's privilege (`owner` 40, `admin` 30, `write` 15, `read` 5), the target's value (below, ×3, at most 24), unused scopes on the edge (2 each, at most 10), and a quarter of the source node's own score.

**A node's value as a target** is the largest of its criticality (low 1, medium 2, high 4, critical 8), its data classification (public 1, internal 2, confidential 4, restricted 8) and its privilege (admin 4, owner 8).

### Compromise simulation

"If these nodes are compromised, what's reachable?" A multi-source shortest-path search (Dijkstra) over the propagation rules above. Only **controlled** nodes are expanded; nodes reached with `read` or `write` are listed with their privilege but end their path. Each step costs 1, plus 1 when the step takes a credential sealed in Huxley (`huxley_vault`, `huxley_connection`) or `hardware_backed`, or acts as an identity with MFA `enforced` or `conditional_access` (harder, not impossible). Each reached node comes with its cheapest path (nodes and edges) from a compromised one, its depth and whether it's controlled. The simulation's **impact** is the sum of reached nodes' values: full for controlled, half for read, three quarters for write.

### Hub (out-degree) analysis

For every node: its **out-degree** (compromise edges leaving it), its **weighted out-degree** (the sum of the values of the nodes those edges reach directly), its **in-degree** (choke points), and its **reach**: a simulation from it alone, giving the count of nodes reached and controlled and the impact. Hubs are ranked by impact, then weighted out-degree. An MSP-wide partner connection, an identity provider and the Huxley instance itself are typical hubs.

### Privilege-escalation paths

Paths from a low-privilege node (privilege `none`, `read` or unset) to a node it ends up **controlling** whose privilege is `admin` or `owner`. For each source, the cheapest path to each such target is kept, unless that path already passes through another reported target of the same or higher privilege (so one path per escalation, not one per node behind it). Sorted by privilege gained, then cost; the first 50 are returned.

### Seeding from Huxley

**Import From Huxley** (`POST /api/v1/grc/access-map/import`, `risk:manage` at the organization) upserts nodes and edges by their source (`huxley`, `connection`, `integration`, `agent_device`, `device`, `vendor`, `asset`) and source id, so it can be run again:

- A **Huxley** system node (`source huxley`): the Huxley instance, which stores every connection's credential.
- Each **connection** the organization owns or can use (a shared one of an organization above it): a `connection` node with the auth mechanism and scopes from the integration's auth scheme (client credentials → `oauth_app_only`, authorization code → `oauth_delegated`, API key, basic, bearer, OpenID Connect → `oidc_app`, token exchange → `password`), credential storage `huxley_connection`, tenancy `msp_wide` when shared from above or shared down, last used. An edge `huxley stores_credential_for connection`, and `connection has_scope_on` a `system` node for the integration, with the privilege guessed from the scopes (`Directory.*`, `RoleManagement.*`, `Application.ReadWrite.All`, `User.ReadWrite.All` → owner; other `*.ReadWrite.All` and admin scopes → admin; `write`, `send`, `create`, `delete` → write; else read; no scopes, or only `.default`, → unknown, analysed as write, and the edge's factor says so).
- Each **agent device** (not revoked): an `agent` node (auth `agent_certificate`, storage `hardware_backed` when TPM-bound, else `local_device`, privilege from the ceiling), `agent runs_on` a `system` node for its device (its CMDB asset when it has one, else the device by hostname), and `huxley has_scope_on agent` at `read`: Huxley alone can only read inventory, because code needs approver signatures.
- Each **vendor** in the organization's vendor-risk register: an `app` node with the vendor's criticality.
- Each **CMDB asset** of type `saas_tenant` (a `tenant` node) or `application` (an `app` node).

Re-importing refreshes what Huxley knows (name, auth mechanism, scopes, storage, tenancy, last used, an agent's ceiling and status) and keeps what people set (owner, MFA, classification, criticality, notes, and the status of anything but an agent). A connection that needs signing in again stays active: it still holds its secret. Imported nodes whose source is gone are marked disabled, not deleted. People add everything else (identities, enterprise apps, data stores, federation) by hand.

### Permissions and where it's shown

- `grc:read` at the organization reads its map, scores, hubs, paths and runs simulations (`POST /api/v1/grc/access-map/simulate` is read-only).
- `risk:manage` there keeps nodes and edges and imports. No new permission: the map is part of the risk work and has the risk register's audience. Imported nodes show connection names, auth schemes and scopes, never secrets.
- Staff only, under **Advisory → Compliance → Access Map**. The client portal doesn't show it (see Consequences).
- Changes are audited (`grc_access_node.created/updated/deleted`, `grc_access_edge.*`, `grc_access_map.imported`).
- Limits: 2,000 nodes and 10,000 edges per organization, so a full hub analysis (a search from every node) stays well under a second.

## Consequences

- "What does this API key reach" and "which single compromise hurts most" are answered from data Huxley mostly already has.
- The scores are heuristics with their reasons shown, not a calibrated likelihood. The points table is in code and can be tuned; a per-instance weighting is left for later.
- Showing the map to clients in the portal, raising risks automatically from critical hubs or escalation paths (`grc_risks.source = 'access_map'`), a scheduled re-import, and pulling effective scopes and sign-in activity from identity providers' APIs (Entra ID service principals, Google Workspace tokens) are left for later.
