# Integrations

An integration lets Huxley's workflows talk to another system, such as Microsoft 365, your RMM or your accounting package. You add the system's API to Huxley once, give it a **connection** holding the login details, and every operation the API offers becomes a step you can drop into a workflow.

**Who this is for:** automation builders and administrators who connect Huxley to other systems. Technicians can look at integrations and see whether they're working, but don't need to set them up.

**Before you start:**

- To look at integrations and their connections you need to **view integrations** (`integration:read`) and **view connections** (`connection:read`). Technicians have both.
- To add or update an integration you need to **manage integrations** (`integration:manage`).
- To create a connection, sign it in or change its credentials you need to **manage connections** (`connection:manage`).
- Owners and administrators have all of these.

## How integrations work

A few words you'll see on these pages:

- **Integration:** an API Huxley knows how to call. It's made from the API's **OpenAPI** (or Swagger) spec, a file vendors publish that describes every operation their API has. Huxley publishes ready-made integrations for common MSP tools as [packs](packs.md#integration-packs).
- **Action:** one operation of the API, such as "list users" or "create a ticket". Each action becomes a step in the [workflow editor](workflows.md).
- **Connection:** the credentials for calling the API, such as an API key or a client ID and secret, plus which server to call. Credentials are encrypted and never shown again after you save them.
- **Organization:** integrations and connections belong to an organization. Your MSP can add an integration once and then either share one connection with every client below it, or give each client its own connection with its own credentials.

## Find your integrations

Go to **Engine → Integrations**. The list shows every integration you can see:

| Column | What it tells you |
|---|---|
| **Integration** | Its name. |
| **Connected for** | One small square per connection, green when it's connected, amber when it needs someone to sign in, red when it's failing. A shared connection shows the organization that shares it, "Used by the organizations below it". |
| **Status** | **Healthy**, **Failing**, **Needs sign-in** or **Not connected**. |
| **Adds to workflows** | How many actions it adds, and how its connections sign in. |
| **Used by** | The active workflows that call it, or **Unused**. |
| **Last used** | When a workflow last called it through one of its connections, or **Never**. |

Use the **Search integrations** box and the **Status** filter to narrow the list. When something is wrong, a bar above the list says which integrations need attention ("Workflows that use them may fail"); click **Show** to list just those.

Click a row to see its connections, how it signs in and the workflows that use it. Click **Manage** (or **Open**, if you can only view it) to open the integration's page.

<Screenshot alt="Engine → Integrations: the amber 'needs attention' bar at the top, the search box and Status filter, and the list with Microsoft Graph (three green connection squares, Healthy, used by 4 workflows) and Slack (Not connected)" />

## Add an integration from the catalog

The catalog lists integration packs from the pack registries your administrator has set up, such as Huxley's own at [packs.usehuxley.io](https://packs.usehuxley.io).

1. Go to **Engine → Integrations** and click **Add Integration**.
2. Find the integration, for example by typing in **Search the catalog**.
3. Click **Review**. Huxley opens **Settings → Packs** with the pack's review: what it adds, where it connects and who signed it.
4. Check the review and click **Install**. See [Install a pack](packs.md#install-a-pack) for what the review shows.

The integration is now in the list, marked **Not connected** until you [add a connection](#connect-an-integration).

If no registry is set up, the dialog says so. You can still download an integration's `.hxpack` file from the registry's website and upload it under **Settings → Packs**, or ask an administrator to [add a registry](packs.md#registries).

## Import your own API

For a system with no pack, import its OpenAPI spec yourself. Most vendors publish one; look for "OpenAPI", "Swagger" or "API spec" in their developer documentation.

1. Go to **Engine → Integrations**, click **Add Integration**, then **Import** on the **Import an API** card.
2. Pick the **Organization** it belongs to. Organizations below it can use it too.
3. Optionally give it a **Key**, the short name workflows use to call it, such as `itglue`. Leave it empty to make one from the API's title.
4. Choose the **Spec file**, or paste it into **Or paste the spec**.
5. Click **Import**.

Huxley opens the new integration's page. If the spec had small mistakes that Huxley worked around, they're listed under **Import Notes**; the actions still work. See [What gets imported](#what-gets-imported) for the details.

## Add an MCP server

An MCP server offers tools that AI clients and workflows can call. Many vendors publish one next to their API. Huxley adds an MCP server as an integration: it gets connections for its credentials like any API, and workflows call its tools, read its resources and get its prompts with the **Call an MCP Server** step (`mcp.call`). Only servers reached over HTTP ("Streamable HTTP") can be added; servers run as a local program (`stdio`) can't.

1. Go to **Engine → Integrations** and click **Add Integration**.
2. Under **Add an MCP Server**, click **Add**.
3. Fill in:
   - **Name**, and optionally a **Key** (made from the name otherwise). Workflows refer to the server by its key.
   - **Server URL:** the server's MCP endpoint, such as `https://mcp.example.com/mcp`.
   - **Authentication:** **None**, **Bearer token**, **API key in a header** (give the **Header name**), or **OAuth sign-in**. For OAuth sign-in, click **Find Sign-In Settings**: Huxley asks the server how it signs in and fills in the **Authorization URL**, **Token URL**, **Scopes** and, if the server lets Huxley register itself, the **Registration URL**. It also ticks **Accepts Huxley's client ID metadata document** when the server's sign-in takes one. You can also type them in.
4. Click **Add MCP Server**. Its page opens: [add a connection](#connect-an-integration) with the token, key, or client ID and secret.
5. Under **Tools**, click **List Tools** to see what the server offers. **Refresh Tools** lists them again after the vendor changes them.

For OAuth sign-in with a **Registration URL**, leave the connection's **Client ID** and **Client secret** empty: when you click **Sign In**, Huxley registers itself with the server as a client for that connection, then signs in. Each connection gets a client of its own. When the connection registers again (Huxley's address changed, or the client's secret expired) or is deleted, Huxley asks the server to delete the client it replaces, where the server allows that (RFC 7592); if it can't, the old client is simply left unused, and the audit log records `connection.client_delete_failed` with the client ID, so you can delete it at the vendor. A server that **accepts Huxley's client ID metadata document** needs no registration: Huxley's client ID there is the address of its own client metadata, `<your Huxley address>/api/v1/connections/oauth-client`, which the server reads. That needs `auth.public_url` to be an https address the server can reach; Huxley prefers it over registering when both are offered. Without either, register Huxley as an app with the vendor first, as for any API, and give the connection its client ID and secret. Either way, Huxley tells the server which resource the sign-in is for.

Huxley only uses what it finds if it checks out: the server's metadata must be about the server's own address, the sign-in server's metadata must be from the sign-in server it names, and every address must use `https` (or be on the Huxley server itself). Otherwise **Find Sign-In Settings** says what's wrong, and you can type the settings in.

You can also import an MCP server like a spec (**Import your own API**), with a short document:

```yaml
mcp:
  url: https://mcp.example.com/mcp      # the server's address
  title: Vendor Docs
  description: Search the vendor's documentation
  auth:                                 # optional: how connections sign in
    token: { type: http, scheme: bearer }
```

`auth` takes the same security schemes an OpenAPI spec does: `{ type: http, scheme: bearer }` for a token, `{ type: apiKey, in: header, name: X-API-Key }` for a key in a header, or `oauth2` with an `authorizationCode` flow for OAuth sign-in (add `x-huxley-registration-url` to the flow to let connections register themselves, or `x-huxley-client-id-metadata-document: true` when the server takes Huxley's client ID metadata document). Leave it out for a server that needs no credentials. Then [connect it](#connect-an-integration) as you would an API.

### Use an MCP server in a workflow

1. In the workflow editor, add a **Call an MCP Server** step.
2. Pick the **MCP server**, and the **Connection** if it has more than one (the nearest one is used otherwise).
3. Under **Use**, pick what the step does:
   - **A tool**: pick the **Tool**. Its arguments show as fields: type values or expressions such as `{{ inputs.name }}`. **All arguments (JSON)** shows the same arguments as one object, for anything the fields don't cover.
   - **A resource**: type the **Resource URI**, or choose one the server lists. The URI may be an expression; for a resource template such as `docs://guides/{name}`, fill in the part in braces.
   - **A prompt**: pick the **Prompt**. Its arguments show as fields. MCP prompts take text, so other values are sent as JSON text.
4. Use the result in later steps:
   - a tool: `{{ steps.<id>.output.text }}` is its text, `{{ steps.<id>.output.structured }}` its structured result. When the tool says what its structured result looks like, autocomplete offers its fields, such as `steps.<id>.output.structured.total`;
   - a resource: `output.text` is its text, `output.contents` everything the server sent (binary contents as base64 `blob`);
   - a prompt: `output.text` is its messages' text, `output.messages` the messages and `output.description` what it's for.

To start a run when a resource changes, use a **Poll** trigger of the kind **MCP resource**; see [Watching an MCP resource](workflows.md#watching-an-mcp-resource).

The editor lists a server's tools, resources and prompts when the step is first opened, and keeps the list; **Refresh** lists them again. Autocomplete only uses lists already kept, so it never calls the server.

When the tool reports an error, the step fails like any other: tick **Continue if it fails** to carry on. Test runs can mock the step like any other.

## Add a GraphQL API

Many vendors' main API is GraphQL. Add one as an integration so its credentials live in a [connection](#connect-an-integration), shared with the organizations below or one per client, and workflows send it queries and mutations with the **GraphQL request** step (`graphql.request`), naming the API instead of a URL (ADR-159).

1. Go to **Engine → Integrations** and click **Add Integration**.
2. Under **Add a GraphQL API**, click **Add**.
3. Fill in:
   - **Name**, and optionally a **Key** (made from the name otherwise). Workflows refer to the API by its key.
   - **Endpoint URL:** where it takes queries, such as `https://api.example.com/graphql`.
   - **Authentication:** **None**, **Bearer token**, **API key in a header** (give the **Header name**), **Username and password**, **OAuth client credentials** (give the **Token URL** and any **Scopes**) or **OAuth sign-in** (the **Authorization URL** too).
   - **Persisted Queries:** tick it if the server supports automatic persisted queries (see [Persisted queries](#persisted-queries)).
4. Click **Add GraphQL API**. Its page opens: [add a connection](#connect-an-integration) with the token, key, password or client ID and secret.

You can also import one like a spec (**Import your own API**), with a short document:

```yaml
graphql:
  url: https://api.example.com/graphql
  title: Helpdesk
  description: Tickets and contacts
  auth:                                 # optional: how connections sign in
    token: { type: http, scheme: bearer }
  persisted_queries: true               # optional: automatic persisted queries
```

`auth` takes the same security schemes an OpenAPI spec does.

### Test a GraphQL API's connection

On the API's page, click **Test Connection** (pick the **Connection** first if there are several; the nearest one is used otherwise). It sends `{ __typename }`, which every GraphQL server answers, through the connection the way a GraphQL request step does: with its credentials, through the egress policy, and as a persisted query when those are on. You see how long it took and the API's query type, or why it failed: blocked by the egress policy, a connection that needs signing in, a refused token (`http`), or an answer that isn't GraphQL. The list includes clients' own connections, shown with the client's name. A client's connection is tested from the client's organization, as that client's workflows would use it. Testing calls the API with the connection's credentials, so it needs **workflow:write** or **connection:manage** in the organization it's tested from.

### Reach a GraphQL API through a Huxley Agent

A GraphQL API on a client's network, which the Huxley server can't reach, can be called **through a device with the Huxley Agent** there, as databases are (ADR-162). The device opens the TCP connection on its network and copies bytes. Huxley keeps the connection's credentials (token, API key, OAuth access token), and they travel inside TLS from Huxley to the API, so the device sees only ciphertext.

1. On the device, turn tunnels on and allow the API's host and port (for example `api.acme.local:443`): see [Databases on a client's network: tunnels](agents.md#databases-on-a-clients-network-tunnels). The same allowlist covers APIs.
2. On the API's page, add or edit the client's connection. Set **Base URL** to the API **as the device reaches it**, such as `https://api.acme.local/graphql`, unless the API's own URL already is.
3. Pick its **Route**: **Direct**, an **Agent**, or a **Site** (for failover), as for databases, with the same rules: the device must be the connection's organization's own or shared with it, and setting it needs `connection:manage` there and `agent:read` where the device or site is.
4. The URL must be `https`: Huxley checks the server's certificate as for any request. For a server with an internal CA, give the connection that CA (see [A GraphQL server with its own CA](#a-graphql-server-with-its-own-ca)) rather than using plain `http`. For a lab or legacy server on plain `http`, set **HTTP Over Tunnel** (`allow_http_over_tunnel`) to `true`. A compromised device could then read the credentials and the answers. Setting or clearing it is in the audit log (`connection.tunnel_opt_out_set`), each tunnel records it, and the connection shows a warning.
5. **Test Connection** goes through the device too.

Everything that uses the connection goes through the device: GraphQL request steps (queries, mutations, paging and subscriptions), the API's actions, Test Connection, Browse Operations and Make Actions from Operations. A routed connection isn't checked against `engine.egress`: the device's allowlist decides what it may reach. It follows no redirects. OAuth token requests still go from the Huxley server to the token URL. Each tunnel is in the audit log (`tunnel.opened`, `tunnel.closed`, with `for: graphql`). Only a GraphQL API's connections can route this way: a GraphQL or HTTP request step with its own URL can't, and nor can OpenAPI or MCP connections yet. A tunnel that doesn't open fails the step with `kind: route`, as for databases (see [Calling GraphQL APIs](#calling-graphql-apis)); `bad_request` there means the URL isn't `https`.

### A GraphQL server with its own CA

A GraphQL server whose certificate comes from your own or the client's internal CA, not a public one, fails Huxley's certificate check. Give its connection that CA instead of turning the check off (ADR-162):

1. On the API's page, add or edit the connection. Under **CA Certificate**, paste the CA's certificate (PEM, `-----BEGIN CERTIFICATE-----`) or click **Upload a PEM file**. A bundle of several certificates works too (an issuing CA and its root).
2. By default the connection trusts that CA **beside** the platform's public roots. Tick **Trust Only This CA** (`tls_ca_only: true`) so it trusts nothing else.
3. Save. The connection's page shows **Custom CA Set** with how many certificates it has, and the list of connections shows **Custom CA**.

The CA is used for everything that goes through the connection, direct or through a Huxley Agent: GraphQL request steps (queries, mutations, paging and subscriptions over WebSocket), the API's actions, Test Connection, Browse Operations, Read Schema As and Try Subscription. The host name is still checked against the certificate.

Through the API, the connection's settings take `tls_ca` (the PEM text) and `tls_ca_only` (`true` or `false`). A CA certificate is public, so it's a setting, not a secret: anyone who can see the connection can see it. Huxley checks when saving that it's only PEM X.509 certificates, at most 64 KiB, and refuses `tls_ca_only` without one. Setting, replacing or removing it, or changing `tls_ca_only`, is in the audit log as `connection.tls_ca_set`, with whether one is set, how many certificates, and its SHA-256 (never the bundle). Database connections' `tls_ca` (below) is audited the same way.

### Persisted queries

With **persisted queries** on, each request first sends only the query's SHA-256 hash (Apollo's automatic persisted queries, the `persistedQuery` extension). If the server hasn't seen that hash (`PersistedQueryNotFound`), Huxley sends it again with the query, and the server keeps it for next time. Big queries then cost a few bytes after the first run, and servers that allow only known queries can be fed them. Both requests go to the API's URL through the same egress policy; Relay pages are sent the same way.

Turn them on when adding the API, or later on its page with **Turn On Persisted Queries** (managers of the integration; it's saved as a new version). Leave them off for servers that don't support them: those answer the hash-only request with an error, and Huxley then sends the query each time, which costs a request.

### Use a GraphQL API in a workflow

1. In the workflow editor, add a **GraphQL request** step.
2. Pick the **GraphQL API**, and the **Connection** if it has more than one (the nearest one is used otherwise). The step's **Endpoint URL** goes away: the API's own URL is used, so its credentials only ever go there.
3. Click **Browse Operations** to list the API's queries and mutations, read from the API through that connection. Search, then click one: its query, with its arguments as variables and a few of its fields, goes in **Query**, and **Variables** gets a slot for each argument. For a Relay connection (one with `after`, `nodes` and `pageInfo`), paging is set up too. Edit the query to pick the fields you want.
4. Fill in the **Variables**, as values or expressions such as `{{ inputs.ticket_id }}`.

```yaml
- id: ticket
  type: graphql.request
  api: helpdesk
  with:
    query: |
      query Ticket($id: ID!) { ticket(id: $id) { id subject } }
    variables: { id: "{{ inputs.ticket_id }}" }
```

A response with `errors` fails the step (`kind: graphql`). Tick **Keep going when it returns errors** (`allow_errors: true`) to keep the partial `data` and the `errors` instead, and check `{{ steps.ticket.output.errors }}` yourself.

Browse Operations calls the API each time you click it. If the API has introspection turned off, it says so, and you can still type the query.

When a client below the workflow's organization has its **own connection** to the API, a run for that client goes through the client's connection, and the client's schema can differ (a role-based schema, or another plan). The step then shows **Read Schema As**: pick the client, then Browse Operations reads the schema as that client's runs would see it, through its connection (or the step's **Connection**, found from the client up). It needs **workflow:write** in the client's organization. Autocomplete in the editor uses what you read until you close it. Only clients you can see are listed.

### Autocomplete of a GraphQL step's output

Once the schema has been read, later steps autocomplete what the query selects. Type `{{ steps.ticket.output.data.` and you're offered `ticket`, then `ticket.id` and `ticket.subject`, each with its GraphQL type. The names follow the query itself (aliases, fragments and all) as deep as it goes, stopping at lists: read a list's items with a loop or a filter such as `| map(attribute='id')`. Before the schema is read, only the query's top-level fields are offered. A paged step offers `output.items`.

What Browse Operations reads is kept in the server's memory for an hour, so opening the workflow again completes without calling the API. It's kept under the organization the workflow is in and the connection it was read through, and only used for that pair. Organizations sharing an API can see different schemas (per-client credentials, role-based schemas), so one client's schema never completes another's workflow, even through the same shared connection. It isn't saved anywhere, and runs never use it.

### Actions from a GraphQL API's operations

An OpenAPI integration has one action per endpoint. A GraphQL API can have one action per query and mutation too, so workflows can call them with **Integration action** steps (`integration.action`) and form fields can look things up with its queries:

1. On the API's page, under **GraphQL API**, click **Make Actions from Operations** (pick **Read through** first if the API's organization has several connections).
2. Huxley reads the schema through that connection and writes one operation per query and mutation into the API's document, as a new version. Each has the query **Browse Operations** would write, its arguments as typed inputs, and an output schema. Relay connections with an `after` argument page with `all_pages: true`.
3. The actions are listed below, with the same **Edit** (name, group, hide, pagination) as an OpenAPI integration's. Click **Refresh Actions** after the API changes, or **Remove Actions** to take them away.

```yaml
- id: ticket
  type: integration.action
  action: helpdesk/ticket        # <api key>/<operation>
  with: { id: "{{ inputs.ticket_id }}" }   # the variables
```

The call goes to the API's URL through the connection, as a GraphQL request step would: credentials, egress policy, persisted queries, and `errors` failing the step (`kind: graphql`). The output is the response body, `{ data, … }`. To set up paging for a query, use **Edit** and then **Try It** under Pagination (see [Set up paging for a list action](#set-up-paging-for-a-list-action)). Only the API's own organization's connections (and shared ones above it) are used to read the schema, never a client's below it, whose view could differ. You can also write operations into the document by hand:

```yaml
graphql:
  url: https://api.example.com/graphql
  operations:
    - key: ticket                  # optional: from the name
      description: One ticket
      query: "query Ticket($id: ID!) { ticket(id: $id) { id subject } }"
      variables: { id: "ID!" }     # the inputs, by GraphQL type
      # output: a JSON schema of the response; paginate: as on a step
```

Subscriptions can't be actions: use a subscription step (below).

### Subscriptions

A `graphql.request` step with `subscription` runs its query as a GraphQL subscription. It listens over a WebSocket and collects events until it has `events` (default 1, at most 1000) or `seconds` have passed (default 30, at most 120). Use it to wait for something to happen through a GraphQL API that announces it, such as a ticket being created or a job finishing:

```yaml
- id: wait
  type: graphql.request
  api: helpdesk
  with:
    query: "subscription($org: ID!) { ticketCreated(org: $org) { id subject } }"
    variables: { org: "{{ inputs.org }}" }
    subscription: { events: 1, seconds: 60 }
```

- **Output.** `{ events, count, ended, errors }`. `events` holds each event's `data`, so the first ticket here is `{{ steps.wait.output.events[0].ticketCreated }}`. `ended` says why it stopped: `events`, `time`, or `complete` when the server ended the subscription. When the time is up with fewer events, the step still succeeds with what it has, so check `count`.
- **Errors.** The server refusing the subscription fails the step (`kind: graphql`). So does an event with `errors`, unless `allow_errors` is set.
- **How it connects.** The step speaks graphql-transport-ws (the `graphql-ws` library's protocol) to the API's URL, or the step's own `url` (`ws://` and `wss://` work too). Servers that only speak the older subscriptions-transport-ws are refused with a message saying so.
- **Credentials and egress.** The connection's credentials go in the WebSocket handshake's headers. For servers that read them from the first message instead, pass `init` (for example `init: { authToken: "{{ secrets.token }}" }`). The handshake goes through the same egress policy, address rules and size limit as any request.
- **Limits.** Persisted queries don't apply, and the step can't also follow pages. A step that listens holds its run for up to `seconds`. For a stream of events that never ends, use a webhook or a scheduled workflow instead.
- **Try it in the editor.** Under the step's **Subscription** field, click **Try Subscription**. It runs the subscription now, the way the step would: through the API's connection (or to the step's own URL), with the egress policy. A try stops at 10 events or 15 seconds, whichever comes first, and shows what arrived and why it stopped. Give the **Variables for the try** as plain values. A try can't fill in expressions or secrets, so a step whose query, headers, URL or `init` use them is tried in a run instead. The query must contain only subscriptions, so a try never runs a query or a mutation. Trying calls the API with the connection's credentials, so it needs **workflow:write** in the workflow's organization.

## Add a database

Workflows can read from and write to your own databases: PostgreSQL, MySQL, MariaDB and Microsoft SQL Server, including Amazon RDS, Amazon Aurora, Azure SQL Database and Azure Database for PostgreSQL or MySQL; Redis and Valkey caches, including Amazon ElastiCache and MemoryDB and Azure Cache for Redis; MongoDB, including MongoDB Atlas, Amazon DocumentDB and Azure Cosmos DB for MongoDB; and the cloud document and key-value stores Azure Cosmos DB (for NoSQL), Amazon DynamoDB and Azure Table Storage. A database is an integration too, with connections holding its logins.

1. Click **Add Integration**, then **Add** under **Add a Database**.
2. Pick the **Engine** and type the **Host**, and the **Port** and **Database** if they aren't the defaults.
3. Choose **TLS**:
   - **Verify** (the default) encrypts the connection and checks the server's certificate and name. For a server whose certificate isn't from a public authority, such as Amazon RDS, paste its CA certificate (the RDS bundle, for example) under **CA Certificate**.
   - **Require** encrypts the connection without checking the certificate.
   - **Disable** doesn't encrypt it. Only use this on a private network.
4. Leave **Read Only** ticked unless workflows need to change data. A read-only database refuses **SQL Execute** steps and Redis commands that write, and runs queries in read-only transactions where the server supports it.
5. Type the **User Name** and **Password** of a database login, then click **Add Database**. For Redis, the **Database** is its number (0 if you leave it empty); leave the user name empty when the server only has a password, or tick **No Password** when it has none.

Instead of a password, PostgreSQL, MySQL, SQL Server and Redis can **Sign In With** a token made for each new connection (TLS must be on):

- **AWS IAM (RDS, Aurora)**, for PostgreSQL and MySQL: an IAM user's **Access Key ID** and **Secret Access Key** (for temporary keys, `secret:session-token`), and the **Database User** to sign in as (granted `rds_iam` on PostgreSQL, or created `IDENTIFIED WITH AWSAuthenticationPlugin` on MySQL). The key needs `rds-db:connect` for that user. Give a **Role ARN** to assume a role with the key instead. The region comes from the host (`*.us-east-1.rds.amazonaws.com`); for another host name, such as an RDS Proxy's custom name, set the connection's `region`.
- **Microsoft Entra App**: the app's **Tenant ID**, **Client ID** and **Client Secret**. On Azure SQL, add the app as a database user (`CREATE USER [app-name] FROM EXTERNAL PROVIDER`). On Azure Database for PostgreSQL or MySQL, the **Database User** is the role made for the app. On Azure Cache for Redis, it's the app's object (principal) ID, as the cache's data access policy names it; Huxley reconnects before the token expires.

#### Signing in as the Huxley server

On a self-hosted server that runs with a cloud identity of its own, a connection can sign in with it instead of stored keys (ADR-155):

- **AWS:** the server's role (an EC2 instance profile, an ECS task role, EKS IRSA or Pod Identity), for DynamoDB and **AWS IAM** sign-ins. A **Role ARN** is assumed with it.
- **Azure:** the server's managed identity (a VM's, App Service's, or AKS workload identity), for **Microsoft Entra** sign-ins. Give the identity the database role an Entra app would need.

It's off unless whoever runs Huxley turns it on (`HUXLEY_ENGINE__DATABASE_IDENTITY__AWS` or `__AZURE`) and lists the organizations that may use it (`HUXLEY_ENGINE__DATABASE_IDENTITY__ORGS`; see [Configuration](configuration.md#workflows)). Then, on a connection owned by a listed organization, set `identity` to `server` and leave the user name and password empty. Organizations below can use it through that connection when it's shared with them. A connection that another organization owns, even one below, is refused (`kind: connection`) unless that organization is listed too. Each use is recorded in the audit log as `database.server_identity_used`, once an hour per connection and organization.

For a cloud store, the **Endpoint Host** is the account's or region's endpoint:

- **Azure Cosmos DB**: `acme.documents.azure.com`, and the **Database** the containers are in. Sign in with the **Account Key** (a read-only key for a read-only database), or a **Microsoft Entra App**: its **Tenant ID**, **Client ID** and **Client Secret**, with a Cosmos DB data role on the account.
- **Amazon DynamoDB**: `dynamodb.us-east-1.amazonaws.com` (the region comes from the host; type a **Region** for another endpoint), with an IAM user's **Access Key ID** and **Secret Access Key** (for temporary credentials, `secret:session-token`). Give the user only the DynamoDB actions and tables workflows need, or give a **Role ARN** (and, on the connection, an `external_id` if the role's trust policy asks for one) to assume a role with the key through STS, as Amazon Bedrock connections do.
- **Azure Table Storage**: `acme.table.core.windows.net` (or a Cosmos DB for Table account's endpoint), with the **Account Key**, a **SAS Token** (for the table service, with the permissions workflows need), or a **Microsoft Entra App** with a Storage Table Data role.

For an emulator (the Cosmos DB emulator, DynamoDB Local or Azurite) on your network, set **TLS** to **Disable**: it's then reached over `http://`.

The login goes in a connection shared with the organizations below. To give a client its own login (or its own server), add a connection on the database's page: it can override the URL, such as `postgres://db.client.example:5432/erp`, and the TLS settings. Give the login only the rights workflows need: a login that can only read is the real guarantee that nothing changes.

On the database's page, **Test Connection** signs in through a connection and shows the server's version, or why it failed.

Huxley connects from its own server, under the same outbound rules as HTTP steps: a database on a private network needs your administrator to allow its address under `engine.egress.private_hosts`. For a database on a client's network, which your server can't reach, route the connection through a Huxley Agent there instead (below).

### Reach a database through a Huxley Agent

A connection can reach its database **through a device with the Huxley Agent** on the client's network. The device opens the connection on its network and copies bytes. Huxley keeps the database's login, so the device never sees it. With TLS on, the device sees only ciphertext, because TLS runs from Huxley to the database. This works for every kind of database: SQL (including Azure SQL and Amazon RDS behind a private link), Redis, MongoDB replica sets, and cloud stores behind private endpoints (Cosmos DB, DynamoDB, Table Storage).

1. On the device, turn tunnels on and list the databases it may reach for Huxley: see [Databases on a client's network: tunnels](agents.md#databases-on-a-clients-network-tunnels).
2. On the database's page, add or edit the client's connection and set its URL to the database **as the device reaches it**: an internal name such as `postgres://sql.acme.local:5432/erp`, or a LAN address. For a MongoDB replica set, list the members in a `mongodb://` URL: `mongodb+srv://` looks them up in the Huxley server's DNS, which doesn't know the client's names.
3. Pick the connection's **Route** (the `via` setting): **Direct**, an **Agent** (the devices with tunnels you can see, from **Settings → Huxley Agent → Tunnels**) or a **Site**. Through the API, `via` takes:
   - `agent:<device ID>`: through that device.
   - `site:<site ID>`: through the devices at that CRM site that have tunnels, the most recently seen first. If one is offline, switched off or busy, or its allowlist refuses the database, the next one is tried. Use this for failover.
   
   The device must belong to the connection's organization, or be shared with it (see [Share a device](agents.md#share-a-device-with-organizations-below-its-own)). A site must be the connection's organization's or above it, and only its devices shared with the connection's organization are used. Changing `via` needs `connection:manage` at the connection's organization and `agent:read` at the device's or site's. It's in the audit log with the connection's other changes.
4. Set **TLS** to **Verify** (on the database or the connection). A routed connection needs it: a device always sits on the path, and with **Require** Huxley would accept any certificate, so a compromised device could read the database login. If the database can't present a certificate Huxley can check, you can set the connection's `allow_unverified_tls_over_tunnel` to `true` to accept that. Setting or clearing it is in the audit log (`connection.tunnel_opt_out_set`), it's recorded with every tunnel, and the connection shows a warning.
5. **Test Connection** goes through the device too.

A routed connection isn't checked against `engine.egress`: the device's allowlist decides what it may reach. Each tunnel is in the audit log (`tunnel.opened`, `tunnel.closed`, with `for: database`) with the run, step, connection, device, target, bytes and duration. Pooled sessions are kept per route and per device. Each pooled session holds a tunnel open, and a MongoDB client holds two monitoring connections per replica set member as well as its pool, so give the device a `max_tunnels` that covers them. Every statement pays a few more round trips, so steps that run many small statements are slower through a device than directly.

### Use a database in a workflow

1. In the workflow editor, add an **SQL Query** step (to read) or an **SQL Execute** step (to insert, update or delete).
2. Pick the **Database**, and the **Connection** if it has more than one (the nearest one to the run's organization is used otherwise).
3. Type the **SQL**. It's fixed text: put each value in **Parameters** instead, and refer to it with the engine's placeholders: `$1`, `$2` for PostgreSQL, `?` for MySQL and MariaDB, `@P1`, `@P2` for SQL Server. Parameters are a list, in order, and each can be an expression:

   ```yaml
   - id: find_customer
     type: sql.query
     database: erp
     sql: SELECT id, name, balance FROM customers WHERE email = $1 AND active = $2
     params: ["{{ trigger.email }}", true]
   ```

   Huxley sends parameters separately from the SQL, so a value can never change what the statement does. That's why `{{ }}` isn't allowed in the SQL itself.
4. Use the result in later steps: `{{ steps.find_customer.output.rows[0].name }}`, or `output.row_count`. An SQL Execute step gives `output.rows_affected`.

For Redis, add a **Redis Command** step, pick the **Database** and the **Command** (such as `GET`, `SET`, `HGETALL`, `INCR` or `EXPIRE`), and give its **Arguments** as a list. Each argument is sent to Redis as one value, so an expression can't add another command:

```yaml
- id: seen
  type: redis.command
  database: cache
  command: SET
  args: ["ticket:{{ trigger.ticket.id }}", "1", "NX", "EX", 3600]
```

The reply is `{{ steps.seen.output.result }}`: here `OK`, or nothing (`null`) when the key was already set.

For MongoDB or a cloud store, add a **Find Documents**, **Get a Document**, **Insert Documents**, **Update Documents** or **Delete Documents** step, pick the **Database** and type the **Collection** (the MongoDB collection, the Cosmos DB container or the table). Filters, keys, documents and updates are JSON objects whose values can be expressions; Huxley sends them as data, never as part of a query's text:

```yaml
- id: customer
  type: nosql.find
  database: crm
  collection: customers
  with:
    filter: { tenant: acme, email: "{{ trigger.email }}" }
    projection: { name: 1, plan: 1 }
    limit: 1
- id: touch
  type: nosql.update
  database: crm
  collection: customers
  with:
    key: { id: "{{ steps.customer.output.documents[0].id }}", tenant: acme }
    update: { $set: { last_ticket: "{{ trigger.ticket.id }}" }, $inc: { tickets: 1 } }
```

A find gives `output.documents` (and `count`, `truncated`), a get `output.document` (or `null`), an insert `output.inserted_id` (or `inserted_ids`), an update `output.matched` and `modified`, and a delete `output.deleted`.

## Add an AI provider

AI providers (Anthropic, OpenAI, Azure OpenAI, Google Gemini, Voyage AI, or an OpenAI-compatible server) are integrations too. Click **Add Integration**, then **Add** under **Add an AI Provider**, pick the provider and paste its API key. The key goes in a connection, like any other integration's credentials; add more connections for clients with keys of their own. An AI provider has no actions: AI steps and the features in **Settings → AI** use it. See [Add an AI provider](ai.md#add-an-ai-provider).

## Add storage (S3 or Azure Blob)

Buckets in Amazon S3 or a service that speaks its API (MinIO, Wasabi, Cloudflare R2, Backblaze B2, DigitalOcean Spaces, Google Cloud Storage, …) and containers in Azure Blob Storage are integrations too. Workflows list, read, write, copy and delete their objects, and make time-limited links to them, with the **Storage** steps (`storage.list`, `storage.get`, `storage.put`, `storage.head`, `storage.delete`, `storage.copy`, `storage.presign`; see [Storage steps](workflows.md#storage)). The keys go in connections, like any other integration's credentials, and can be shared with the organizations below or set per client.

1. On **Integrations**, click **Add Integration**, then **Add** under **Add Storage**.
2. Pick the **Provider**: **Amazon S3 or S3-compatible**, or **Azure Blob Storage**.
3. For S3, leave **Endpoint URL** empty for AWS and give the **Region**; for another service, give its S3 endpoint (the region defaults to `us-east-1`; R2 uses `auto`). Tick **Bucket in the path** for services that need path-style requests, such as MinIO. For Google Cloud Storage, see [below](#google-cloud-storage). For Azure, give the **Storage Account**, and a **Blob Endpoint** only for another cloud, a private endpoint or Azurite.
4. Optionally give a **Default Bucket** (container), used by steps that don't name one.
5. Under **Credentials**, paste the keys (or choose **Later** and add a connection on its page, which is also where Entra ID apps go), then click **Add Storage**.

The integration's page shows its provider, endpoint and default bucket, and its connections. The same integration can come from a short document, imported like a spec (**Import an API**) or kept in git:

```yaml
storage:
  provider: s3                 # s3 or azure_blob
  title: Client Backups
  url: https://s3.eu-central-1.wasabisys.com   # S3: the endpoint; leave it out for AWS
  region: eu-central-1         # S3: the region (required for AWS; default us-east-1 otherwise)
  path_style: true             # S3: bucket in the path (default with a url) or the host name
  bucket: acme-backups         # optional: the bucket steps use when they don't name one
```

```yaml
storage:
  provider: azure_blob
  account: contosoreports      # the storage account; the URL is https://<account>.blob.core.windows.net
  url: https://contosoreports.blob.core.usgovcloudapi.net   # optional: another cloud, a private endpoint, Azurite
  bucket: reports              # optional: the default container
```

Its connections ([add more](#connect-an-integration) for clients with keys of their own):

| Provider | Authentication | Fields |
|---|---|---|
| S3 | **Access key** | **Access Key ID** and **Secret Access Key** of an IAM user (or the service's equivalent). Requests are signed (Signature Version 4); the secret is never sent. |
| Azure | **Account key** | The storage account's **Key** (Shared Key). |
| Azure | **SAS token** | A SAS token for the account or container (the query string, starting `sv=`). |
| Azure | **Entra ID app** | An app registration's **Client ID** and **Client secret**, and the directory's **tenant**. Give the app a *Storage Blob Data* role on the account, and **Storage Blob Delegator** too if workflows make links (`storage.presign`). |

Presigned links work with account key and Entra ID app connections, not SAS token connections.

### Google Cloud Storage

Cloud Storage speaks the S3 API with HMAC keys, so add it as **Amazon S3 or S3-compatible**:

1. In the Google Cloud console, open **Cloud Storage → Settings → Interoperability** and create an HMAC key for a service account that has access to the bucket.
2. Add storage with **Endpoint URL** `https://storage.googleapis.com`, **Region** `auto`, and **Bucket in the path** ticked.
3. Paste the HMAC key's **Access key** as the **Access Key ID** and its **Secret** as the **Secret Access Key**.

```yaml
storage:
  provider: s3
  title: Client Archive (GCS)
  url: https://storage.googleapis.com
  region: auto
  path_style: true
  bucket: acme-archive
```

All the storage steps work, including links (`storage.presign`) and large uploads (`from_url`).

A storage service on your own network (a MinIO server, Azurite) is only reachable if the operator allows private addresses for workflows (`HUXLEY_ENGINE__EGRESS__ALLOW_PRIVATE` or `PRIVATE_HOSTS`; see [Configuration](configuration.md)).

## Connect an integration

An integration does nothing until it has a connection.

1. Open the integration's page (**Engine → Integrations**, click the row, then **Manage**).
2. Under **Connections**, fill in:
   - **Connection name:** anything that tells your connections apart. Huxley makes the connection's key from it; the key doesn't change, and the connection's page shows it. Packs don't need it to match: you choose the connection a pack uses in **Settings → Packs** (see [Connections a pack needs](packs.md#connections-a-pack-needs)).
   - **Organization:** who the connection belongs to.
   - **Authentication:** how it signs in, when the API offers more than one way. Huxley then asks for exactly the fields that way needs, such as an API key, or a client ID and secret.
   - Any **server variables** the API has, such as a tenant, region or host name.
   - **Base URL:** optional. Use it to point at a different server than the spec's, such as a sandbox.
3. Tick **Share with the organizations below** if clients should use this connection rather than their own.
4. Click **Create Connection**.

<Screenshot alt="An integration's page, Connections card: one connection listed with a Shared badge and a Connected status, and below it the new connection form with Connection name, Organization, Authentication, Client ID, Client secret, tenant and Base URL fields, the Share with the organizations below tickbox and the Create Connection button" />

### Sign in a connection

Some APIs use OAuth sign-in, where a person signs in at the vendor and approves Huxley's access. Those connections start as **Needs sign-in**:

1. On the integration's page, under **Connections**, click **Sign In** beside the connection.
2. Sign in at the vendor and approve the access.
3. You come back to Huxley and the connection shows as connected.

If the vendor later revokes the access, the connection goes back to **Needs sign-in** with the reason, and someone signs it in again.

::: tip
For OAuth sign-in, register the **Redirect URI** shown at the top of **Connections** in the vendor's app settings: click **Copy Redirect URI**. It's `<your Huxley address>/integrations/oauth/callback`. Your server administrator must have set `auth.public_url` for this to work.
:::

### Choose a tenant

Some sign-ins reach several tenants, such as the organisations of a Xero login. For those, the connection shows which one it works in:

1. Sign the connection in.
2. Click **Choose** (for example **Choose Xero Organisation**) under the connection, pick one from the list the vendor sends, and click **Save**.

Calls through the connection then work in that tenant. Click **Change** to switch.

### Change or remove a connection

To change a connection, such as replacing an expired client secret or API key:

1. On the integration's page, click **Edit** beside the connection (or click its name).
2. Under **Settings and Credentials**, change what you need: **Connection name**, **Authentication**, the scheme's fields, the server variables, **Base URL** and **Share with the organizations below**.
3. Secret fields (such as **Client secret**, **API key** or **Password**) are never shown. Each says whether it's **Set**. Type a new value to replace it, or leave it empty to keep the stored one.
4. Click **Save Changes**.

The connection keeps its key and ID, so workflows that use it carry on with the new credentials. Changing **Authentication** clears the stored secrets, so enter the new scheme's secrets in the same save. If the integration verifies its events with a secret field, **Event secret** works the same way. The audit log records the change and which secrets were replaced, never their values. You need permission to manage connections (`connection:manage`); without it, the card only shows the settings.

Click **Delete** beside a connection to remove it. Workflows that used it then fail with a connection error until there's another one they can use.

## Tidy up the actions

Vendor specs are written for programmers. Under **Actions** on the integration's page you can make the action picker easier for your team:

1. Click **Edit** under an action.
2. Change its **Name**, **Group** or **Description**, or tick **Hide it from the action picker (workflows using it keep working)**.
3. Click **Save**.

Your changes are kept apart from the vendor's spec (they're called the integration's **overlay**), so they survive updates to newer specs. Workflows call actions by their key, not their name, so nothing you change here breaks them.

### Set up paging for a list action

Many APIs return long lists a page at a time. Tell Huxley how an action pages and workflows can collect every page for you:

1. Click **Edit** under the action and find **Pagination**.
2. Click **Detect** to have Huxley guess from the spec. Or, for an action that reads data, choose a **Connection**, give any required **Inputs** as JSON, and click **Try It**: Huxley makes one real call and looks at the answer. Try It works for actions that only read: a GET, or a GraphQL API's query. A query is sent as a workflow would send it, with persisted queries when they're on, and Huxley looks for a Relay `pageInfo` under `data`; the cursor goes in the `after` variable, or the operation's own cursor variable.
3. Huxley shows its guess and why. Check the **Style** and **Items** fields, adjust them, and click **Save**. Nothing changes until you save.

Huxley's integration packs already have their paging set. See [Paging styles](#paging-styles) for what each style means.

### Limit how fast workflows call it

Under **Rate Limit**, set **Calls** and **Per seconds** (for example, 60 calls per 60 seconds) and click **Save**. Huxley then holds calls back to stay under the vendor's limit, across all of its workers, instead of letting them fail. Leave both empty for no limit.

## Update an integration

Vendors change their APIs. To move to a newer spec:

1. Open the integration's page and go to **Versions**.
2. Under **Import a newer spec**, choose the file or paste it into **Or paste the newer spec**, and click **Review Changes**.
3. Read the review. **Nothing changes until you apply it.** It lists:
   - **Removed actions** and other breaking changes, in red;
   - **Workflows this would break**, with each affected step, linked so you can fix them;
   - **Renamed actions**: workflows using the old name keep working;
   - **Changed actions**, **New actions**, and changes to **Authentication and servers**.
4. Click **Apply as a New Version**, or **Cancel**.

If someone else changed the integration after you started the review, applying is refused: review it again.

To go back, click **Make Current** beside an earlier version under **Versions**. Integrations installed from a pack are updated by installing the pack's newer version instead; see [Upgrade a pack](packs.md#upgrade-a-pack).

<Screenshot alt="An integration's Review the update card: 'Compared with version 2', a red Workflows this would break list naming one workflow and step, a Renamed actions list, a New actions list, and the Apply as a New Version and Cancel buttons" />

## Receive events from another system

Some systems can tell Huxley when something happens, such as a device going offline or a ticket changing. This uses a **webhook**: the other system calls a web address (URL) Huxley gives it. It works for integrations that **declare their events** (see [Declaring events](pack-authoring.md#declaring-events)). Workflows react with an `integration_event` trigger.

### Give the vendor your URL

1. Open the integration's page and click the connection's name under **Connections**.
2. Choose **Setup**.
3. Under **Inbound URL**, click **Copy URL** and paste it into the vendor's webhook or callback settings.
4. If the card shows a secret Huxley generated, click **Show Secret** and copy it into the vendor's settings too. Each view is recorded in the audit log.

Some integrations subscribe for you: the card then says "Huxley registers this URL with the vendor while a published workflow uses these events", and **Subscriptions** shows what's registered, with any error from the vendor. There's nothing to paste. When a subscription stops working (it's still retried), `integration.subscription_failed` is raised once (`connectionId`, `subscriptionId`, `scope`, `eventTypes`, `error`, `renewing`), for a workflow to tell someone.

**Event Types** lists the events the integration sends.

### See what arrived

Choose **Events** on the connection's page. **Received Events** lists them, newest first. Filter by **Type** and **Status** and click **Apply Filters**:

- **Pending:** received and about to be handed to workflows (normally for a second at most).
- **Dispatched:** handed to the workflows that wanted it; it shows the runs it started.
- **Unhandled:** no workflow wanted it. Check the trigger's event type and filter.
- **Refused:** it failed the security check, so it never reached a workflow.

Click an event to see its **Payload**, its **Headers** and the runs it started. **Replay Event** hands it to workflows again, including ones published since; you need to **start runs** (`workflow:run`) in the connection's organization for this. Refused events can't be replayed.

<Screenshot alt="A connection's page on the Events tab: the Type and Status filters, the Received events list with Dispatched, Unhandled and Refused badges, and an opened event showing Received, Verification: Verified, Runs with one linked run, the Replay Event button and the Payload" />

## Use an integration in a workflow

In the [workflow editor](workflows.md), add an **Integration action** step, pick the **Integration**, then one of its actions under **Action**. For an integration with many actions, type in **Search actions** to narrow the list. Picking another integration clears an action that isn't one of its own. A **Poll** trigger's **List action** is picked the same way. Huxley shows the action's inputs as fields. The step uses the connection you name, or else the nearest one it can find: the run's organization's own connection first, then shared ones from organizations above it.

<Video title="Connecting an integration and using it in a workflow" summary="60–90s: add Microsoft Graph from the catalog, review and install the pack, create a connection with a client ID and secret, then add a List users integration action step to a workflow and test-run it" />

## Common integrations

Huxley's integration packs, in the community registry:

- **Microsoft Graph** (`msgraph`), for Microsoft 365, Entra ID and Intune: users (list, get, create, update, delete, revoke sign-in sessions, group memberships), licences, groups and members, mail (send, and read, update and delete messages), calendar events and free/busy time, Intune managed devices, and security posture (MFA registration, conditional access, security defaults) for compliance tests. From version 1.6.0 it also declares events (users created, changed or deleted, and groups changed), and subscribes to them for you (see [Receive events from another system](#receive-events-from-another-system)).
- **Slack** (`slack`): post a message and list channels.
- **ConnectWise Automate** (`cwautomate`): see [ConnectWise Automate](cwautomate.md).
- **ConnectWise Manage** (`cwmanage`), for ConnectWise PSA's tickets, companies, contacts, configurations and time entries, with events when they change: see [ConnectWise Manage](cwmanage.md).
- **ImmyBot** (`immybot`): see [ImmyBot](immybot.md).
- **UniFi Network** (`unifi`) and **Cisco Meraki Dashboard** (`meraki`): sites, networks, devices and clients, imported into network discovery (see [Imports](discovery.md#imports)).
- **QuickBooks Online** and **Xero**: see [QuickBooks Online](quickbooks.md) and [Xero](xero.md).

### Connect Microsoft Graph

1. In the tenant's Entra admin center, register an app and add a client secret.
2. Grant it **application** permissions for what your workflows do, such as `User.ReadWrite.All`, `Group.ReadWrite.All`, `Organization.Read.All` and `Mail.Send`, and grant admin consent.
3. In Huxley, create a connection on the **Microsoft Graph** integration with the **app** authentication scheme: the app's **Client ID** and **Client secret**, and the **tenant** (the tenant ID, or a domain such as `contoso.onmicrosoft.com`). Leave **Scopes** empty.

To react to changes in the tenant, publish a workflow with an `integration_event` trigger on the connection, for example `users.updated`. Huxley subscribes with Graph and renews the subscription before it expires. The app needs read permission on what it watches (`User.Read.All` for users, `Group.Read.All` for groups).

**For many client tenants (GDAP):** create **one shared connection at your MSP** using your partner multi-tenant app, with its tenant set to `{{ vars.m365_tenant }}`. Then give each client organization a [variable](workflows.md) called `m365_tenant` holding its tenant. A run in a client's organization then gets a token for that client's tenant. This works only for client-credentials connections like this one.

### Connect Slack

Create a Slack app, give its bot token the `chat:write` scope, install it to your workspace, and create a connection with the bot token (`xoxb-…`). Invite the bot to each channel it posts in. Slack answers "OK" even when a call fails, so check `ok` in the step's output.

## Technical details

The rest of this page is reference material for automation builders.

### What gets imported

- **Formats:** OpenAPI 3.0 and 3.1, and Swagger 2.0, as JSON or YAML; up to 20 MB and 5,000 operations.
- **Servers:** base URLs, with any `{variables}` such as a tenant or region. Connections fill these in.
- **Authentication:** API keys (header, query or cookie), HTTP basic, bearer tokens, OAuth 2.0 authorization code and client credentials, OpenID Connect, and token exchange (below).
- **Actions,** one per operation:
  - **Key:** the operation id, or `<method>_<path>` when there is none.
  - **Name and group:** from the summary and the first tag.
  - **Inputs:** one schema. Each parameter appears by name and the request body as `body`. `Authorization`, `Content-Type` and `Accept` headers are left out; the connection and the body type supply them.
  - **Output:** the schema of the first successful JSON response.

**Import notes.** When the importer can work around a mistake in the spec, it does, and lists it with a pointer into the spec: a repeated operation id gets a numbered key; an undeclared path placeholder is added as a text input; a dangling or external `$ref`, or an unsupported auth type (OAuth 2.0 implicit or password, HTTP digest), is skipped. Only a file that isn't JSON or YAML, isn't OpenAPI or Swagger, or is over the limits is refused.

**Updates.** A review flags as breaking: an action removed; a changed method or path; an input removed, made required, or given a different type; a changed request body type; an auth scheme removed or changed. An action the vendor renamed (same method and path, new operation id) is a rename, not a break: applying records an alias, so steps using the old key keep working, including after later renames. Every version keeps the spec as given. The next import after a rollback still gets a new version number.

### Connections and credentials

| Auth scheme | Settings | Secrets |
|---|---|---|
| API key | | `key` |
| HTTP basic | `username` | `password` |
| Bearer token | | `token` |
| OAuth 2.0, OpenID Connect | `client_id`, `scopes` | `client_secret` |
| Token exchange | what the spec's `x-huxley-token-exchange` names | the fields it marks secret |

Any scheme can also send headers from plain settings with `x-huxley-headers`, such as ConnectWise Manage's `client_id` in a `clientId` header. Those settings are required (see [Headers from the connection](pack-authoring.md#headers-from-the-connection)).

- An integration must belong to the connection's organization or one above it.
- Secrets are encrypted with the organization's data key and never returned. When you update a connection through the API, secrets you leave out keep their value; switching auth scheme clears them. The audit log records which secrets changed, never their values.
- **Base URL:** the spec's first server URL, with `{variables}` filled from the connection. A connection's own base URL overrides it. Auth URLs and the spec's OAuth scopes can use server variables too (`https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token`, `https://{instance}.immy.bot/.default`). Server variable values may only contain letters, digits, dots, hyphens and underscores.
- **OAuth 2.0 client credentials:** a token is fetched when needed and reused until a minute before it expires.
- **OAuth 2.0 authorization code:** the sign-in uses PKCE (S256) and a single-use `state` that only the person who started it can complete, within ten minutes. Tokens are encrypted, kept apart from the credentials you entered, and refreshed before they expire; a rotated refresh token is kept.
- Each connection fetches or refreshes one token at a time, so concurrent steps don't compete. Token requests follow the same outbound rules as HTTP steps (`HUXLEY_ENGINE__EGRESS__*`; see [Configuration](configuration.md)).

**Token exchange.** Some APIs, such as ConnectWise Automate's, have you post a user name and password to a login URL and get a bearer token back. A spec describes that with `x-huxley-token-exchange` on a security scheme:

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

The connection asks for exactly the fields named, logs in when it needs a token, reuses it until a minute before it expires, and sends it as `Authorization: Bearer …` with the listed headers. A refused login fails the step with the API's message.

### Calling actions

```yaml
- id: open
  type: integration.action
  action: tickets/listTickets         # <integration key>/<action key>
  with: { status: open }              # parameters by name; the request body as `body`
- id: create
  type: integration.action
  action: tickets/createTicket
  connection: contoso                 # optional: a connection's key (or a pack's alias)
  with:
    body: { subject: "{{ inputs.subject }}" }
```

- **Integration:** found by key in the run's organization, or the nearest organization above it that has one.
- **Version:** a run uses the version that was current when it started, so an update mid-run can't change what it calls.
- **Connection:** the one named, or else the run's organization's own first, then **shared** ones from organizations above. In a workflow a pack installed, a name the pack declares is resolved through the connection chosen for the install (see [Connections a pack needs](packs.md#connections-a-pack-needs)). If none fits, the step fails with `kind: connection`.
- **Inputs** are checked against the action's schema before anything is sent; a mismatch fails with `kind: inputs`.
- The request is sent like an `http.request` step: the same outbound rules, response size limit, error kinds and retries apply. The output is the response body. JSON, form-encoded and text bodies are supported; multipart isn't yet.

### Calling MCP servers

An MCP server's versions have the source format `mcp` and no actions; `integration.action` can't call them. A new session starts with `initialize` (protocol version `2025-06-18`; servers may answer `2025-11-25`, `2025-03-26` or `2024-11-05`) and `notifications/initialized`. When the server gives the session an id, Huxley keeps it open and reuses it for later calls (ADR-141), so a call is one request instead of four. A session is only reused for the same connection, the same organization (a shared connection still gets one per organization) and the same credentials, by one call at a time. Unused sessions are ended after five minutes; if the server has forgotten one, Huxley opens a new one and sends the call again. Answers may be plain JSON or an event stream. Every request goes through the same address rules, redirect checks and size limit as `http.request`, with the connection's credentials as headers. OAuth sign-ins and token requests also send `resource` with the server's address (RFC 8707). **Find Sign-In Settings** reads the server's protected resource metadata (RFC 9728) and its authorization server's metadata (RFC 8414), and a connection without a client ID uses Huxley's client ID metadata document where the server accepts one, else registers a client (RFC 7591) on its first sign-in; the registered client's secret and registration access token are sealed like the connection's other secrets, and a replaced or deleted connection's client is deleted at the server where it allows that (RFC 7592), best effort (ADR-141). Tool lists are fetched with `tools/list` and kept per connection for the editor; runs never use the kept list.

### Calling GraphQL APIs

A GraphQL API's versions have the source format `graphql`, and actions only for the `operations` in its document: each is a POST of its query to the API's URL with the step's inputs as `variables`, sent like a `graphql.request` step's (persisted queries, `errors` failing it); a query counts as read-only for lookups. A `graphql.request` step with `api` finds the integration from the run's organization up and a connection as `integration.action` does (failing with `kind: connection` if none fits). It sends the query as a POST to the integration's URL with the connection's credentials as headers, replacing any of the same name in `with.headers`; a step with `api` can't also give `with.url`. The request then goes through the same address rules, redirect checks, size limit and retries as `http.request`, and so does each Relay page. With persisted queries on, each request is sent first with only `extensions.persistedQuery` (`{version: 1, sha256Hash}`) and again with the query when the answer's errors say `PersistedQueryNotFound` or `PersistedQueryNotSupported` (or their `PERSISTED_QUERY_…` codes). **Test Connection** (`POST /api/v1/integrations/graphql/test`) sends `{ __typename }` the same way. Introspection (**Browse Operations**, `GET /api/v1/integrations/graphql/schema`) uses the standard introspection query through the same rules, with a size limit of at least 8 MiB, and needs `workflow:write` in the organization. What it reads is kept in memory for an hour under the organization and connection (`cachedOnly=true` reads only that), for autocomplete; never in the database, and never for runs. A workflow naming an API that isn't there, or isn't a GraphQL API, gets a problem on its `api` when saved. A connection with `via` (ADR-162) sends all of this through its route instead: a SOCKS5 proxy on `127.0.0.1` for that call or step, into tunnels checked as a database's are, with no redirects and outside the address rules. Its URL must be `https` (or `wss`) unless it has `allow_http_over_tunnel`, checked on every call; a tunnel that doesn't open fails with `kind: route` and the same codes as a database step (`bad_request` for a URL that isn't `https`).

### Calling storage

A storage integration's versions have the source format `storage` and no actions. Its definition says which provider it is (`storage.provider`), its region and path style (S3), its account (Azure) and its default bucket. The `storage.*` steps call it over the services' REST APIs (S3 `ListObjectsV2`, `GetObject`, `PutObject`, `HeadObject`, `DeleteObject`, `CopyObject`, and the multipart upload calls; Azure List Blobs, Get Blob, Put Blob, Put Block, Put Block List, Get Blob Properties, Delete Blob, Copy Blob, version `2023-11-03`), through the same address rules and redirect checks as `http.request`.

- **S3** requests are signed with AWS Signature Version 4 for the document's region and the `s3` service, with the payload's SHA-256. Presigned links are signed in the query string.
- **Azure** requests are signed with Shared Key (account key connections), carry the SAS token in the URL (SAS connections), or send an Entra ID token for `https://storage.azure.com/.default` fetched with the client credentials (and reused until a minute before it expires). Presigned links are service SAS URLs signed with the account key, or user delegation SAS URLs for Entra ID connections: Huxley asks for a user delegation key for each link, valid until the link expires.
- Keys are percent-encoded per segment; `.` and `..` segments are refused.
- Objects are read and written whole, at most 25 MiB a step (reads 5 MiB unless the step says `max_bytes`). `storage.put` with `from_url` streams the download in parts of 8 MiB or more instead, up to `HUXLEY_ENGINE__EGRESS__MAX_TRANSFER_BYTES` (5 GiB by default). An S3 multipart upload that fails is aborted. Azure discards blocks that are never committed.
- The editor's bucket picker calls S3 `ListBuckets` or Azure List Containers with the connection (`GET /api/v1/integrations/storage/buckets`, which needs `workflow:write`).
- Failures carry `status` and the service's error `code`, never the request's URL or headers (a SAS token is in the URL). See [Storage steps](workflows.md#storage) for the kinds.

### Querying databases

A database's versions have the source format `database`, a `database` profile and no actions (ADR-143). The profile says the `engine` (`postgres`, `mysql` or `mssql`), `tls` (`verify`, `require` or `disable`) and `tlsCa`, `readOnly`, `maxRows` (default 1000, at most 10000) and `statementTimeout` (seconds, default 30, at most 600). Its URL is `postgres://host:5432/db`, `mysql://host:3306/db` or `mssql://host:1433/db` (`postgresql`, `mariadb` and `sqlserver` work too), never with credentials in it. Connections use the `login` scheme: `username` as a setting and `password` as a secret; their optional `tls_mode` and `tls_ca` settings override the profile's. For a token sign-in, `auth` is `iam` or `entra`, with `db_user`, `tenant` (and `authority`, for national clouds), `role_arn`, `external_id` and `region` as they apply (ADR-143).

- **Addresses:** the host is resolved and checked against the egress policy before connecting, and the driver connects to the checked address (TLS still checks the host name), so a name can't be re-pointed at a forbidden address in between. Azure SQL redirects are checked the same way.
- **Pools:** idle connections are kept for a minute and reused, at most four per connection and organization, keyed by the connection, the organization the run is for, and a hash of the URL, login and TLS settings. Two organizations, or two connections, never share a database session. A connection is dropped rather than reused after a failure that may have left it in a bad state.
- **Statements:** each step runs in its own transaction, committed when it succeeds and rolled back when it fails. PostgreSQL uses `SET LOCAL statement_timeout` and, when read only, `BEGIN READ ONLY`; MySQL and MariaDB use `max_execution_time` (or `max_statement_time`) and `START TRANSACTION READ ONLY`. SQL Server has no read-only transactions: a read-only database's queries run in a transaction that's always rolled back, which doesn't stop everything (such as a procedure that commits on its own), so use a read-only login. The client also gives up after the statement timeout. A step's `timeout` lowers it.
- **Parameters:** PostgreSQL parameters are converted to the types the server expects (numbers, booleans, text, UUIDs, dates and times, JSON, arrays); MySQL and SQL Server get JSON numbers, booleans and text as they are, objects and lists as JSON text, and `null` as NULL.
- **Results:** rows are objects by column name (a repeated name gets `_2`, `_3`); numbers, text, booleans and JSON as themselves, decimals as numbers when that's exact and as text otherwise (to keep their precision), dates and times as ISO 8601 text, binary data as base64. `columns` lists each column's `name` and `type`, and `unsupported` names columns of a type Huxley can't read yet (their values are `null`). Rows stop at the step's `max_rows`, the database's `maxRows`, or the instance's response size limit, whichever comes first; `truncated` says so.
- **Failures:** a step fails with `kind: database` (and the server's `code`, such as PostgreSQL's SQLSTATE or the MySQL or SQL Server error number) for an error in the SQL or the data, `read_only` for a write against a read-only database, `auth` for a rejected login, `connection` when the server can't be reached or TLS fails, `egress` when the address isn't allowed, and `timeout` when the statement took too long. Messages never include the password, the parameters or the rows.
- **Through an agent** (`via`, ADR-151), a tunnel that doesn't open fails with `kind: route` and a `code`: `offline` (the device isn't connected, or none of the site's are), `disabled` (tunnels switched off in Huxley or not in the device's config, or the device isn't active), `not_allowed` (the device's allowlist refused the target), `forbidden` (the device is another organization's and isn't shared with the step's), `bad_request` (the connection's TLS doesn't verify, or the request was malformed) or `busy` (too many tunnels open through the device). Retries skip `forbidden`, `not_allowed`, `disabled` and `bad_request`. What the device couldn't reach on its network is `connection` (`code: unreachable` or `dns`) or `timeout`, as for direct connections. Tunnel setup takes at most 15 seconds, and at most 16 tunnels are open through one device from the Huxley server at a time.
- **TLS:** Huxley uses its own TLS (rustls) with the public web roots, plus the CA you give. MySQL 8 logins using `caching_sha2_password` need TLS. SQL Server signs in with SQL logins or a Microsoft Entra app (`auth: entra`); Windows authentication isn't supported.

### Running Redis commands

`redis.command` runs one command from an allowlist of everyday reads and writes on strings, keys, hashes, lists, sets, sorted sets and streams, plus `PUBLISH` and `PING` (the full list is in ADR-143 and the editor's **Command** menu). Commands that administer the server, block, run scripts, walk every key or change the connection (`KEYS`, `FLUSHALL`, `CONFIG`, `EVAL`, `MULTI`, `SELECT`, `SUBSCRIBE`, `BLPOP`, …) can't run; use `SCAN` (with `COUNT` at most 1000) instead of `KEYS`. A read-only database only runs the commands that read.

- **Connecting:** Huxley's own client opens the socket to an address the egress policy allows, signs in with `HELLO 3` (`AUTH` and RESP2 on servers before Redis 6), names itself `Huxley`, and selects the URL's database number. The URL is `redis://host:6379/0`, or `rediss://` to always use TLS. The connection's user name and password are an ACL login; for a server with only a password, use the user name `default` (or leave it empty). TLS works as for SQL databases (rustls, the public roots or your CA).
- **Arguments** are sent as one array of bulk strings: text as it is, numbers and booleans as text (`true` is `1`), objects and lists as JSON. `null` fails the step.
- **Replies** become JSON: text as strings (or `{"base64": "…"}` when it isn't UTF-8), integers and doubles as numbers, nil as `null`, lists as lists, and maps and `HGETALL` as objects. A reply larger than the instance's response size limit fails the step with `kind: too_large`.
- **Redis Cluster:** give any node's address (or a cluster's configuration endpoint, such as ElastiCache's with cluster mode on). When the server says it's a cluster node, Huxley reads the slot map (`CLUSTER SLOTS`, kept a minute) and sends each command to the node that owns its key's hash slot, following `MOVED` and `ASK` redirects (at most five per step) when slots move. Every node is reached like the first: its address checked against the egress policy, TLS checked against the node's name (or, for a node given as an IP address, the URL's host name, as Azure Cache for Redis expects) and signed in with the same login. A login that may not run `CLUSTER` still works, through redirects only. Commands with more than one key (`MGET`, `MSET`, `DEL`, `RENAME`, …) need the keys in one slot: give them the same hash tag, such as `{customer:42}:name` and `{customer:42}:email`, or the step fails with `code: CROSSSLOT`. On a cluster, `SCAN` walks every master's keys in turn: its cursor looks like `5461:1234` (the node's first slot and its own cursor), so pass back the cursor the last step gave until it's `0` again; it needs a login that may run `CLUSTER SLOTS`. A cluster only has database 0.
- **Redis Sentinel:** give a Sentinel's address as the host (port 26379 by default) and the master's name as **Sentinel Master** (`database.redis.sentinel.master`), with any **Other Sentinels** (`nodes: ["host:port"]`). Huxley asks the Sentinels in turn where the master is (`SENTINEL GET-MASTER-ADDR-BY-NAME`), keeps the answer 30 seconds, and asks again after a failover (when the old master refuses a write with `READONLY`, or can't be reached), running the step once more. Sentinels are signed in to without the connection's login, and with it if a Sentinel asks for a password. The master's address is checked against the egress policy like the URL's.
- **Replica reads:** with **Read From Replicas** (`database.redis.read_from: replica`), commands that only read go to a replica: one of the key's slot's replicas on a cluster (after `READONLY`), or one Sentinel reports healthy. Writes still go to the master, and reads do too when there is no replica. Replication is asynchronous, so a read just after a write may not see it yet.
- **Failures:** an error reply fails the step with `kind: database` and its `code` (such as `WRONGTYPE`), a rejected password with `kind: auth`, and otherwise as for SQL. Pools work as for SQL databases. Sentinel isn't supported yet: use the primary's endpoint.

### Querying MongoDB

The `nosql.*` steps (ADR-143) name a fixed `collection` in the database the URL names (`mongodb://host1:27017,host2:27017/crm?replicaSet=rs0`, or `mongodb+srv://cluster0.example.net/crm`), and take their fields under `with`:

| Step | Fields | Output |
|---|---|---|
| `nosql.find` | `filter`, `projection`, `sort`, `limit` (1 to 10000), `skip` | `{documents, count, truncated}` |
| `nosql.get` | `id` and/or `filter`, `projection` | `{document}` |
| `nosql.insert` | `document`, or `documents` (a list) | `{inserted_id}`, or `{inserted_ids, count}` |
| `nosql.update` | `id` and/or `filter`, `update` (operators such as `$set`), `many`, `upsert` | `{matched, modified, upserted_id}` |
| `nosql.delete` | `id` and/or `filter`, `many` (needs a filter) | `{deleted}` |

- **Keys:** `key` works on MongoDB too: its fields are matched exactly, and an `_id` that looks like an ObjectId is one.
- **Values** are MongoDB Extended JSON: `{"$oid": "…"}` for an ObjectId, `{"$date": "2026-01-02T03:04:05Z"}` for a date, and the same comes back in results (relaxed form). An `id` that looks like an ObjectId is one. Operators that run JavaScript on the server (`$where`, `$function`, `$accumulator`) are refused anywhere in a step. An update must be operators: replacing a whole document isn't supported.
- **Limits:** finds return at most the step's `limit`, the database's `maxRows` and the response size limit, saying `truncated`. A find has the statement timeout as its `maxTimeMS`, and every operation the same timeout on Huxley's side.
- **Connecting:** the official MongoDB driver (rustls), signing in with SCRAM; `authSource`, `replicaSet`, `readPreference`, `retryWrites`, `directConnection` and a few other URL options are passed on, but not options for TLS files or other sign-in mechanisms (Huxley sets TLS from the database's settings). A CA you give is kept in a file in the server's temporary folder, because the driver reads it from one. For Amazon DocumentDB add `retryWrites=false` and the Amazon CA bundle; for Cosmos DB use the connection string's host and port with TLS on.
- **Addresses:** the driver resolves names and finds a replica set's other members itself, so Huxley checks every host in the URL (after `mongodb+srv` lookups) against the egress policy before connecting, and every server the driver has found before and after each step. A step that finds one the policy refuses fails with `kind: egress` and the client is dropped. Between the driver finding a server and Huxley's next check, the driver may open a monitoring connection to it (no credentials or data are sent on it).
- **Failures:** `database` with the server's `code` (such as `11000` for a duplicate key), `auth`, `read_only`, `connection`, `egress`, `timeout` and `definition` (a bad filter or update).

### Querying cloud stores

The `nosql.*` steps (ADR-143) name a fixed `collection` and take their fields under `with`:

| Step | Fields | Output |
|---|---|---|
| `nosql.find` | `filter`, `projection`, `sort`, `limit` (1 to 10000) | `{documents, count, truncated}` |
| `nosql.get` | `key` (or `id`), or `filter`; `projection` | `{document}` |
| `nosql.insert` | `document`, or `documents` (a list) | `{inserted_id}`, or `{inserted_ids, count}` |
| `nosql.update` | `key` (or `id`) or `filter`; `update`, `many`, `upsert` | `{matched, modified, upserted_id}` |
| `nosql.delete` | `key` (or `id`) or `filter`; `many` (needs a filter) | `{deleted}` |

- **Filters** are `{field: value}` (equal) or `{field: {$op: value}}` with `$eq`, `$ne`, `$gt`, `$gte`, `$lt`, `$lte`, `$in` (a list) and `$exists` (true or false), and every condition must hold. `a.b` is the field `b` inside `a` (not on Table Storage, whose entities are flat). Cosmos DB gets SQL with every value a parameter; DynamoDB expressions with every name and value a placeholder; Table Storage a `$filter` of typed literals Huxley escapes itself.
- **Keys:** `key` is the item's key fields: `{"id": …, "<partition key field>": …}` on Cosmos DB, the key attributes on DynamoDB, `{"PartitionKey": …, "RowKey": …}` on Table Storage. `id` alone is enough on a Cosmos DB container partitioned by `/id` and a DynamoDB table without a sort key. By `filter`, an update or delete works on the first match, or with `many: true` on up to the database's row limit.
- **Updates** use `$set`, `$unset` and `$inc`. On Table Storage, `$set` alone merges properties into the entity in one request; with `$unset` or `$inc`, Huxley reads the entity, changes it and writes it back only if nobody changed it since (`If-Match` on its ETag), reading again and retrying (up to ten times) if somebody did, so concurrent `$inc`s all count. Each property keeps its type (`Edm.Int64` stays 64-bit; adding a fraction makes a `Edm.Double`), and `$inc` on a missing property starts from 0. Cosmos DB changes at most ten fields in one update. `upsert: true` creates the item when its `key` names one that isn't there. Inserts never overwrite an item with the same key (the step fails with `kind: database`); Cosmos DB documents without an `id` get one.
- **Sorting:** Cosmos DB sorts in one partition when the filter fixes the partition key; a sorted find across partitions runs in each of the container's partition key ranges (each with `TOP` and `ORDER BY`, up to eight at once) and Huxley merges the answers in Cosmos DB's order (missing, null, true/false, numbers, text). DynamoDB by the table's sort key when the filter fixes the partition key (a Query; other finds are Scans, which read the whole table), and Table Storage returns entities in key order. `skip` isn't supported.
- **Values** are plain JSON both ways. DynamoDB numbers come back as numbers when that's exact and as text otherwise, binary as `{"base64": …}`. On Table Storage, numbers beyond 32 bits are stored as `Edm.Int64`, `{"$date": "2026-01-02T03:04:05Z"}` as a date and `{"base64": …}` as binary, and come back the same way; objects and lists can't be stored.
- **Signing in:** Cosmos DB with the account key or a Microsoft Entra app; DynamoDB with an IAM access key (Signature Version 4), its session token, or a role assumed with it (`role_arn`, `external_id`); Table Storage with the account key (Shared Key Lite), a SAS token or an Entra app. A connection's `auth` setting says which (`key`, the default, `sas` or `entra`), with `tenant` (and, for national clouds, `authority`, such as `https://login.microsoftonline.us`) for Entra. Entra tokens are kept until shortly before they expire.
- **Addresses:** requests go to the URL's host under the egress policy, like HTTP steps, and redirects aren't followed. Emulators on `http://` URLs need TLS set to disable.
- **Failures:** `database` with the store's `code` (such as `ConditionalCheckFailedException` or `EntityAlreadyExists`), `auth` for a refused key or token, `read_only`, `connection`, `egress`, `timeout`, `too_large` (an answer over the response size limit) and `definition` (a filter, key or update the store can't take).

#### Known limits

These come from what each store's API does in one request. Huxley refuses a step it can't run as written (`kind: definition`) rather than quietly doing less.

- **Cosmos DB sorted finds across partitions cost one query per partition key range**, each reading up to `limit` items, so a container with many ranges uses more request units than a find in one partition. Without `sort`, a find across partitions returns items in no set order, up to `limit`. Sorting on more than one field needs a composite index, as in Cosmos DB itself.
- **Table Storage `$unset` and `$inc` take two requests per entity** (a read and a conditional write), and a step fails with `kind: conflict` if other writers change the same entity ten times in a row while it runs.
- **Cosmos DB changes at most ten fields in one update** (a limit of partial document update). Split larger changes across steps.
- **`skip` isn't supported** on Cosmos DB, DynamoDB or Table Storage; page with filters on a key or sort field instead.
- **DynamoDB finds that don't fix the partition key are Scans**, which read the table (up to the row limit) and cost read capacity for every item read, not only the matches.

### Paging styles

Set in an action's **Pagination** (the overlay's `pagination`). Paths are dot-separated paths in the response body; `items` is where each page's list is (the body itself if left out).

| Style | Example | The next page |
|---|---|---|
| `next_url` | `{ "style": "next_url", "next": "@odata.nextLink", "items": "value" }` | The URL the body gives |
| `link_header` | `{ "style": "link_header" }` | The `Link: <…>; rel="next"` header |
| `cursor` | `{ "style": "cursor", "cursor": "meta.next", "param": "cursor", "items": "data" }` | The cursor, sent back as the query parameter `param`, or with `body_field` at that path in a JSON body |
| `page` | `{ "style": "page", "param": "page", "page_size": 1000, "size_param": "pageSize" }` | The next page number from `start` (default 1); stops at an empty or short page, or at `total_pages` |
| `offset` | `{ "style": "offset", "param": "skip", "page_size": 500, "limit_param": "take", "total": "count", "items": "results" }` | Skips `page_size` more; stops at a short page or at `total` |
| `relay` | `{ "style": "relay", "page_info": "data.issues.pageInfo", "items": "data.issues.nodes" }` | GraphQL `pageInfo.endCursor` while `hasNextPage`, sent as `param` or `body_field` (default `variables.after`) |

Any style can also have `has_more` (go on while this path is true), `stop_when` (stop once it's true) and `headers` (sent with every page). ConnectWise PSA's forward-only paging, for example, is `{ "style": "link_header", "headers": { "pagination-type": "forward-only" } }`.

**Detect** looks at parameters such as `cursor`, `page`/`pageSize`, `offset`/`limit`, `skip`/`take` and `$skip`/`$top`, and response fields such as `@odata.nextLink`, `next`, `has_more` and `pageInfo`. Importing a spec sets pagination only when the guess is sure; your overlay always wins.

A step then follows pages with `all_pages: true` (every page, up to `max_pages`, default 20, at most 100; returns `{ items, pages, truncated }`) or `each_page` (steps run once per page, up to `max_pages`, default 1000, at most 10,000). A next-page URL must be on the connection's own server, so credentials never go anywhere else.

**Rate Limit** (`rateLimit: { requests, perSeconds }`): a step over the limit waits for the next window without failing or using a retry. With `all_pages`, each page counts and the step pauses up to a minute for room. A poll trigger over the limit tries again at its next interval. A vendor's own `429` answers are still handled by a step's `retry` (`on: ["429"]`).

### How events are handled

The inbound URL is `<public URL>/hooks/c/<connection id>/<token>`; the token is random and only this connection's. For each callback:

1. A wrong token or unknown connection gets 404. Each connection takes at most 600 callbacks a minute (then 429), of at most 1 MB each.
2. A declared handshake, such as Microsoft Graph's `validationToken`, is answered at once as `text/plain`, and nothing is recorded.
3. The callback is verified as the integration declares (an HMAC signature, a shared secret in a header, or a secret in every event). A failure gets 401 and is recorded as **Refused**, without its payload.
4. A batch is split into events. An event whose declared id was already received on the connection is a duplicate and dropped.
5. Each event is recorded in the connection's inbox, and the vendor gets `202 {"received", "duplicates"}` straight away.
6. Every published workflow with a switched-on `integration_event` trigger for the integration, in the connection's organization or above, whose `event`, `connection` and `filter` match, starts a run **in the connection's organization**, with the event as `trigger.payload` and its type as `trigger.type`.

**Subscriptions.** When an integration's declaration says how to subscribe, a scheduler task keeps the vendor in step with your published workflows: it subscribes each connection a switched-on `integration_event` trigger can receive from, for the event types it wants (wildcards such as `ticket.*` match declared types); renews subscriptions that expire, or as the vendor's lifecycle events ask; and unsubscribes when the last workflow needing it is unpublished, switched off or archived. Failures show on the connection's **Setup** tab and are retried after 1, 2, 4… minutes (at most an hour); unsubscribing gives up after five tries. `auth.public_url` must be set and reachable by the vendor. Deleting a connection forgets its subscriptions without telling the vendor.

Events are kept as long as runs are (**Settings → Data Retention**); large payloads go to object storage.

### API

| Endpoint | What it does |
|---|---|
| `GET /api/v1/integrations/overview` | The Integrations list, with usage |
| `POST /api/v1/integrations` | Import a spec (`{ "orgId", "key"?, "spec" }`) |
| `PUT /api/v1/integrations/{id}/overlay` | Save the overlay (names, groups, hidden, pagination, rate limit, events) |
| `POST /api/v1/integrations/{id}/actions/{key}/detect-pagination` | Guess an action's paging |
| `POST /api/v1/integrations/mcp` | Add an MCP server (`{ "orgId", "key"?, "name", "description"?, "url", "auth" }`, `auth` being `{ "type": "none" }`, `bearer`, `header` with `name`, or `oauth2` with `authorizationUrl`, `tokenUrl`, `scopes`, an optional `registrationUrl` and `clientIdMetadataDocument`) |
| `POST /api/v1/integrations/mcp/discover` | How an MCP server signs in (`{ "orgId", "url" }`): authorization, token and registration URLs, whether it takes a client ID metadata document, and scopes, from its metadata (needs `integration:manage`) |
| `GET /api/v1/connections/oauth-client` | Huxley's client ID metadata document, for servers that accept one (public; 404 until `auth.public_url` is https) |
| `GET /api/v1/integrations/mcp/servers?orgId=` | The MCP servers an organization's workflows can call, with the connections they'd use |
| `GET /api/v1/integrations/mcp/tools?orgId=&server=&connection=&refresh=` | A server's tools through that connection, as last listed; `refresh=true` lists them again (needs `workflow:write` there) |
| `POST /api/v1/integrations/graphql` | Add a GraphQL API (`{ "orgId", "key"?, "name", "description"?, "url", "auth", "persistedQueries"? }`, `auth` being `{ "type": "none" }`, `bearer`, `basic`, `header` with `name`, `oauth2ClientCredentials` with `tokenUrl` and `scopes`, or `oauth2` with `authorizationUrl`, `tokenUrl` and `scopes`); needs `integration:manage` |
| `GET /api/v1/integrations/graphql/apis?orgId=` | The GraphQL APIs an organization's workflows can call, with the connections they'd use, and `clients`: the organizations below it (that you can see) with connections of their own (needs `workflow:read` there) |
| `GET /api/v1/integrations/graphql/schema?orgId=&api=&connection=&cachedOnly=` | The API's queries and mutations, by introspection through that connection, with a query template, output schema and Relay paging for each, and its types' fields (needs `workflow:write` there; `422 graphql-schema-failed` when it can't be read). `cachedOnly=true` doesn't call the API: what was read for that organization and connection in the last hour, or `404 graphql-schema-not-read` |
| `PUT /api/v1/integrations/{id}/graphql/operations` | Make the API's queries and mutations its actions (`{ "connection"?, "only"?, "remove"?, "baseVersion"? }`; `only` names queries, or `mutation.<name>`), reading the schema through a connection of the API's own organization, as a new version; `remove: true` takes them away. Needs `integration:manage` |
| `POST /api/v1/integrations/graphql/test` | Send `{ __typename }` through a connection (`{ "orgId", "api", "connection"? }`): `{ ok, typename, millis, connectionId }`, or `{ ok: false, kind, message }`. Needs `workflow:write` or `connection:manage` there |
| `POST /api/v1/integrations/graphql/subscription-try` | Try a subscription from the editor (`{ "orgId", "api"? or "url"?, "connection"?, "headers"?, "query", "variables"?, "operationName"?, "init"?, "events"?, "seconds"?, "allowErrors"? }`): at most 10 events and 15 seconds, subscriptions only. `{ ok, events, ended, errors, millis }`, or `{ ok: false, kind, message }`. Needs `workflow:write` |
| `PUT /api/v1/integrations/{id}/graphql/settings` | Turn persisted queries on or off (`{ "persistedQueries", "baseVersion"? }`), as a new version; `409` if `baseVersion` isn't current. Needs `integration:manage` |
| `POST /api/v1/integrations/storage` | Add a storage integration (`{ "orgId", "key"?, "provider", "title"?, "description"?, "url"?, "region"?, "pathStyle"?, "account"?, "bucket"?, "credentials"?, "connectionName"?, "shared"? }`); `credentials` makes its first connection: `{ "type": "keys", "accessKeyId", "secretAccessKey" }` (S3), `{ "type": "shared_key", "accountKey" }` or `{ "type": "sas", "token" }` (Azure). Needs `integration:manage`, and `connection:manage` with credentials |
| `GET /api/v1/integrations/storage/available?orgId=` | The storage integrations an organization's workflows can use, with the connections they'd use (needs `workflow:read` there) |
| `POST /api/v1/integrations/databases` | Add a database (`engine`: `postgres`, `mysql`, `mssql`, `redis`, `mongodb`, `cosmos`, `dynamodb` or `azure_tables`; `{ "orgId", "engine", "host", "port"?, "database"?, "region"?, "tls"?, "tlsCa"?, "readOnly"?, "title"?, "key"?, "username"?, "password"?, "auth"?, "tenant"?, "sentinelMaster"?, "sentinels"?, "readFrom"? }`, or a `url` instead of the host, port and database); with a username, also its first connection (needs `connection:manage` too) |
| `GET /api/v1/integrations/databases?orgId=&family=` | The databases an organization's workflows can use (`family`: `sql`, `redis` or `nosql`), with the connections they'd use |
| `POST /api/v1/integrations/databases/test` | Sign in to a database through a connection (`{ "orgId", "database", "connection"? }`) and report the server's version, or the failure's `kind` and message (needs `workflow:write` or `connection:manage`) |
| `POST /api/v1/integrations/{id}/preview`, then `PUT /api/v1/integrations/{id}/spec` | Review, then apply, a newer spec (`{ "spec", "baseVersion" }`) |
| `PUT /api/v1/integrations/{id}/current` | Make an earlier version current (`{ "version" }`) |
| `GET`, `POST /api/v1/connections`; `GET`, `PUT`, `DELETE /api/v1/connections/{id}` | Connections (each with `status`, `statusMessage`, `lastUsedAt`) |
| `GET /api/v1/connections/{id}/events`, `…/events/{eventId}`, `POST …/events/{eventId}/replay` | The event inbox |
| `GET /api/v1/connections/{id}/event-endpoint`, `POST …/event-endpoint/secret` | The inbound URL, and the generated secret |

See the [API reference](https://docs.usehuxley.io/api/reference/) for the full details.

### Permissions

| Permission | Allows |
|---|---|
| `integration:read` | Viewing integrations and their actions |
| `integration:manage` | Importing specs and new versions, and editing the overlay |
| `connection:read` | Viewing connections (never their secrets), their event inbox and URL |
| `connection:manage` | Creating, signing in and deleting connections, changing their credentials, and seeing a generated event secret |
