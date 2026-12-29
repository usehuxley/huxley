# Packs

A pack is a ready-made bundle of automation you can install into Huxley in one go: an integration with the workflows that use it, a form and the workflow it starts, or a whole process such as onboarding a new starter. Huxley publishes packs, and MSPs and the community can make their own and share them between Huxley servers.

**Who this is for:** administrators and automation builders who install, upgrade or share packs. The [For administrators](#for-administrators) section covers setting up registries and trusted keys on the server. Pack authors should also read [Writing packs](pack-authoring.md).

**Before you start:**

- You need to **install packs** (`pack:install`) in the organization you install into. Owners and administrators have it.
- You also need permission to create each kind of thing the pack adds, such as **manage integrations** (`integration:manage`), **manage forms** (`form:manage`), **manage scripts** (`script:manage`), **manage datasets** (`dataset:manage`), **edit workflows** (`workflow:write`), and **manage engine projects** (`engine_project:manage`) for a pack that brings a project. A pack never lets you do more than you could by hand.

## What a pack can contain

A pack can bring integrations, workflows, forms, scripts, snippets, reports and report blocks, dashboard widgets and dashboards, knowledge templates, workflow templates, dataset definitions, compliance frameworks, advisory standards, and an [engine project](engine-projects.md) with its knowledge pages.

It never contains connections, passwords or other secrets: after installing, you create your own [connections](integrations.md#connect-an-integration). Datasets come as their columns only, never their rows.

**Who made it.** Every pack shows one of these:

- **Built in:** shipped inside Huxley itself.
- **Signed, trusted:** signed by a publisher this Huxley server trusts, such as Huxley.
- **Signed by an unknown key:** signed, but by a publisher your server doesn't know. Check with the publisher before installing.
- **Unsigned:** nobody vouches for it. Install it only if you trust where it came from.

## Install a pack

You can install a pack from a registry (an online catalog of packs) or from a `.hxpack` file. Either way, you see a full review of what it will do before anything changes.

### From a registry

A **pack registry** is an online catalog of packs. Huxley's community registry is [packs.usehuxley.io](https://packs.usehuxley.io), and your MSP may host its own. Each registry your server is set up with appears as a card on **Settings → Packs**, listing its packs with their versions, who published them, whether they're signed by a trusted key, and whether they're installed here.

1. Go to **Settings → Packs**. If you look after several organizations, choose the **Organization** to install into at the top right.
2. Find the pack on its registry's card, choose a **Version** (the newest is first), and click **Review**.
3. Read the review (see [Read the review](#read-the-review)) and click **Install**.

For integrations, **Engine → Integrations → Add Integration** lists the same registry packs; **Review** there opens the same review.

If no registry cards appear, your server has none set up. An administrator adds one in the server's configuration: see [Registries](#registries). Until then, you can download a pack from the registry's website and [install it from a file](#from-a-file).

<Screenshot alt="Settings → Packs with the Organization picker at the top right, the Installed here card listing two packs with Signed, trusted badges and one 'Update available' badge, and below it the packs.usehuxley.io registry card with a Signed index badge, listing Microsoft Graph and Slack each with a Version dropdown and a Review button" />

### From a file

1. Go to **Settings → Packs** and choose the **Organization**.
2. Under **Install a Pack**, choose the **Pack file** (a `.hxpack`) and click **Review**.
3. Read the review and click **Install**.

### Read the review

The review shows, before anything changes:

- **Who made it:** its key, publisher and trust badge, with a warning if it's unsigned or signed by an unknown key.
- **What it adds:** every item, marked as added, updated (something this pack installed before) or a **conflict** with something else of the same key. **View** opens an item as the pack has it: a workflow on a read-only canvas and as YAML, a form as it will look, and other items as their files.
- **Engine project:** if the pack brings one, whether it makes a new project or puts the items in the one you already have with that key, and each knowledge page it adds or updates.
- **Connections It Needs:** the connections its workflows use, one per integration, with a choice of your connections to each (see [Connections a pack needs](#connections-a-pack-needs)).
- **Where it connects:** the internet hosts its integrations and HTTP steps call.
- **Scripts it adds:** these run in sandboxes on your [script runners](runners.md).

**Conflicts block the install.** Packs never overwrite something they didn't install. If you already have something with the same key, rename or remove it first. An archived engine project with the pack's project key blocks it too, until you restore it.

<Screenshot alt="A pack review: the title 'Review ConnectWise Automate 1.1.0', a Signed, trusted badge, the What it adds list with an integration, two workflows and a dataset each with a View button, the Where it connects list showing one host, and the Install button" />

### After installing

- **Workflows arrive published, with their automatic triggers switched off.** Nothing runs on its own until you choose. Only manual triggers are on. To put a workflow to work, open it, select **Start** on the canvas, switch on its trigger, and publish. A workflow with problems, or one that calls an integration action the organization doesn't have, stays a draft for you to fix.
- **Where things go:** a built-in pack's items go in a folder named after the pack inside the organization's **System** folder; any other pack's go in a folder named after it inside a top-level **Packs** folder. See [Folders](folders.md).
- **Connections:** integrations arrive **Not connected**. [Create a connection](integrations.md#connect-an-integration) with any name you like: the pack uses it when it's the only one, or the one you choose (below).

<Video title="Installing a pack from the registry" summary="45–60s: open Settings → Packs, pick ConnectWise Automate on the registry card, click Review, look through What it adds and Where it connects, Install, then open the installed workflow and switch on its schedule trigger" />

### Connections a pack needs

A pack's workflows call their integrations through connections. Rather than expecting a connection with a particular name, a pack says which integrations it needs a connection to, and each install chooses which of your connections it uses.

- **When you install or upgrade**, the review lists them under **Connections It Needs**. Pick a connection for each. If there's exactly one, it's picked for you. If there's none yet, the review says so, with **Add One** when the integration is already installed: you can add the connection after installing too.
- **Afterwards**, change it under **Settings → Packs → Installed here**: pick a connection next to the pack and click **Save**. Changes are audited.
- **When nothing is chosen** and you have exactly one connection the organization can use, workflows use it. With several and none chosen, the workflow fails saying to choose one here.
- The choice belongs to this install only. Exporting a pack, or syncing workflows to git, never takes it along.

## Upgrade a pack

When a registry or a newer Huxley offers a newer version, the installed pack shows **Update available**. A built-in pack's button reads **Review the Update to** the new version.

1. Click **Review** on the newer version (or upload the newer file).
2. The review says **Upgrades** the installed version, and for each item how many of its files change, or **No changes**. **View** opens on **What changes**: each changed file, before and after, line by line. Items that could break workflows that use them are marked **Breaking**.
3. Make any choices the review asks for (below), then click **Upgrade**.

An upgrade updates what the pack installed, in place. Your own work is protected:

- **Unpublished changes are kept.** A workflow, form, script or snippet with an unpublished draft is left alone, draft and all. Tick its **Replace them with the pack's version** box to upgrade it anyway; the draft is then lost.
- **Your settings are kept.** A form's name, description and where it's offered, and a snippet's name and description, stay as you set them unless you tick to use the pack's.
- **Your integration changes are kept.** If you renamed, grouped or hid an integration's actions, tick **Replace this integration's overlay with the pack's** only if you want the pack's versions instead.
- **Triggers you switched on stay on.** New triggers arrive off.
- **Changed here:** the review marks items you changed since the pack installed them. Their new published version replaces your changes, which stay in the item's history.
- **Knowledge pages** the pack wrote are updated, unless they were changed here since; then yours stays.
- **Items no longer in the pack** are listed and left as they are. Tick **Archive it** for a workflow, form, script or snippet you no longer want.
- **Datasets** gain new columns and keep their rows.
- **Connections** you chose stay chosen, as long as the organization can still use them.

**Warnings.** The review warns when the version is **older** than the one installed, when it **reinstalls** the same version, and when it's signed by a **different key** from the installed version (or not signed when the installed one was). Check with the publisher before going ahead.

## Roll back a pack

Huxley keeps the five most recent versions installed in each organization. Under **Installed Here**, click **Roll Back to** an earlier version. You get the usual review, marked as older than the one installed, and **Roll Back** installs it.

## Built-in packs

These ship inside Huxley, so they're always trusted and marked **Built in**. The setup wizard offers to install them.

Some are **required packs**: a module relies on them for its automations, such as sending reviews and telling people the outcome, so Huxley installs them for you at the top organization with their triggers on: **Invoice review** and **Credit hold notices** when **Invoicing** is turned on, **Expense approval** and **Receipt reading** when **Expenses** is turned on, **Quote review** and **Sales notifications** when **Sales** is turned on, **Storefront** when **Storefront** is turned on, **Service desk escalations** with the service desk, **Secret links** with secret links, **Signing** with signing, **Certification reminders** and **Workforce approvals** with **Workforce**, **Agreement renewals** with **Contracts**, **Warranty reminders** with **Assets and CMDB**, **Project budget alerts** with **Projects**, **Low stock alerts** and **Purchase approvals** with **Inventory and procurement**, **Knowledge base reviews** with **Knowledge base**, **Client health** with **Customer experience**, **Development Git** with **Development**, **Agent inventory** with **Assets and CMDB**, **Sales fulfilment** with **Sales**, **Marketing bounces** with **Marketing**, and **Compliance requests** with **Compliance** (for instances where the module was already on, when Huxley next starts). They're ordinary workflows: open them to see what they do, and copy or change them. Huxley does this once per pack and records it in the audit log as `pack.auto_installed`. If you archive one of their workflows or switch its trigger off, it isn't installed again: the module's page (Billing, Expenses, Sales → Quotes, Sales → Storefront, Tickets, Secret Links, Signing, Purchasing, Inventory, Timesheets, People, Development → Stories, Assets, Marketing → Campaigns, Clients, Agreements, Projects, Knowledge or Compliance) shows that it isn't set up, with an **Install** button for people who can install packs. A workflow a pack ships switched off, such as **Development Git**'s **Start stories when a pull request opens**, is optional: leaving it off doesn't count. To install one later, go to **Settings → Packs**, click **Review** beside it under **Built-In Packs**, then **Install**.

**Upgrades.** When a newer Huxley ships a newer version of a required pack, Huxley upgrades it for you (when it starts, or when the module is turned on), as long as nothing the pack installed was changed here, and records it in the audit log as `pack.auto_upgraded`. If you changed one of its items (edited or switched off a workflow's trigger, left an unpublished draft, archived a workflow), Huxley leaves your version alone: the pack shows **Update available** under **Installed Here**, and you review the update with its changes as for any pack (see [Upgrade a pack](#upgrade-a-pack)). A required pack you removed stays removed: it isn't upgraded or installed again.

| Pack | What it does |
|---|---|
| Service desk email (`huxley/servicedesk-email`) | Fetches mail for your service desk mailboxes, turns it into tickets and replies, and emails your replies back |
| Service desk dispatch (`huxley/servicedesk-dispatch`) | Assigns new tickets by their queue's dispatch setting |
| Service desk notifications (`huxley/servicedesk-notifications`) | Tells technicians about assignments, requester replies and SLA targets |
| Service desk escalations (`huxley/servicedesk-escalations`) | Tells approvers about escalation requests, and requesters when they're decided |
| Service desk chat alerts (`huxley/servicedesk-chat`) | Posts urgent tickets and missed SLAs to Slack or Microsoft Teams |
| Service desk search by meaning (`huxley/servicedesk-search`) | Embeds tickets so they can be searched by meaning |
| Knowledge search by meaning (`huxley/knowledge-search`) | The same for published knowledge articles |
| AI triage (`huxley/ai-triage`) | Suggests a queue, priority and skills for new client tickets |
| AI ticket insights (`huxley/ai-ticket-insights`) | Keeps a short AI summary and suggested next step on each ticket |
| AI auto-documentation (`huxley/ai-auto-documentation`) | Drafts a resolution note, a knowledge article and a time entry when a ticket is resolved |
| AI sentiment (`huxley/ai-sentiment`) | Judges the tone of client messages for client health |
| Satisfaction surveys (`huxley/csat`) | Asks requesters how it went when their ticket is resolved |
| Net promoter surveys (`huxley/nps`) | Asks contacts the net promoter question every quarter |
| Client health (`huxley/client-health`) | Scores each client's health every morning, and tells account managers when a client starts declining |
| Change approvals (`huxley/change-approvals`) | Routes submitted changes to the change advisory board and client approvers |
| Project scope approvals (`huxley/project-scope-approvals`) | Sends project scope changes to the client's approvers |
| AI project status reports (`huxley/project-status-reports`) | Drafts a weekly status report for each active project |
| Calendar sync (`huxley/calendar-sync`) | Reads people's busy time from Microsoft 365 or calendar feeds |
| Timesheet reminders (`huxley/timesheet-reminders`) | Reminds people about unsubmitted or incomplete timesheets |
| Skill gaps (`huxley/skill-gaps`) | Weekly report on skill gaps and expiring certifications |
| Quote review (`huxley/quote-review`) | Sends quotes submitted for review to their reviewers, and tells the owner the outcome |
| Sales notifications (`huxley/sales-notifications`) | Tells people about sales tasks they're given, a quote's owner when the client accepts or declines it, and owners each morning about quotes about to expire, overdue tasks and deals past their close date |
| Secret links (`huxley/secret-links`) | Tells whoever asked a client for a secret when it comes (never the secret) |
| Signing (`huxley/signing`) | Tells an envelope's sender, or its quote's owner, account manager or administrators, how it ended |
| Storefront (`huxley/storefront`) | Tells sales about storefront requests, asks client approvers to approve requests that wait for approval (approval step), and emails requesters the decision |
| Presales scoping (`huxley/presales-scoping`) | Drafts an opportunity's scope of work with AI |
| Sales email logging (`huxley/sales-email-logging`) | Logs sales mailbox email as activities on deals |
| Invoice review (`huxley/invoice-review`) | Sends invoices submitted for review to their reviewers, and tells the submitter the outcome |
| Expense approval (`huxley/expense-approval`) | Sends expense reports to the person's team leads, and tells the person the outcome |
| Receipt reading (`huxley/receipt-reading`) | Has AI read receipts added to expenses, for the person to confirm |
| Dashboard publishing (`huxley/dashboard-publishing`) | Tells people when a dashboard is submitted, approved or sent back; optionally (off until you turn it on) decides submissions with an approval step |
| Business review cadence (`huxley/advisory-reviews`) | Prepares the next QBR, EBR or security review when one is due |
| MSP standards library (`huxley/advisory-standards`) | A starting library of standards to review clients against |
| Compliance reminders (`huxley/compliance-evidence`) | Reminds owners about expiring evidence and reviews that are due; refreshes started access maps every night; optionally opens a ticket when a control test fails |
| Certification reminders (`huxley/certification-reminders`) | Tells people and their team leads when a certification is about to expire (30 days ahead, the workflow's **Days ahead** input) and when it has |
| Agreement renewals (`huxley/contract-renewals`) | Tells account managers when an agreement's renewal is due and when it renews |
| Warranty reminders (`huxley/asset-warranties`) | Finds warranties ending within 60 days (the **Days ahead** input) and tells account managers, and again when they've ended |
| Project budget alerts (`huxley/project-budget-alerts`) | Tells a project's manager when its burn reaches a budget threshold or a milestone is reached |
| Credit hold notices (`huxley/billing-credit-hold`) | Tells account managers and billing when a client goes on, or comes off, credit hold |
| Low stock alerts (`huxley/inventory-stock-alerts`) | Tells the people who buy stock when an item falls to its reorder point; optionally (switched off) drafts the purchase orders to restock it |
| Purchase approvals (`huxley/purchase-approvals`) | Asks the people who approve purchase orders to approve one over the threshold, applies the decision, and tells the submitter |
| Workforce approvals (`huxley/workforce-approvals`) | Tells leads about submitted timesheets and managers about time off requests, and people how theirs went |
| Knowledge base reviews (`huxley/knowledge-reviews`) | Tells publishers when an article is submitted for review, and its author when it's sent back |
| Development Git (`huxley/dev-git`) | Moves a story to done when its pull request merges; optionally starts it when a pull request opens |
| Agent inventory (`huxley/agent-inventory`) | Keeps Huxley Agent devices' assets up to date from their inventory, making assets for new devices |
| Network discovery (`huxley/network-discovery`) | Tells the people who review discovered devices when a scan finds new ones waiting, and imports a Windows DHCP server's leases (off until you turn it on) |
| Sales fulfilment (`huxley/sales-fulfilment`) | Makes the sales order when a client accepts a quote |
| Marketing bounces (`huxley/marketing-bounces`) | Reads bounce reports, and stops emailing addresses that bounce for good |
| Compliance requests (`huxley/compliance-requests`) | Emails clients asked for evidence, a matrix sign-off, a risk acceptance or a policy attestation, and tells the program or risk owner when a client sends evidence or declines a risk |

## Integration packs

Integrations don't ship inside Huxley. Huxley publishes them as packs in the community registry, [packs.usehuxley.io](https://packs.usehuxley.io), signed by Huxley's publisher key:

- `huxley/msgraph`: Microsoft Graph, for Microsoft 365, Entra ID and Intune. Mailbox polling, calendar sync and the Microsoft 365 compliance tests use it, and the [access map](compliance.md#access-map-identity-providers) reads Entra ID enterprise apps through it.
- `huxley/googleworkspace`: Google Workspace's Admin SDK, read-only: users, the OAuth tokens they've granted and the audit logs, for the [access map](compliance.md#access-map-identity-providers).
- `huxley/slack`: Slack.
- `huxley/cwautomate`: ConnectWise Automate (see [ConnectWise Automate](cwautomate.md)).
- `huxley/cwmanage`: ConnectWise Manage, also called ConnectWise PSA (see [ConnectWise Manage](cwmanage.md)).
- `huxley/immybot`: ImmyBot (see [ImmyBot](immybot.md)).
- `huxley/unifi` and `huxley/meraki`: UniFi and Cisco Meraki devices and clients into network discovery (see [Imports](discovery.md#imports)).
- `huxley/quickbooks` and `huxley/xero`: accounting sync (see [QuickBooks Online](quickbooks.md) and [Xero](xero.md)).

On a server with no internet access, download the `.hxpack` from the registry's website and [install it from a file](#from-a-file). It shows as **Signed, trusted** once Huxley's publisher key is in your server's trusted keys (see [Trust a publisher key](#trust-a-publisher-key)).

## Export a pack

To copy your own automation to another Huxley server, or share it:

1. Go to **Settings → Packs** and choose the **Organization**.
2. Under **Export a Pack**, fill in the **Pack key** (`owner/name`, lowercase, such as `contoso/onboarding`), **Pack name**, **Version** (such as `1.0.0`), **Publisher** and **Description**.
3. Tick the items to include.
4. Click **Download Pack**.

The pack contains your workflows' drafts, the published versions of forms, scripts, snippets, reports and report blocks, integrations with their action changes, knowledge templates (without their category) and dataset definitions (never their rows). Connections and secrets are never included, and neither are the vault items a script's secrets are [limited to](agents.md#give-a-script-secrets-from-the-vault). A dashboard you choose brings the widgets it places and the datasets they read, when they belong to your organization.

To export everything in an engine project, with everything it needs found and ticked for you, use the project's **Pack** tab instead: see [Make a pack of a project](engine-projects.md#making-a-pack-of-a-project).

Exported packs are unsigned. To sign one, see [Signing](#signing-and-trust).

## For administrators

These settings live in the Huxley server's configuration, not in the web app. See [Configuration](configuration.md) for where configuration goes.

### Registries

Add the registries your server browses. With Docker Compose, set this in `.env`:

```sh
HUXLEY_PACK_REGISTRIES='[{url="https://packs.usehuxley.io/index.json", key="hxfp_…"}]'
```

Otherwise, in the configuration file:

```toml
[[packs.registries]]
url = "https://packs.contoso.example/index.json"
key = "hxfp_…"   # optional: the registry key's fingerprint; the index must then be signed by it
```

or the environment variable `HUXLEY_PACKS__REGISTRIES` with the same value as above. [packs.usehuxley.io](https://packs.usehuxley.io) shows its registry key and the key its packs are signed with. While Huxley is pre-release, it's there for testing.

A registry adds two checks to every install:

- **The download must match the index.** The index lists each pack's SHA-256 hash, and a file that doesn't match, or whose manifest names a different pack or version, is refused.
- **The index can be signed.** With `key` set, Huxley fetches `index.json.sig` and refuses the index unless the registry's key signed it, so nobody can swap packs or hashes in transit or on the server. The registry card then shows **Signed index**.

The registry key is about where the list came from; trusted keys (below) are about who wrote each pack. Indexes are cached for five minutes.

### Trust a publisher key

To show a publisher's packs (your own, a partner's, or Huxley's on an offline server) as **Signed, trusted**, add their key fingerprint. With Docker Compose, in `.env`:

```sh
HUXLEY_PACK_TRUSTED_KEYS='["hxfp_…"]'
```

Or in the configuration file:

```toml
[packs]
trusted_keys = ["hxfp_…"]
```

or `HUXLEY_PACKS__TRUSTED_KEYS='["hxfp_…"]'`.

### Host your own registry

A registry is just a folder of signed `.hxpack` files with an index, served over HTTPS from anything that serves static files: object storage, GitHub Pages or nginx.

```sh
huxley pack index ./packs --base-url https://packs.contoso.example --name "Contoso packs" --key registry.key
```

This checks each pack as an install would, then writes `index.json` (every version of every pack, with its SHA-256, size, signer and contents) and, with `--key`, `index.json.sig`. Re-run it when you add a version, and keep old versions in the folder so servers can still review them.

## Technical details

### Signing and trust

```sh
huxley pack keygen --out contoso-packs.key        # keep this file secret
# prints hxfp_…: the key's fingerprint, which servers trust
huxley pack fingerprint --key contoso-packs.key   # prints it again later
huxley pack sign onboarding-1.0.0.hxpack --key contoso-packs.key   # sign or re-sign a pack
```

`huxley pack sign` also takes `--publisher` (default: the manifest's publisher) and `--out` (default: in place).

Signatures are hybrid: Ed25519 and ML-DSA-65, a post-quantum algorithm, and both must verify (ADR-120). The public key travels inside each signature; servers only need its fingerprint (`hxfp_…`, a SHA-256 of the public key). A broken signature fails outright.

### Building a pack from a folder

Make a folder with `pack.yaml`, which is the manifest without `files`, and the content folders:

```yaml
apiVersion: usehuxley.io/v1
kind: Pack
key: contoso/hello
name: Hello pack
version: 1.0.0
publisher: Contoso
description: A greeting workflow and its form.
contents:
  workflows: [hello]
  forms: [hello]
project:              # optional: an engine project, with knowledge/<NN>-<slug>.md pages
  key: hello
  name: Hello
```

```sh
huxley pack build ./hello --out hello.hxpack --key contoso-packs.key
huxley pack inspect hello.hxpack --trust hxfp_…
```

Without a Huxley server installed, the standalone `huxley-pack` command takes the same subcommands; see [Writing packs](pack-authoring.md#test-it).

### The format

A `.hxpack` file is a zip:

```text
manifest.json              what it is, what it adds, and every file's SHA-256
signature.json             optional: an Ed25519 + ML-DSA-65 signature over manifest.json
integrations/<key>.yaml    an OpenAPI spec (plus optional <key>.overlay.json)
workflows/<key>.yaml       an HWF workflow
forms/<key>.yaml           a form document (kind: Form; spec: schema, ui, action_for, portal, portal_category)
scripts/<key>.yaml         a script document (kind: Script; spec: language, parameters), with scripts/<key>.ps1, .py or .js
snippets/<key>.yaml        a snippet document (kind: Snippet; spec: format, content)
reports/<key>.yaml         a report document (kind: Report)
report-blocks/<key>.yaml   a report block document (kind: ReportBlock)
widgets/<key>.yaml         a dashboard widget document (kind: Widget)
dashboards/<key>.yaml      a shared dashboard (kind: Dashboard), installed after the widgets it places
kb-templates/<key>.yaml    a knowledge template: { name, description, title, body, visibility, tags }
templates/<key>.yaml       a workflow template
datasets/<key>.json        a dataset definition: { name, description, tags, columns, primaryKey }
frameworks/<key>.json      a compliance framework: a Huxley framework document or an OSCAL catalog
standards/<key>.json       advisory standards: {"standards": [...]}
knowledge/<NN>-<slug>.md   the engine project's knowledge pages, in order (needs the manifest's project)
docs/…                     anything you'd like to include for readers
```

- The manifest's `key` is `<owner>/<name>` (lowercase), and its `version` is semver.
- The optional `connections` lists the connections its workflows need: `[{ "alias", "integration", "description" }]`. A workflow step's `connection:` names one by its `alias`, and each install binds the alias to one of the organization's connections to the `integration` (a key). See [Writing packs](pack-authoring.md#connections).
- The optional `project` is the engine project the items go in: `{ "key", "name", "description" }`. Its knowledge pages start with YAML frontmatter giving the page's `title` (and `slug`, if the file name doesn't give it), then the page's markdown; `NN` keeps their order.
- Forms, scripts and snippets are documents with the same envelope as a workflow (ADR-130): `apiVersion: usehuxley.io/v1`, `kind`, `metadata` (`key`, which must match the file name, `name`, `description`, `tags`) and `spec`.
- `metadata.tags` are [tag](folders.md#tags) names. Installing adds them, making any tag the server doesn't have yet, and leaves tags people added alone; an upgrade takes off tags the new version no longer gives.
- **Reading a pack is strict:** at most 20 MB and 500 files; every path must be in the folders above; every listed file must be there with its hash; and no unlisted files are allowed. Because the signature covers the manifest's exact bytes and the manifest lists every file's hash, any change to any file is caught.

```yaml
# forms/new-starter.yaml
apiVersion: usehuxley.io/v1
kind: Form
metadata:
  key: new-starter
  name: New starter
  tags: [Onboarding]
spec:
  schema:
    type: object
    required: [name]
    properties:
      name: { type: string, title: Their name }
  ui:
    order: [name]
  action_for: contact
```

### API

| Endpoint | What it does |
|---|---|
| `GET /api/v1/packs?orgId=` | Installed packs |
| `POST /api/v1/packs/uploads?orgId=` | Upload a `.hxpack` (the raw file); returns the review |
| `POST /api/v1/packs/uploads/{id}/install` | Install a reviewed upload; takes `replaceOverlays`, `replaceDrafts`, `replaceSettings` and `archiveRemoved` for the upgrade choices, and `connections` (alias: connection id) |
| `GET /api/v1/packs/connections?orgId=` | The connections installed packs need, the ones each could use, and the one chosen |
| `PUT /api/v1/packs/connections` | Choose an installed pack's connection (`{ orgId, packKey, alias, connectionId }`; `connectionId: null` to clear it) |
| `GET /api/v1/packs/registry?orgId=` | The configured registries and their packs |
| `POST /api/v1/packs/registry/review?orgId=` | Review a registry pack (`{ registry, key, version }`) |
| `GET /api/v1/packs/history?orgId=`, `POST /api/v1/packs/history/{id}/review?orgId=` | Earlier versions, for rolling back |
| `POST /api/v1/packs/export` | Export a pack |

The review lists each item's `files`, and for upgrades its `changes`, `workflowImpact` and `integrationImpact`. Installs are audited as `pack.installed`, and changed connections as `pack.connection_bound`. Uploads are kept for a day, for reviewing.
