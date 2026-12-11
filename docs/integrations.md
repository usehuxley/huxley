# Integrations

An integration is an API Huxley knows how to call, imported from the vendor's spec (design doc §7.1, ADR-023). Import one under **Integrations**, or with `POST /api/v1/integrations` (`{ "orgId", "key"?, "spec" }`).

## The Integrations page

The **Installed** tab lists every integration you can see:

- **Connected for:** its connections, one square per connection colored by status, or the organization that shares one with those below it.
- **Status:** **Failing** or **Needs sign-in** when a connection is, with its message; **Not connected** when it has no connection (flagged when workflows call it).
- **Adds to workflows:** how many steps (actions) its current version adds, and how its connections sign in.
- **Used by:** the active workflows whose steps or poll triggers call its actions (`<key>/<action>`), counted against the nearest integration with that key at or above each workflow's organization.
- **Last used:** when a workflow last called through one of its connections (recorded to the minute).

**Needs attention** lists the failing, signed-out and unconnected ones, and a bar above the tabs names them. Click a row for its connections, what it adds and who calls it, and **Manage** to open it. **Add Integration** opens the **Catalog**: integration packs from your registries, and **Import an API** for your own spec. The API behind the list is `GET /api/v1/integrations/overview`, with `GET /api/v1/connections` (each connection's `status`, `statusMessage` and `lastUsedAt`).

## What gets imported

- **Formats:** OpenAPI 3.0 and 3.1, and Swagger 2.0, as JSON or YAML. The spec can be up to 20 MB with up to 5,000 operations.
- **Servers:** base URLs, with any `{variables}` such as a tenant or region. Connections fill these in.
- **Authentication:** API keys (header, query or cookie), HTTP basic, bearer tokens, OAuth 2.0 authorization code and client credentials, and OpenID Connect.
- **Actions,** one per operation:
  - **Key:** the operation id, or `<method>_<path>` when there is none.
  - **Name and group:** from the summary and the first tag.
  - **Inputs:** one schema. Each parameter appears by name and the request body as `body`. `Authorization`, `Content-Type` and `Accept` headers are left out; the connection and the body type supply them.
  - **Output:** the schema of the first successful JSON response.

## Import notes

Published specs often have small mistakes. When the importer can work around one, it does, and lists what it did with a pointer into the spec:

- a repeated operation id gets a numbered key
- a path placeholder that isn't declared is added as a text input
- a dangling `$ref`, an external `$ref`, or an unsupported auth type (OAuth 2.0 implicit or password, HTTP digest) is skipped

Only a file that isn't JSON or YAML, isn't OpenAPI or Swagger, or is over the limits is refused.

## Your edits (overlays)

On an integration's page, **Edit** on an action changes how it's shown: its name, group and description. You can also **hide** it from the action picker. These edits form the integration's **overlay**. It's stored apart from the vendor's spec, so updating to a newer spec keeps it, and an edit follows its action when the vendor renames it. Workflows still call actions by key, so nothing you change here breaks them, and hidden actions keep working where they're already used. The API is `PUT /api/v1/integrations/{id}/overlay`, which needs `integration:manage`.

**Pagination.** The overlay can also say how a list action pages, as `pagination`. The easiest way to set it is **Edit** on the action, under **Pagination**:

- **Detect** guesses from the spec. It looks at parameters such as `cursor`, `page` and `pageSize`, `offset` and `limit`, `skip` and `take`, or `$skip` and `$top`. It also looks at response fields such as `@odata.nextLink`, `next`, `has_more` and `pageInfo`.
- **Try It** makes one call through a connection you choose (GET actions only) and reads the response's body and `Link` header. If the action needs parameters, give them under **Inputs** as JSON.

Either way, you see the guess and why, in the form. Check it, adjust it, and **Save**. Nothing changes until you do.

Importing a spec sets an action's pagination only when the guess is sure: a next-page URL, a `Link` header in the spec, a `pageInfo`, or a cursor field with a parameter to send it back. Likelier guesses, such as from parameter names alone, wait for you to confirm them. Your overlay always wins over the spec's guess.

Paths are dot-separated paths in the response body. `items` is where each page's list is (the body itself if left out):

| Style | Example | The next page |
|---|---|---|
| `next_url` | `{ "style": "next_url", "next": "@odata.nextLink", "items": "value" }` | The URL the body gives |
| `link_header` | `{ "style": "link_header" }` | The `Link: <…>; rel="next"` header |
| `cursor` | `{ "style": "cursor", "cursor": "meta.next", "param": "cursor", "items": "data" }` | The cursor, sent back as the query parameter `param`, or with `body_field` at that path in a JSON body (for search APIs that POST) |
| `page` | `{ "style": "page", "param": "page", "page_size": 1000, "size_param": "pageSize" }` | The next page number, from `start` (default 1). It stops at an empty page, at a page shorter than `page_size`, or at `total_pages` (a path) |
| `offset` | `{ "style": "offset", "param": "skip", "page_size": 500, "limit_param": "take", "total": "count", "items": "results" }` | Skips `page_size` more. It stops at a short page or at `total` (a path) |
| `relay` | `{ "style": "relay", "page_info": "data.issues.pageInfo", "items": "data.issues.nodes" }` | GraphQL `pageInfo`: `endCursor`, while `hasNextPage`, sent as `param` or `body_field` (default `variables.after`) |

Any style can also have:

- `has_more`: a path. Paging goes on only while it's true.
- `stop_when`: a path. Paging stops once it's true.
- `headers`: sent with every page's request.

ConnectWise PSA's forward-only paging, for example, is `{ "style": "link_header", "headers": { "pagination-type": "forward-only" } }`, with `pageSize` in the step's inputs.

An `integration.action` step then follows the pages in one of two ways:

- **`all_pages: true`** collects every page, up to `max_pages` (default 20, at most 100), and returns `{ items, pages, truncated }`.
- **`each_page`** runs steps for one page at a time, up to `max_pages` (default 1000, at most 10,000). See [Paging](workflows.md#paging).

A next-page URL must be on the connection's own server, so its credentials never go anywhere else. Huxley's integration packs come with their list actions' pagination already set. The API for guesses is `POST /api/v1/integrations/{id}/actions/{key}/detect-pagination`, which needs `integration:manage` (and `connection:manage` for a call through a connection). See [ADR-128](adr/0128-easier-pagination.md).

**Rate limit.** The overlay's `rateLimit: { requests, perSeconds }`, under **Rate limit** on the integration's page, caps calls per connection in each window, shared by every worker.
- **Action steps:** a step over the limit waits for the next window, without failing or using a retry attempt.
- **Paging:** with `all_pages`, each page counts. The step pauses up to a minute for room. With `each_page`, each page's call waits for the next window like any action call. With `each_page`, each page's call waits for the next window like any action call.
- **Polls:** a poll over the limit tries again at its next interval.

A vendor's own `429` answers are still handled by a step's `retry` (`on: ["429"]`).

## Integration packs

Huxley publishes curated integrations as packs in the community registry (see [Integration packs](packs.md#integration-packs)); none ship inside Huxley. With a registry configured, the Integrations page's **Catalog** tab lists the packs that add integrations you haven't installed. **Review** opens the pack's review in **Settings → Packs**, and installing puts its integration in the chosen organization under its own key. Without a registry, upload the pack's `.hxpack` under **Settings → Packs**. From then on it's an ordinary integration: you can update it, pin it, and give it connections. Huxley's include:

- **Microsoft Graph** (`msgraph`), for Microsoft 365 and Entra ID:
  - users: list, get, create, update, delete, revoke sign-in sessions, list group memberships
  - licences: list SKUs, assign and remove
  - groups: list, list members, add and remove members
  - mail: send mail

  **To connect it:**
  1. Register an app in the tenant's Entra admin center.
  2. Add a client secret.
  3. Grant application permissions such as `User.ReadWrite.All`, `Group.ReadWrite.All`, `Organization.Read.All` and `Mail.Send`, with admin consent.
  4. Make a connection with the scheme **app**: the client ID, the secret, and the **tenant** server variable (the tenant ID or `contoso.onmicrosoft.com`).

  **For many client tenants (GDAP):** make **one shared connection at the MSP** with the partner's multi-tenant app, and set its tenant to `{{ vars.m365_tenant }}`. Then give each client organization an `m365_tenant` variable. A run in a client organization gets a token for that client's tenant, and each tenant's token is cached separately (ADR-027). This works for client-credentials connections only.
- **ConnectWise Automate** (`cwautomate`): list computers, run a command on one, and read commands' status and output. See [ConnectWise Automate](cwautomate.md).
- **ImmyBot** (`immybot`): tenants, computers, and maintenance sessions (start, follow, logs, cancel). See [ImmyBot](immybot.md).
- **Slack** (`slack`): post a message and list channels, with a bot token (`xoxb-…`) that has `chat:write`. Slack answers 200 even when a call fails, so check `ok` in the output.

## Updating

Vendors change their APIs. To bring an integration up to date, import the newer spec under **Import a newer spec**. You get a review first, and nothing changes until you apply it.

- **Breaking changes** are flagged. Workflows or connections using the integration could stop working:
  - an action removed
  - a changed method or path
  - an input removed, made required, or given a different type
  - a changed request body type
  - an auth scheme removed or changed
- **Workflows this would break:** the published workflows, among those you can see, whose steps call a removed or broken action, with each affected step and its problem. Each workflow links to its page.
- **Other changes** are listed as notes: new actions, new optional inputs, a different response shape (check expressions that read it), different accepted auth, a deprecation, or new servers.
- **Renames:** an action renamed by the vendor (same method and path, new operation id) is shown as a rename, and it isn't breaking. Applying the update records an alias, so steps using the old key keep working, including after later renames.

Applying adds the next version and makes it current. If someone else changed the integration after your review, applying is refused, so review again. The API equivalent is `POST /api/v1/integrations/{id}/preview` (`{ "spec" }`), then `PUT /api/v1/integrations/{id}/spec` (`{ "spec", "baseVersion" }`).

Every version keeps the spec as it was given and what was imported from it. **Make Current** on an earlier version rolls back (`PUT /api/v1/integrations/{id}/current`, `{ "version" }`). The next import still gets a new version number.

## Connections

A connection holds credentials for one of an integration's auth schemes. Create connections on the integration's page, or with `POST /api/v1/connections` (`{ "orgId", "integrationId", "connection": { "name", "authScheme", "settings", "secrets", "baseUrl", "serverVariables", "shared" } }`).

**Where a connection lives:** it belongs to an organization, and its integration must belong to that organization or one above it. For example, an MSP imports an API once, and each client gets a connection with its own credentials. Mark a connection **shared** to let organizations below its owner use it as well.

**What each auth scheme asks for:**

| Auth scheme | Settings | Secrets |
|---|---|---|
| API key | | `key` |
| HTTP basic | `username` | `password` |
| Bearer token | | `token` |
| OAuth 2.0, OpenID Connect | `client_id`, `scopes` | `client_secret` |
| Token exchange | what the spec's `x-huxley-token-exchange` names | the fields it marks secret |

**How secrets are handled:**
- Secrets are encrypted with the organization's data key and never shown again. The API and the page only say which ones are set.
- When you change a connection, secrets you leave out keep their stored value. Switching to a different auth scheme clears them all.
- The audit log records which secrets changed, never their values.

**Base URL:** a connection uses the spec's first server URL, with its `{variables}` filled from the connection's server variables. If the spec has no servers, or you want another region or a sandbox, give a base URL to override it. Auth URLs and the spec's OAuth scopes can use server variables too, such as a tenant in `https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token`, or an instance in the scope `https://{instance}.immy.bot/.default`. Scopes you type into a connection are used as they are. There, values may only contain letters, digits, dots, hyphens and underscores, so they can't change where the URL points.

**OAuth 2.0:**

- **Client credentials:** the connection fetches a token when one is needed, and reuses it until a minute before it expires.
- **Authorization code:** the connection starts as **Needs sign-in**. Someone with `connection:manage` presses **Sign In**, signs in at the provider, and is sent back to `<auth.public_url>/integrations/oauth/callback`. That URL is the one to register with the provider, so `auth.public_url` must be set.
  - The sign-in uses PKCE (S256) and a single-use `state` that only the person who started it can complete, within ten minutes.
  - Tokens are encrypted, kept apart from the credentials you entered, and refreshed before they expire. A rotated refresh token is kept.
  - If the provider revokes the sign-in, the connection goes back to **Needs sign-in**, with the reason shown.
- **Both:** a connection fetches or refreshes one token at a time, so concurrent workflow steps don't compete for it. Token requests follow the same outbound rules as HTTP steps (`HUXLEY_ENGINE__EGRESS__*`).

**Token exchange:** some APIs, such as ConnectWise Automate's, don't use OAuth. You post a user name and password to a login URL and get a bearer token back. A spec describes that with an `x-huxley-token-exchange` extension on a security scheme:

```yaml
components:
  securitySchemes:
    integrator:
      type: http
      scheme: bearer
      x-huxley-token-exchange:
        path: /apitoken              # below the base URL, or an absolute https:// URL
        body: { username: username, password: password }   # JSON field: connection field
        headers: { clientID: client_id }                   # sent with the login and every call
        secrets: [password]          # connection fields kept encrypted
        optional: []                 # connection fields that may be empty (then left out)
        tokenField: AccessToken      # where the token is in the answer (any case)
        expiresAtField: ExpirationDate   # or expiresInField: seconds
        lifetimeSeconds: 3600        # when the answer doesn't say
```

The connection then asks for exactly the fields named, keeping the secret ones encrypted. It logs in when it needs a token, reuses the token until a minute before it expires, logs in again after that, and sends the token as `Authorization: Bearer …` along with the listed headers. If the login is refused, the step fails with the API's message.

## Calling actions

Workflows call an integration's actions with the `integration.action` step:

```yaml
- id: open
  type: integration.action
  action: tickets/listTickets         # <integration key>/<action key>
  with: { status: open }              # parameters by name; the request body as `body`
- id: create
  type: integration.action
  action: tickets/createTicket
  connection: contoso                 # optional
  with:
    body: { subject: "{{ inputs.subject }}" }
```

- **Integration:** found by key in the run's organization or the nearest organization above it that has one.
- **Version:** a run uses the integration version that was current when it started, so an update mid-run can't change what it calls. Any integration it couldn't see at the start is pinned when the run first calls it.
- **Renamed actions:** an action the vendor renamed (same method and path) is still found under its old key. Updates carry these aliases forward.
- **Connection:** the one named, or else the nearest connection to the integration: the run's organization's own first, then **shared** ones from organizations above. If none fits, the step fails with `kind: connection`.
- **Inputs:** checked against the action's input schema before anything is sent. A mismatch fails with `kind: inputs` and lists the problems.
- **The request:** built from the action's method, path and parameter locations, and authenticated from the connection (including OAuth 2.0 tokens). It's sent like an `http.request` step, so the same outbound rules, response size limit, error kinds and retries apply. The step's output is the response body.
- **Supported bodies:** JSON, form-encoded and text. Multipart bodies aren't supported yet.

## Integration events

Some vendors call you back when something happens: an RMM says a device went offline, a PSA says a ticket changed, Microsoft Graph says a user was updated. An integration that **declares events** (in its pack's overlay, or your own; see [declaring events](pack-authoring.md#declaring-events)) gives each of its connections an inbound URL for them, and workflows react with an [`integration_event` trigger](workflows.md#triggers) (ADR-129). Events always go through workflows: nothing else acts on them.

**The URL.** Open a connection from its integration's page. **Setup** shows its URL, `<public URL>/hooks/c/<connection id>/<token>`, with **Copy URL**. The token is random and only this connection's. Unless Huxley subscribes for you (below), give the URL to the vendor: paste it into its webhook or callback settings. If the integration verifies with a secret Huxley generates, **Show Secret** (needs `connection:manage`, and each view is audited) shows it for the vendor's settings too. If it verifies with a secret of yours, set it as the connection's secret field (the declaration names it, for example `webhook_secret`).

**Subscriptions.** For integrations whose declaration says how to subscribe (Microsoft Graph, ConnectWise Manage), Huxley registers the URL with the vendor itself, so there's nothing to paste. A scheduler task keeps the vendor in step with the published workflows:
- **Subscribe:** when a workflow with a switched-on `integration_event` trigger for the integration is published or switched on, every connection it can receive from (in its organization or below, or just the one it names) gets a subscription for the event types it wants: one per connection, or one per kind of resource for vendors that need that. A wildcard (`ticket.*`, `*`) means the declared types it matches.
- **Renew:** subscriptions that expire, such as Graph's (days), are renewed before they do. A vendor's lifecycle events renew at once (Graph's `reauthorizationRequired`) or subscribe again (`subscriptionRemoved`).
- **Unsubscribe:** when the last workflow needing it is unpublished, switched off or archived. When the types wanted change, the old subscription is replaced.
- **Failures** are shown on the connection's **Setup** tab with the vendor's message, and tried again after 1, 2, 4… minutes (at most an hour). Unsubscribing gives up after five tries.

It takes a few seconds after publishing. `auth.public_url` must be set and reachable by the vendor. Microsoft Graph checks the URL while subscribing (the handshake), so it must already be reachable then. Deleting a connection forgets its subscriptions without telling the vendor; Graph's then expire on their own.

**What happens to a callback:**
1. A wrong token or an unknown connection answers 404. Each connection takes at most 600 callbacks a minute (then 429), of at most 1 MB.
2. A declared handshake, such as Microsoft Graph's `validationToken`, is answered at once: the token comes back as `text/plain`, and nothing is recorded.
3. The callback is verified as the integration declares: an HMAC signature, a shared secret in a header, or a secret in every event. One that fails gets 401 and is recorded as **Refused**, without its payload, and never reaches a workflow.
4. A batch (Graph sends several notifications in one request) is split into events. An event whose declared id was already received on the connection is a duplicate: it's dropped, and the answer counts it.
5. Each event is recorded in the connection's **inbox** and the vendor gets `202 {"received", "duplicates"}` straight away. Workers then dispatch it.
6. Every published workflow with a switched-on `integration_event` trigger for the integration, in the connection's organization or above it, whose `event`, `connection` and `filter` match, starts a run **in the connection's organization**. The event is `trigger.payload`, its type `trigger.type`.

**The inbox.** **Events** on a connection's page lists what it received, newest first, filtered by type and status:
- **Pending:** recorded, not dispatched yet (normally for a second at most).
- **_n_ runs:** the runs it started, linked from the event.
- **Unhandled:** dispatched, but no workflow wanted it. Check the trigger's `event` and `filter`.
- **Refused:** it failed verification, with the reason.

Open an event for its payload, its headers (credentials redacted) and its runs. **Replay Event** dispatches it again, to the workflows whose triggers match it now, including ones published since. It needs `workflow:run` in the connection's organization, because that's what it does: it starts runs there. Refused events can't be replayed.

Events are kept as long as runs are (**Settings → Retention**), and large payloads go to object storage like large step outputs.

**API:** `GET /api/v1/connections/{id}/events` (`type`, `status`: `pending`, `dispatched`, `unhandled` or `rejected`, `before`, `limit`), `GET /api/v1/connections/{id}/events/{eventId}`, `POST /api/v1/connections/{id}/events/{eventId}/replay`, `GET /api/v1/connections/{id}/event-endpoint` and `POST /api/v1/connections/{id}/event-endpoint/secret`.

## Permissions

| Permission | Allows |
|---|---|
| `integration:read` | Viewing integrations and their actions (technicians and read-only users have it) |
| `integration:manage` | Importing specs and new versions |
| `connection:read` | Viewing connections, never their secrets (technicians have it), and their event inbox and URL |
| `connection:manage` | Creating connections and changing their credentials, and seeing a connection's generated event secret |
