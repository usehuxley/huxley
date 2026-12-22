# Writing packs

A pack shares automation between Huxley servers: an integration with the workflows that use it, a form and the workflow it starts, or a whole onboarding process. This guide is about making a pack that others can review and install with confidence, and upgrade safely later.

**Who this is for:** automation builders and developers who publish packs for their own clients, partners or the community. To install packs, see [Packs](packs.md), which also covers the file format and the commands.

**Before you start:**

- To export a pack from Huxley you need to **install packs** (`pack:install`) and read access to what you export.
- To build and sign packs from a folder you need the `huxley` command, or the standalone `huxley-pack` command (see [Test it](#test-it)).
- A test organization, or a test server, to install your pack into before you share it.

## Shape it

- **One job per pack.** "Onboard a Microsoft 365 user" is a pack; "everything we built" isn't. People review everything a pack adds before installing, so a focused pack is easier to say yes to.
- **Bring what the workflows need.** If a workflow calls an integration, include the integration. If it writes to a dataset, include the dataset's definition. If a form starts it, include the form.
- **Name things for their job.** Keys (`onboard-user`, `msgraph`) are how upgrades find what a pack installed, so pick them once and keep them. Display names can change.

## What never goes in

- **Credentials and connections.** Exports leave them out. Don't add them by hand either: installers create their own connections.
- **Customer data.** No dataset rows, ticket text, or names and addresses in examples.
- **Hard-coded tenants or hosts** belonging to one customer. Use integration server variables and connections, and workflow inputs.

## Integrations and their overlays

An integration is its OpenAPI spec, `integrations/<key>.yaml`, which you take from the vendor as it is. How Huxley presents and calls it goes in an optional **overlay** beside it, `integrations/<key>.overlay.json` (see [Tidy up the actions](integrations.md#tidy-up-the-actions)):

```json
{
  "actions": {
    "listDevices": {
      "name": "List devices",
      "description": "Every device the organization manages.",
      "group": "Devices",
      "pagination": {
        "style": "cursor",
        "cursor": "meta.next",
        "param": "cursor",
        "items": "data"
      }
    },
    "deleteTenant": { "hidden": true }
  },
  "rateLimit": { "requests": 60, "perSeconds": 60 }
}
```

- **`actions`**, by operation key: a friendlier `name`, a `description`, a `group` for the action picker, `hidden` to leave it out of the picker (it still works where it's used), and `pagination` so `all_pages` and `each_page` can follow a list action's pages. The styles are `next_url`, `link_header`, `cursor`, `page`, `offset` and `relay`, each with `items`, `has_more`, `stop_when` and `headers` (see [Paging styles](integrations.md#paging-styles)). **Detect** under the action's **Edit** on a test server gives a starting point (see [Set up paging for a list action](integrations.md#set-up-paging-for-a-list-action)).
- **`rateLimit`**: the most calls per connection in a window, which steps then wait for instead of hitting the vendor's limit.
- **Ship one with every list action's paging set**, even where the importer guessed it, so it doesn't depend on the guess, and names and groups that read well in the picker: installers see your overlay first.

A new install gets your overlay. Installers can then edit theirs, so on an upgrade it's their choice: when your overlay differs from the one installed, the review shows both and asks whether to replace theirs with yours or keep it (the default). Say in your release notes what changed in the overlay, so they can decide. Exporting a pack writes each integration's overlay out the same way.

## Connections

Don't make installers name their connection a particular way. Declare the connections your workflows need in `pack.yaml`, and name them by that alias in your steps:

```yaml
connections:
  - alias: quickbooks           # what your steps say: connection: quickbooks
    integration: quickbooks     # the integration's key
    description: The QuickBooks Online company invoices go to.
```

```yaml
- id: create
  type: integration.action
  action: quickbooks/createInvoice
  connection: quickbooks
```

Each install binds the alias to one of the organization's connections to that integration: the installer picks it when installing, or it's the only one there is. Runs of your workflows resolve the alias through the binding, whatever the connection is called. Workflows the pack didn't install still treat `connection:` as a connection's key.

Exporting a pack declares the connections its workflows name, by the names they use. Bindings never go in a pack.

### Choosing a tenant

When one sign-in reaches several tenants (Xero organisations, for example), let installers choose one on the connection instead of a variable. Add `x-huxley-tenant` at the top of the spec:

```yaml
x-huxley-tenant:
  action: listConnections     # a GET action that lists them
  value: tenantId             # each one's id
  label: tenantName           # each one's name
  parameter: xero-tenant-id   # the parameter that carries the id
  name: Xero organisation     # what a tenant is called
```

The connection then has a **Choose** button that lists them, and calls through it send the chosen id in that parameter wherever a step doesn't give one.

### Headers from the connection

Some APIs want a fixed value in a header on every call, beside the usual credentials, such as ConnectWise Manage's `clientId`. Add `x-huxley-headers` to the security scheme, naming the header and the connection field it comes from:

```yaml
components:
  securitySchemes:
    apiMember:
      type: http
      scheme: basic
      x-huxley-headers:
        clientId: client_id   # header: connection field
```

Connections using that scheme then ask for the field (here **Client ID**, which is required) and send it with every call. The field is a plain setting, not a secret, so don't use it for a password or key: those belong in the scheme itself. It can't be `Authorization` or `Cookie`.

## Declaring events

If the vendor can call back when something happens, declare its events in the overlay, under `events` (or in the spec as a top-level `x-huxley-events`; the overlay's wins). Each connection then gets its own inbound URL, and workflows react with `integration_event` triggers (see [Receive events from another system](integrations.md#receive-events-from-another-system) and [How events are handled](integrations.md#how-events-are-handled)). The schema is [`schemas/integration-events/v1.json`](https://github.com/usehuxley/huxley/tree/main/schemas/integration-events).

```json
{
  "events": {
    "verify": {
      "type": "hmac",
      "header": "X-Signature",
      "prefix": "sha256=",
      "secret": "generated"
    },
    "type": "body.event",
    "dedupe": "body.id",
    "types": [
      {
        "name": "device.offline",
        "description": "A device stopped checking in."
      },
      { "name": "device.online" }
    ]
  }
}
```

**Paths and expressions.** `type`, `dedupe`, `items` and `verify.path` are dotted paths into `{ body, headers, query, item }` (`body.Metadata.key_url`; list elements by index), or expressions when they contain `{{` (`{{ body.Type | lower }}.{{ body.Action | lower }}`). With `items`, each element of that list is an event: `item` is the element, and the whole `body` isn't in scope.

- **`verify`** (required), one of:
  - `hmac`: an HMAC of the raw body in `header`, with an optional `prefix` (`sha256=`) and `algorithm` (`sha256`, the default, `sha512` or `sha1`). Hex or base64. With `timestampHeader`, the signed message is `{timestamp}.{body}` and callbacks more than 5 minutes off are refused. `hashKey: true` keys the HMAC with the SHA-256 of the secret, as ConnectWise does.
  - `header`: the secret, as it is, in `header`.
  - `client_state`: the secret in every event at `path` (Microsoft Graph's `clientState`).

  Each takes a `secret`: `"generated"` (Huxley makes one per connection), `{ "field": "webhook_secret" }` (a secret field the connection then accepts, whatever its auth scheme), or `{ "keyUrl": { "path", "field", "hosts" } }`: the callback says where to fetch the key, which must be `https` on the connection's host or one of `hosts` (`*.example.com` for subdomains). The key is the answer's `field`.

- **`handshake`:** `{ "query": "validationToken" }` echoes that query parameter back as `text/plain` before anything else.
- **`type`** (required): where the event's type is. **`types`** lists the ones the vendor sends, with a `description`, for the trigger picker and the connection's page; others are still recorded and dispatched.
- **`dedupe`:** where the event's unique id is. Leave it out if the vendor has none: an id that repeats for different events (a ticket's id) would drop real events.
- **`items`:** where a batch's events are, e.g. `body.value`.
- **`subscription`:** how Huxley registers with the vendor, so installers have nothing to paste. Without it, the connection's page shows the URL and secret instead.
  - `subscribe`, and optionally `unsubscribe` and `renew`: each an action of the integration (`action`, its key) with `with`, its inputs. `with` may use expressions that read `url` (the connection's URL), `secret` (the verification secret), `events` (the types the workflows want), `type` and `params` (per type), `expires_at` (now plus `lifetime`, RFC 3339), `subscription.id` and `subscription.expires_at`, and `connection` (`id`, `key`, `name`). `subscribe.id` says where the vendor's id is in the answer; `expiresAt` where the new expiry is.
  - `per`: `connection` (default) for one subscription with every type, or `type` for one per distinct `params` of the types in use (give types that share a vendor subscription the same `params`).
  - `lifetime` (e.g. `2d`) and `renewBefore` (default: a quarter of the lifetime) for subscriptions that expire.
  - `renewOn` and `resubscribeOn`: event types that mean "renew now" and "the vendor dropped it".

Keep paths short and prefer a vendor's own signature to anything else.

### Examples: ConnectWise Manage and Microsoft Graph

These are tested against each vendor's documented payloads (`crates/huxley-integrations/tests/fixtures/events/`). The action keys are the ones the packs' specs need to have. Huxley's packs ship both: ConnectWise Manage (`huxley/cwmanage`, with tickets, companies, contacts and configurations) and Microsoft Graph (`huxley/msgraph` 1.6.0 and later), with the actions they call.

**ConnectWise Manage** callbacks are registered with `POST /system/callbacks` (`url`, `objectId`, `type`, `level`, `description`) and removed with `DELETE /system/callbacks/{id}`. A callback is JSON with `Action` (`added`, `updated`, `deleted`), `Type`, `ID`, `Entity` (the record, as a JSON string) and `Metadata.key_url`. It's signed in `x-content-signature`: base64 of an HMAC-SHA256 of the body, keyed with the SHA-256 of the `signing_key` that `key_url` returns. Callbacks carry no delivery id, so there's no `dedupe`. One callback per record type covers every action, so the types of one record type share `params`:

```json
{
  "verify": {
    "type": "hmac",
    "header": "x-content-signature",
    "hashKey": true,
    "secret": {
      "keyUrl": {
        "path": "body.Metadata.key_url",
        "field": "signing_key",
        "hosts": ["*.myconnectwise.net"]
      }
    }
  },
  "type": "{{ body.Type | lower }}.{{ body.Action | lower }}",
  "types": [
    {
      "name": "ticket.added",
      "params": { "type": "Ticket", "level": "Owner", "objectId": 1 }
    },
    {
      "name": "ticket.updated",
      "params": { "type": "Ticket", "level": "Owner", "objectId": 1 }
    },
    {
      "name": "company.updated",
      "params": { "type": "Company", "level": "Owner", "objectId": 1 }
    }
  ],
  "subscription": {
    "per": "type",
    "subscribe": {
      "action": "postSystemCallbacks",
      "with": {
        "body": {
          "url": "{{ url }}",
          "objectId": "{{ params.objectId }}",
          "type": "{{ params.type }}",
          "level": "{{ params.level }}",
          "description": "Huxley: {{ params.type }} ({{ connection.key }})"
        }
      },
      "id": "id"
    },
    "unsubscribe": {
      "action": "deleteSystemCallbacksById",
      "with": { "id": "{{ subscription.id | int }}" }
    }
  }
}
```

`level` and `objectId` decide which records a callback covers. ConnectWise's developer guide says level `Owner` returns all records of the type, and objectId "should be set to 1 when using a level of Owner". Narrower levels take the record's ID, such as `Board` with a board's ID. The pack also sends `"isSelfSuppressedFlag": true`, so changes made by the connection's own API member don't call back.

**Microsoft Graph** change notifications are subscribed with `POST /subscriptions` (`changeType`, `notificationUrl`, `lifecycleNotificationUrl`, `resource`, `expirationDateTime`, `clientState`), renewed with `PATCH /subscriptions/{id}` (`expirationDateTime`) and removed with `DELETE /subscriptions/{id}`. While subscribing, Graph posts `?validationToken=…` to the URL and wants it back as `text/plain` within 10 seconds. Notifications come in batches under `value`, each with an `id`, the subscription's `clientState`, `changeType` and `resource`. Lifecycle notifications have `lifecycleEvent` instead: `reauthorizationRequired`, `subscriptionRemoved` or `missed`. Subscriptions expire (users and groups after at most 29 days), so they're renewed:

```json
{
  "verify": {
    "type": "client_state",
    "path": "item.clientState",
    "secret": "generated"
  },
  "handshake": { "query": "validationToken" },
  "items": "body.value",
  "type": "{{ item.lifecycleEvent or ((item.resource.split('/')[0] | lower) ~ '.' ~ item.changeType) }}",
  "dedupe": "item.id",
  "types": [
    {
      "name": "users.updated",
      "params": { "resource": "users", "changeType": "updated" }
    },
    {
      "name": "groups.updated",
      "params": { "resource": "groups", "changeType": "updated" }
    },
    { "name": "reauthorizationRequired" },
    { "name": "subscriptionRemoved" },
    { "name": "missed" }
  ],
  "subscription": {
    "per": "type",
    "subscribe": {
      "action": "createSubscription",
      "with": {
        "body": {
          "changeType": "{{ params.changeType }}",
          "notificationUrl": "{{ url }}",
          "lifecycleNotificationUrl": "{{ url }}",
          "resource": "{{ params.resource }}",
          "expirationDateTime": "{{ expires_at }}",
          "clientState": "{{ secret }}"
        }
      },
      "id": "id",
      "expiresAt": "expirationDateTime"
    },
    "renew": {
      "action": "updateSubscription",
      "with": {
        "subscription-id": "{{ subscription.id }}",
        "body": { "expirationDateTime": "{{ expires_at }}" }
      },
      "expiresAt": "expirationDateTime"
    },
    "unsubscribe": {
      "action": "deleteSubscription",
      "with": { "subscription-id": "{{ subscription.id }}" }
    },
    "lifetime": "2d",
    "renewBefore": "12h",
    "renewOn": ["reauthorizationRequired"],
    "resubscribeOn": ["subscriptionRemoved"]
  }
}
```

The app registration needs the permission for each resource (`User.Read.All`, `Group.Read.All`) for Graph to accept the subscription. A declaration that doesn't make sense against the spec is refused when the overlay is saved, and skipped with an import note when it's in the spec.

## From an engine project

If the pack's items are an [engine project](engine-projects.md), open the project under **Engine → Studio** and choose its **Pack** tab. It lists the project's items and everything they need (the scripts they run, the workflows they call, their forms, snippets, datasets, integrations and knowledge templates), ticks what this organization has of them, and says what the installer will need: built-in packs, items it can't bring, and the variables to set. Fill in the **Pack key**, **Pack name** and **Version** and click **Download Pack**. See [making a pack of a project](engine-projects.md#making-a-pack-of-a-project).

<Screenshot alt="An engine project's Pack tab in Engine → Studio: the Pack key, Pack name, Version, Publisher and Description fields, the list of the project's items and what they need with tickboxes, the Include project and knowledge pages tickbox, the Before you download notes listing variables to set, and the Download Pack button" />

**Include project and knowledge pages** (ticked to start with) puts the project in the pack too: its key, name and description in the manifest's `project`, and its knowledge pages as `knowledge/<NN>-<slug>.md`. Installers then get the project, with the items in it and its pages as the context for their assistant. Keep the pages about the automation (what it's for, its conventions, what to watch out for), not about one customer: they go to everyone who installs the pack. In a pack's source folder, add the `project` block to `pack.yaml` and the pages under `knowledge/` (see [the format](packs.md#the-format)).

**Settings → Packs**, under **Export a Pack**, does the same for items you pick one by one (see [Export a pack](packs.md#export-a-pack)). Either way, datasets go in as their columns and primary key, never their rows.

## Make it safe to review

Reviewers see every host a pack's integrations and HTTP steps reach, and every script it adds. Keep both lists short and obvious:

- **Prefer integration actions to raw `http.request` steps.** An integration's operations are typed, documented, and use the installer's connection.
- **Keep scripts small** and say in their names what they do. They run in sandboxes on the installer's runners.
- **Explain anything surprising** in `docs/`, for example why a workflow needs a host.

## Versions and upgrades

The `version` is semver:

- **Patch** (`1.0.1`): fixes that don't change inputs or outputs.
- **Minor** (`1.1.0`): new things, such as an optional input, a new workflow or a dataset column.
- **Major** (`2.0.0`): anything an installer must act on, such as a required input, a removed workflow or a changed dataset key.

Installing a newer version upgrades in place:

- **Workflows** get a new published version. Triggers the installer switched on stay on; new ones arrive switched off (only `manual` triggers start on).
- **Forms**, **scripts** and **snippets** get a new published version, unless they're unchanged.
- **Integration specs** are updated. The overlay is the installer's choice: theirs stays unless they pick yours (see above).
- **Datasets** gain columns, and their rows are kept.
- **Knowledge templates** are updated, keeping the category the installer chose.
- **Knowledge pages** your pack wrote are updated, unless the installer changed them since: then theirs stays. New pages are added. A page you drop stays where it is, as removed items do. Keep a page's slug (its file name, after the number) once it's published: it's how upgrades find the page.
- **The project** keeps the name and description the installer has. Items join it when they're in no project; one the installer moved to another project stays there.
- **Removed items** (in the old version, not the new one) are never deleted. Installers see them listed and can archive them; say in your release notes what should go.
- **Tags** your new version no longer gives an item come off it.
- **What installers changed is theirs:** unpublished drafts aren't overwritten, and a form's or snippet's name, description and placement stay, unless they choose yours. Don't rely on renaming things in an upgrade.

## Test it

The `huxley pack` commands come with the server. Without one, install the standalone `huxley-pack`, which takes the same commands (`huxley-pack build …`):

```sh
cargo install --git https://github.com/usehuxley/huxley huxley-pack-cli --locked
```

```sh
huxley pack build ./my-pack --out my-pack-1.0.0.hxpack
huxley pack inspect my-pack-1.0.0.hxpack
```

Then install it into a test organization, connect the integration, switch on the workflows' triggers and run them. Check the review screen reads the way you'd want an installer to see it. Then install the next version over it, to check the upgrade.

## Sign it

```sh
huxley pack keygen --out my-packs.key        # once; keep it secret and backed up
huxley pack build ./my-pack --out my-pack-1.0.0.hxpack --key my-packs.key
```

Publish the fingerprint it prints (`hxfp_…`) where installers can check it: your website, your README. Instances that list it in `packs.trusted_keys` show your packs as **Signed, trusted**. Use one key per publisher, not per pack. If a key leaks, make a new one and tell installers to stop trusting the old one.

## Share it

- **With a few instances:** send the `.hxpack`, which they upload.
- **With many,** or your own clients: host a registry. It's a folder on any static web server, indexed with `huxley pack index` (see [Host your own registry](packs.md#host-your-own-registry)).
