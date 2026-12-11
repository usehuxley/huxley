# Writing packs

A pack shares automation between Huxley instances: an integration with the workflows that use it, a form and the workflow it starts, or a whole onboarding process. This guide covers making one others can install with confidence. [Packs](./packs.md) covers the format and the commands.

## Shape it

- **One job per pack.** "Onboard a Microsoft 365 user" is a pack; "everything we built" isn't. People review everything a pack adds before installing, so a focused pack is easier to say yes to.
- **Bring what the workflows need.** If a workflow calls an integration, include the integration. If it writes to a dataset, include the dataset's definition. If a form starts it, include the form.
- **Name things for their job.** Keys (`onboard-user`, `msgraph`) are how upgrades find what a pack installed, so pick them once and keep them. Display names can change.

## What never goes in

- **Credentials and connections.** Exports leave them out. Don't add them by hand either: installers create their own connections.
- **Customer data.** No dataset rows, ticket text, or names and addresses in examples.
- **Hard-coded tenants or hosts** belonging to one customer. Use integration server variables and connections, and workflow inputs.

## Integrations and their overlays

An integration is its OpenAPI spec, `integrations/<key>.yaml`, which you take from the vendor as it is. How Huxley presents and calls it goes in an optional **overlay** beside it, `integrations/<key>.overlay.json` (see [your edits (overlays)](integrations.md#your-edits-overlays)):

```json
{
  "actions": {
    "listDevices": {
      "name": "List devices",
      "description": "Every device the organization manages.",
      "group": "Devices",
      "pagination": { "style": "cursor", "cursor": "meta.next", "param": "cursor", "items": "data" }
    },
    "deleteTenant": { "hidden": true }
  },
  "rateLimit": { "requests": 60, "perSeconds": 60 }
}
```

- **`actions`**, by operation key: a friendlier `name`, a `description`, a `group` for the action picker, `hidden` to leave it out of the picker (it still works where it's used), and `pagination` so `all_pages` and `each_page` can follow a list action's pages. The styles are `next_url`, `link_header`, `cursor`, `page`, `offset` and `relay`, each with `items`, `has_more`, `stop_when` and `headers` (see [Pagination](integrations.md#your-edits-overlays)). **Detect** on the action's Edit form, on a test instance, gives a starting point.
- **`rateLimit`**: the most calls per connection in a window, which steps then wait for instead of hitting the vendor's limit.
- **Ship one with every list action's paging set**, even where the importer guessed it, so it doesn't depend on the guess, and names and groups that read well in the picker: installers see your overlay first.

A new install gets your overlay. Installers can then edit theirs, so on an upgrade it's their choice: when your overlay differs from the one installed, the review shows both and asks whether to replace theirs with yours or keep it (the default). Say in your release notes what changed in the overlay, so they can decide. Exporting a pack writes each integration's overlay out the same way.

## Declaring events

If the vendor can call back when something happens, declare its events in the overlay, under `events` (or in the spec as a top-level `x-huxley-events`; the overlay's wins). Each connection then gets its own inbound URL, and workflows react with `integration_event` triggers (see [integration events](integrations.md#integration-events)). The schema is [`schemas/integration-events/v1.json`](../schemas/integration-events/v1.json).

```json
{
  "events": {
    "verify": { "type": "hmac", "header": "X-Signature", "prefix": "sha256=", "secret": "generated" },
    "type": "body.event",
    "dedupe": "body.id",
    "types": [
      { "name": "device.offline", "description": "A device stopped checking in." },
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

Keep paths short and prefer a vendor's own signature to anything else. A declaration that doesn't make sense against the spec is refused when the overlay is saved, and skipped with an import note when it's in the spec.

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
- **With many,** or your own clients: host a registry. It's a folder on any static web server, indexed with `huxley pack index` (see [Hosting a registry](./packs.md#hosting-a-registry)).
