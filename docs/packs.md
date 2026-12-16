# Packs

A **pack** bundles integrations, workflows, forms, scripts, snippets, knowledge templates, workflow templates, datasets, compliance frameworks and advisory standards so they can be shared between instances, by Huxley, MSPs and the community (design doc §6.6, ADR-028). This page covers installing, exporting and signing packs, the built-in packs, and the format.

## Installing a pack

In **Settings → Packs**, choose the organization, then upload a `.hxpack`. Before anything changes, you see the review:

- what it adds, and for each item whether it **adds** it, **updates** something this pack installed before, or **conflicts** with something else of the same key
- **what's in each item**: **View** opens it as the pack has it, before anything is installed. A workflow shows on a read-only canvas (select a step for its settings) and as YAML, a form as it'll be filled in and as JSON, and scripts, snippets, integrations and the rest as their files. The API's review lists each item's `files` (path, language, text).
- **where it connects**: the hosts of its integrations and of literal URLs in its HTTP and GraphQL steps
- the **scripts** it adds, which run in sandboxes on your runners
- **who signed it**, with a warning if it's unsigned or signed by a key this instance doesn't trust

Things to know about installing:

- **Workflows arrive published, with their triggers switched off.** Only `manual` triggers stay on, so nothing runs on its own: switch a trigger on (select **Start** on the canvas, then **Starts runs**) and publish to put it to work. A workflow with problems, or one that calls an integration action the organization doesn't have, stays a draft to fix. Each version installed is noted "From pack …".
- **Where they go:** a built-in pack's workflows go into a folder named after the pack inside the organization's System folder, and another pack's into a folder named after the pack inside a top-level **Packs** folder (see [Folders](folders.md)). Their forms, scripts, snippets and datasets are filed the same way, in each kind's own folders.
- **Engine projects:** a pack can carry an [engine project](engine-projects.md) (its key, name and description) and the project's knowledge pages. The review's **Engine project** section says what happens:
  - **Makes the project** when the organization has none with its key. The pack's items go in it, and its pages are written.
  - **Puts the items in the project** when the organization has one with that key already. Its name and description stay as they are. Items already in another project stay there. Pages it doesn't have yet are added, and a page it has with the same slug stays as it is (**Stays**, "A page here already has this slug").
  - An **archived** project with the key blocks the install until it's restored.
  - Each page is listed with **Adds**, **Updates**, **No changes** or **Stays**, and **View** opens it as the pack has it (with **What changes** when it differs from the page here).
- **Packs never overwrite** what they didn't install. A conflict blocks the install until you rename or remove the other item.
- **Upgrading** (uploading a newer version) updates what the pack installed, in place:
  - forms, scripts, snippets, reports and report blocks get a new published version, unless they're unchanged
  - workflows get a new published version: triggers that are on in the live version stay on, and new ones arrive off
  - integration specs are updated. When the pack's overlay differs from yours, the review shows both (under **View**) and you choose: tick **Replace this integration's overlay with the pack's**, or leave it unticked to keep yours. The API takes them as `replaceOverlays` (integration keys) when installing.
  - the pack's templates are replaced, and its knowledge templates updated (keeping the category chosen here)
  - dataset definitions are changed to match (new columns added); their rows are kept
  - items an older version had and the new one doesn't are listed under **No longer in the pack**. They stay as they are; tick **Archive it** for a workflow, form, script or snippet you no longer want (`archiveRemoved`)
  - **unpublished changes are kept:** a workflow, form, script or snippet with a draft that isn't published is left as it is, draft and all, and not upgraded. Tick **Replace them with the pack's version** to upgrade it anyway (`replaceDrafts`); drafts keep no history, so that draft is gone
  - **your settings are kept:** a form's name, description and where it's offered (Action, portal), and a snippet's name and description, stay as you set them. Tick to take the pack's (`replaceSettings`); **View** shows both. A snippet's format always follows its content
  - tags the installed version gave an item and the new one doesn't come off; tags you added stay
  - **knowledge pages the pack wrote** are updated, unless they were changed here since (any save, or a rename, counts). Those stay as they are and the review says so ("Changed here since the pack installed it"). Pages a newer version no longer has stay too, listed as "No longer in the pack". Pages never have drafts, so there's nothing to choose: the pack's page is written only over its own, untouched copy
  - the review marks items **changed here** since the pack installed them: published changes are replaced by a new version (yours stay in the history), and a knowledge template's changes are replaced
- **What an upgrade changes:** each updated item says how many of its files change (or **No changes**), and **View** opens on **What changes**: every changed file as installed and as the pack has it, line by line (structured files are compared as YAML, so only real changes show; a workflow is compared as it'll be installed, triggers switched as they'll be). A workflow also shows what it changes in its inputs and outputs and the workflows that call it that would break; an integration, the actions added, removed, renamed or changed and the published workflows it would break. Items like that are marked **Breaking**. The API's review has these as each item's `changes`, `workflowImpact` and `integrationImpact`.
- **Warnings before upgrading:** the review says when the version is **older** than the one installed or the **same** one, and when it's signed by **another key** than the installed version, or not signed when the installed one was (or isn't the built-in pack when the installed one was). Check with the publisher before going ahead.
- **Newer versions:** an installed pack shows **Update available** when a built-in pack or a configured registry offers a newer version, and the built-in list's button says **Review the update to …**.
- **Rolling back:** each version installed in an organization is kept (the five most recent). An installed pack offers **Roll Back to …** for the earlier ones: the earlier version is checked again and reviewed like any other (marked older than the one installed, with what would change), and **Roll Back** installs it. Items keep their own histories too. The API is `GET /api/v1/packs/history?orgId=` and `POST /api/v1/packs/history/{id}/review?orgId=`.
- **Where versions came from:** each version a pack saves, and each workflow draft it adds, records the pack and its version. Version histories show it ("From Widgets 1.3.0"), and a workflow draft edited after install says so ("edited here").
- **Permissions:** installing needs `pack:install` _and_ the permissions for what the pack adds (`integration:manage`, `form:manage`, `script:manage`, `dataset:manage`, `workflow:write`, and `engine_project:manage` for a pack with a project). A pack never lets anyone do more than they could by hand.
- Installs are audited (`pack.installed`). Uploads are kept for a day, for reviewing.

To trust your own or a partner's signing key, list it in the server config:

```toml
[packs]
trusted_keys = ["hxfp_…"]
```

Or set `HUXLEY_PACKS__TRUSTED_KEYS='["hxfp_…"]'` in the environment.

The API is `POST /api/v1/packs/uploads?orgId=` (the raw file; it returns the review), `POST /api/v1/packs/uploads/{id}/install`, and `GET /api/v1/packs?orgId=`.

## From a registry

A **pack registry** is a folder of packs on a web server, with an index listing them (ADR-093). An MSP might host one for its own packs, and a community registry can host shared ones. Configure the registries an instance browses:

```toml
[[packs.registries]]
url = "https://packs.contoso.example/index.json"
key = "hxfp_…"   # optional: the registry key's fingerprint; then its index must be signed by it
```

Or `HUXLEY_PACKS__REGISTRIES='[{url="https://packs.contoso.example/index.json", key="hxfp_…"}]'`. With Docker Compose, set `HUXLEY_PACK_REGISTRIES` and `HUXLEY_PACK_TRUSTED_KEYS` in `.env` instead.

The community registry is at [packs.usehuxley.io](https://packs.usehuxley.io), which shows its registry key and the key its packs are signed with. While Huxley is pre-release, it's there for testing.

Each registry gets a card in **Settings → Packs** listing its packs. For each one it shows:

- the versions it offers, newest first;
- who published it, and whether it's signed by a key this instance trusts;
- what's installed in the organization, and when a newer version is available.

**Review** downloads the version you pick and shows the same review as an upload, so everything above about installing applies. A registry adds two checks of its own:

- **The download must match the index.** The index lists every pack's SHA-256, and a file that doesn't match is refused. So is a file whose manifest names a different pack or version.
- **The index can be signed.** With `key` set, Huxley fetches `index.json.sig` and refuses the index unless the registry's key signed it, so nobody can swap packs or hashes in transit or on the server. Packs keep their own signatures too. Trust (`packs.trusted_keys`) is about who wrote a pack; the registry key is about where its list came from.

Indexes are cached for five minutes. The API is `GET /api/v1/packs/registry?orgId=` and `POST /api/v1/packs/registry/review?orgId=`, with `{ registry, key, version }`.

### Hosting a registry

Put your signed `.hxpack` files in a folder and index it:

```sh
huxley pack index ./packs --base-url https://packs.contoso.example --name "Contoso packs" --key registry.key
```

That checks each pack as an install would, then writes:

- `index.json`: every version of every pack, with its SHA-256, size, signer and contents;
- `index.json.sig`: the index's signature, written only with `--key`.

Serve the folder over HTTPS from anything that serves static files: object storage, GitHub Pages, nginx. Re-run the command when you add a version, and keep old versions in the folder so instances can still review them.

## Built-in packs

Some packs ship inside the Huxley binary: `huxley/servicedesk-email`, the service desk's _Poll mailboxes_, _Email to ticket_ and _Email replies_ workflows, `huxley/servicedesk-dispatch`, its _Dispatch tickets_ workflow, `huxley/servicedesk-notifications`, which tells technicians about assignments, replies and SLAs, `huxley/servicedesk-chat`, which posts urgent tickets and missed SLAs to Slack or Teams, `huxley/servicedesk-search`, which embeds tickets for searching by meaning, and `huxley/knowledge-search`, which does the same for published articles, and `huxley/timesheet-reminders` (see [Timesheets](workforce.md#timesheets)). They ship inside the binary, so they're trusted by construction, and the review labels them **Built in**.

Review one under **Settings → Packs → Built-in packs**. It's recorded as an installed pack, so when a newer Huxley ships a newer version, it arrives as an upgrade you review.

## Integration packs

Integrations don't ship inside Huxley. Huxley publishes its own as packs in the community registry, [packs.usehuxley.io](https://packs.usehuxley.io), signed by its publisher key:

- `huxley/msgraph`: Microsoft Graph, for Microsoft 365, Entra ID and Intune. Mailbox polling, calendar sync and the Microsoft 365 compliance tests use it.
- `huxley/slack`: Slack.
- `huxley/cwautomate`: ConnectWise Automate (see [ConnectWise Automate](cwautomate.md)).
- `huxley/immybot`: ImmyBot (see [ImmyBot](immybot.md)).
- `huxley/quickbooks` and `huxley/xero`: accounting sync (see [QuickBooks Online](quickbooks.md) and [Xero](xero.md)).

With the registry configured ([From a registry](#from-a-registry)), they're listed under **Integrations → From pack registries** and in **Settings → Packs**. Without one, for example on an instance with no internet access, download the `.hxpack` from the registry's site and upload it under **Settings → Packs**: the review is the same, and it's trusted once the publisher key is in `packs.trusted_keys`. Their source lives in the Huxley repository under `packs/`.

## Exporting a pack

**Settings → Packs → Export a pack** bundles the organization's integrations (with their overlays), workflows (their drafts), forms, scripts, snippets, reports and report blocks (their published versions), knowledge templates (without their category) and datasets (their columns and primary key, never their rows) into an unsigned `.hxpack`. Connections, credentials and secrets are never included. Exporting needs `pack:install`, plus read access to what you export.

An [engine project's](engine-projects.md#making-a-pack-of-a-project) **Pack** tab exports the same way, with the project's items and everything they need found and ticked for you. With **Include project and knowledge pages** ticked (it is to start with), the pack also carries the project and its knowledge pages (`projectId` in the API).

To sign it, use your key:

```sh
huxley pack sign onboarding-1.0.0.hxpack --key contoso-packs.key
```

A dashboard you choose brings the library widgets it places and the datasets they read, when they're your organization's: install it elsewhere and it shows the same numbers. Widgets found from an organization above stay out; the installing organization needs its own.

The API is `POST /api/v1/packs/export`.

## The format

A `.hxpack` file is a zip:

```text
manifest.json              what it is, what it adds, and every file's SHA-256
signature.json             optional: an Ed25519 + ML-DSA-65 signature over manifest.json
integrations/<key>.yaml    an OpenAPI spec (plus optional <key>.overlay.json)
workflows/<key>.yaml       an HWF workflow
forms/<key>.yaml           a form document (kind: Form; spec: schema, ui, action_for, portal, portal_category)
scripts/<key>.yaml         a script document (kind: Script; spec: language, parameters), with scripts/<key>.ps1, .py or .js
snippets/<key>.yaml        a snippet document (kind: Snippet; spec: format, content) (see Snippets)
reports/<key>.yaml         a report document (kind: Report; spec: record, page, parameters, data, blocks or template) (see Reports)
report-blocks/<key>.yaml   a report block document (kind: ReportBlock; spec: blocks or template)
widgets/<key>.yaml         a dashboard widget document (kind: Widget; spec: query, fixedRange, visual, size, portal)
dashboards/<key>.yaml      a shared dashboard (kind: Dashboard; spec: range, cells), installed after the widgets it places
kb-templates/<key>.yaml    a knowledge template: { name, description, title, body, visibility, tags } (see Knowledge base)
templates/<key>.yaml       a template, in the built-in templates' format
datasets/<key>.json        a dataset its workflows write to: { name, description, tags, columns, primaryKey }
frameworks/<key>.json      a compliance framework: a Huxley framework document or an OSCAL catalog (see Compliance)
standards/<key>.json       advisory standards: {"standards": [...]} (see Advisory)
knowledge/<NN>-<slug>.md   the engine project's knowledge pages, in order (needs the manifest's project)
docs/…                     anything you'd like to include for readers
```

The manifest's optional `project` is the engine project the items go in: `{ "key": "new-starters", "name": "New starters", "description": "…" }`. Its knowledge pages are `knowledge/<NN>-<slug>.md`, as [Git sync](git-sync.md#engine-projects) writes them: `NN` keeps their order (`01`, `02`, …), and each file starts with YAML frontmatter, the page's `title` (and its `slug`, if the file's name doesn't give it), then the page's markdown:

```markdown
---
title: Conventions
---
- Keys are kebab-case.
```

Forms, scripts and snippets are documents with the same envelope as a workflow ([ADR-130](adr/0130-item-documents.md)): `apiVersion: usehuxley.io/v1`, `kind`, `metadata` (`key`, which must match the file's name, `name`, `description`, `tags`) and `spec`:

```yaml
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

`metadata.tags` are optional [tag](folders.md#tags) names. Installing adds them to the item, making any tag the instance doesn't have yet, and leaves tags people added there alone. Exporting writes each item's tags.

The manifest's `key` is `<owner>/<name>` (lowercase, e.g. `contoso/onboarding`), and its `version` is semver. Because the manifest lists every file's hash and the signature covers the manifest's exact bytes, any change to any file is caught, knowledge pages and the project block included.

**Reading a pack is strict.** It must be at most 20 MB and 500 files. Every path must stay in those folders, every listed file must be there with its hash, and there can be no files the manifest doesn't list.

## Signing and trust

```sh
huxley pack keygen --out contoso-packs.key     # keep this file secret
# prints hxfp_…: the key's fingerprint, which instances trust
huxley pack fingerprint --key contoso-packs.key   # prints it again later
```

Signatures are hybrid: Ed25519 and ML-DSA-65, a post-quantum algorithm, and both must verify (ADR-120). A signature stays sound as long as either algorithm holds. The public key travels inside each signature; instances only need its fingerprint (`hxfp_…`, a SHA-256 of the public key).

A pack is one of:

- **trusted**: signed by a key the instance trusts (Huxley's, or one in `packs.trusted_keys`)
- **signed by an unknown key**
- **unsigned**

A broken signature fails. Installing any pack shows what it adds and needs an admin's approval, and packs that aren't trusted say so.

## Building one

For what makes a good pack (keys, versions, upgrades, what to leave out), see [Writing packs](./pack-authoring.md).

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
huxley pack sign hello.hxpack --key contoso-packs.key   # sign (or re-sign) an existing pack
```
