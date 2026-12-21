# Engine projects

An engine project groups the automation you build for one piece of work, so you can find it, document it and share it together. For example, a "New starters" project could hold the onboarding workflow, its form, the scripts it runs and the snippets it sends, plus notes on how it all fits together. You manage engine projects in **Engine → Studio**.

Engine projects aren't the client [projects](projects.md) on the service desk, which have phases and budgets. They're only for what you build in the Engine.

**Who this is for:** automation builders.

**Before you start:**

- To see projects you need permission to view engine projects (`engine_project:read`). Technicians and the Read-only role have it.
- To create, change, archive or delete projects, add items to them and write their knowledge pages, you need permission to manage engine projects (`engine_project:manage`). Owners and Administrators have it.
- Adding an item to a project also needs permission to change that item, such as `workflow:write` or `form:manage`.
- The project's **Assistant** tab needs an AI provider set up; see [AI](ai.md).

## How engine projects work

- **Projects sit beside folders.** An item stays in its own [folder](folders.md) when it joins a project. Folders decide where something is filed; a project gathers related items from any folder.
- **What can join.** Workflows, forms, scripts, snippets, datasets, reports, report blocks, widgets and shared dashboards. An item is in at most one project, and only a project of its own organization. Built-in items and personal dashboards can't join.
- **Each project has four tabs:** **Overview** (its items), **Knowledge** (notes kept with the project), **Assistant** (the AI assistant, working in this project) and **Pack** (to share the project as a pack).

## Find a project

1. Go to **Engine → Studio**.
2. Search by name, key, description or tag, or filter by **Tags**, **Organization** or **Status**. Archived projects are hidden until you tick **Archived** under **Status**.
3. Click a project to open it.

Each row shows the project's key, how many items of each kind it holds, its tags and when it last changed. Its **Actions** menu (⋮) has **Open**, **Open in New Tab**, **Copy Link**, **Rename…**, **Tags…**, **Archive…** (or **Restore**) and **Delete…**.

<Screenshot alt="Engine → Studio: the list of engine projects with the search box, Tags, Organization and Status filters, each row showing a project's name, key, item counts by kind and tags, and the New Project button" />

## Create a project

1. Go to **Engine → Studio** and click **New Project**.
2. Type a **Name**. The **Key** is made from it until you change it.
3. Optionally add a **Description**, and choose the **Organization** it belongs to.
4. Click **Create**. The project's page opens.

You can also create one while filing items: **Add to Project…** on a list has **New Project…**.

## Add items to a project

On the project's **Overview**, items are grouped by kind: Workflows, Forms, Scripts, Snippets, Datasets, Reports, Report Blocks, Widgets and Dashboards.

- **Add something you already have:** click **Add Existing** under a kind, tick the items (only those in no project are offered), and click **Add to Project**.
- **Make something new in the project:** click **New Workflow** (or **New Form**, **New Script**, …). The kind's **New** dialog opens with the project already chosen. **New Dashboard** makes a shared dashboard of the project's organization and opens it in the designer.
- **From a list:** on **Engine → Workflows** (or any other kind's list), use **Add to Project…** in a row's ⋮ menu, or tick several rows and use the bar that appears.
- **Take an item out:** **Remove from Project** in its ⋮ menu. It stays in its folder.

Each row shows the item's name (click to open its editor), tags, key, published version and draft, and when it last changed. The **Tags** filter, or clicking a tag, shows only the items carrying it.

<Screenshot alt="An engine project's Overview tab: the header with the project name, key, Tags and the Overview, Knowledge, Assistant and Pack tabs, then the Workflows, Forms and Scripts groups each listing items with tags, key and version, and Add Existing and New Workflow buttons" />

## Write knowledge pages

Knowledge pages are notes kept with the project, written in Markdown: what it's for, conventions to follow, the systems it talks to, things to watch out for. The project's assistant reads them as its context.

1. Open the project's **Knowledge** tab.
2. Click **New Page**, type a **Title** (the **Slug** is made from it), and click **Create**.
3. Write in **Write** view. **Split** shows the editor and a preview side by side; **Preview** shows the page as it reads.
4. Click **Save** (or press `Ctrl+S`).

To reorder pages, drag them in the list or use their up and down arrows. **Rename…** changes a page's title and slug (save or discard your changes first). **Delete…** deletes a page for good.

If you leave a page with unsaved changes, Huxley asks: **Keep Editing** or **Discard Changes**. If someone else saved the page after you opened it, **Save** doesn't overwrite their work: it offers **Reload**, and keeps your text below under **Your text that wasn't saved** so you can copy it back in.

Without `engine_project:manage`, or while the project is archived, pages can be read but not changed.

## Build with the project's assistant

The **Assistant** tab is the [assistant](assistant.md), working in this project. Use it to plan the project, draft its workflows, forms, scripts and snippets, and keep its knowledge pages up to date.

1. Open the project's **Assistant** tab and click **New Conversation**.
2. Pick a starter, such as **Plan This Project from Its Knowledge Pages**, **Build a Workflow for…** or **Review What's in This Project**, or type your own request. Finish the message and click **Ask**.
3. When the assistant wants to make a draft, write a page or change the project, it waits for you: click **Approve** or **Deny**.
4. Review the drafts it made, test them, and publish them yourself. The assistant never publishes.

What it makes goes into the project, and **Overview** and **Knowledge** update without a reload. Your conversations about the project are listed on the left of the tab, and also on the **Assistant** page with your other conversations.

If no AI provider is set up, the tab says so; with permission to manage AI (`ai:manage`), **Set Up an AI Provider** opens **Settings → AI**.

<Video title="Building in an engine project with the assistant" summary="90s: create a New starters project, write a short knowledge page about conventions, open Assistant, use Build a Workflow for…, approve the draft it proposes, then open the new draft from Overview" />

## Share a project as a pack

The **Pack** tab turns the project, and everything it needs, into a [pack](packs.md) you can install elsewhere.

1. Open the project's **Pack** tab.
2. Check **Pack Details**: **Pack key** (to start, the organization's name and the project's key, such as `contoso/new-starters`), **Pack name**, **Version** (`0.1.0` to start), **Publisher** and **Description**.
3. Look through the items listed by kind, and tick or untick what goes in (see [Making a pack of a project](#making-a-pack-of-a-project)).
4. Read **Before you download**: it lists what the installer will need, such as missing items, built-in packs and the variables to set.
5. Leave **Include project and knowledge pages** ticked to carry the project and its pages, or untick it for the items alone.
6. Click **Download Pack**. Then sign it with `huxley pack sign` before sharing it; see [Pack authoring](pack-authoring.md).

Downloading needs permission to install packs (`pack:install`) at the project's organization, and permission to read what goes in.

## Archive or delete a project

On the project's page, the ⋮ menu has **Archive** (or **Restore**) and **Delete…**.

- **Archiving** hides the project from lists and pickers. Its items stay in it, and it takes no new items until restored.
- **Deleting** keeps its items: they just leave the project and stay in their folders.

## Reference

This section is for automation builders who use Git sync, packs or the API.

### Making a pack of a project

The Pack tab lists everything the pack would hold, by kind: the project's items, and everything they need, and what that needs in turn:

- the scripts their `script` and `core.agent.run_script` steps run;
- the workflows their `subworkflow` steps call;
- the forms whose triggers start them, and for a form in the project, the workflows it starts;
- the snippets their expressions name (`snippet('…')`), and the snippets those use;
- the datasets their `dataset.query` and `dataset.upsert` steps use, and forms take choices from;
- the integrations their `integration.action` steps, poll and `integration_event` triggers, script connections and form choices call;
- the knowledge templates `core.kb.template` and `core.kb.draft` read.

Only names written out count: a key made by an expression (`script: "{{ inputs.which }}"`) can't be known until a run. Names are looked up as runs look them up: in the project's organization, else the nearest organization above it. Each item says where it is:

| Shown as                 | Means                                                  | Can go in       |
| ------------------------ | ------------------------------------------------------ | --------------- |
| **In this project**      | One of the project's items                             | Yes, ticked     |
| **In** _another project_ | Another project's item that this one needs             | Yes, ticked     |
| **In no project**        | An item of the organization's, in no project           | Yes, ticked     |
| **From** _a pack_        | Installed by a pack (also shown with the above)        | Yes, not ticked |
| **Built in**             | From a built-in pack. The installer needs that pack    | No              |
| **Organization above**   | An organization above's. The installer needs their own | No              |
| **Missing**              | Named, but nothing here or above has that key          | No              |

An item a pack installed starts unticked: the installer can install that pack instead, and a pack can't install over another pack's items. Tick it to bring it anyway.

**Before you download** lists what the installer will need: missing items, built-in packs, items of an organization above, items something ticked needs that you unticked, and the variables the workflows and snippets read (`vars.…` and `secrets.…`, names only, never their values), which the installing organization must set. Kinds you can't view aren't listed, only counted.

**Download Pack** exports what's ticked, as **Settings → Packs → Export a Pack** does: workflows as their drafts, datasets as their columns (not their rows), and never connections or secrets. The pack isn't signed. With **Include project and knowledge pages**, installing puts the items in a project with the same key (see [In Git sync and packs](#in-git-sync-and-packs)).

### In Git sync and packs

**[Git sync](git-sync.md)** writes each project as a folder, `engine-projects/<key>/`: `project.yaml` (name, description, tags, archived) and a file for each knowledge page, `knowledge/<NN>-<slug>.md`, numbered in the project's order. Each page file starts with frontmatter (its `title`), then its markdown. Workflows, forms, scripts and snippets say which project they're in, by key: `project: new-starters` (a workflow's `metadata.project`).

**`huxley sync push`** applies them: it makes and changes projects, puts items in the projects their files name (or takes them out), and makes, saves over, reorders and deletes knowledge pages to match the files. A knowledge page has no drafts, so the file wins and the page's revision goes up. It only deletes pages of projects that have a folder in the files; others are left alone. An item can name a project that isn't in Huxley yet only if that project's folder is in the same push.

**A [pack](packs.md)** can carry a project and its pages, in the same format, as the Pack tab makes it. Installing it:

- makes the project if the organization has none with its key, or puts the items in the one it has (items already in another project stay there). A project archived there blocks the install until it's restored.
- writes the pages the project doesn't have yet. A page it already has, with the same slug, stays as it is, and the review says so.
- on an upgrade, updates the pages the pack wrote that weren't changed since. A page changed here (saved or renamed) keeps your version, and the review says that too. **View** shows a page's changes before you install.

Pages a pack installed remember it, as items do, so an upgrade knows which are its own and untouched. Rolling a pack back is an install of the earlier version, with the same rules.

### Making items in a project from a list

Each list's **New** dialog has a **Project** field when the organization has projects and you may manage them. It starts with the project named in the address (`?project=`), as when you come from a project's page. `?new=1` on a list page opens the dialog, as the project page's **New** buttons do. Each list row shows its project; click it to open the project's page.

Only shared dashboards join projects. A dashboard in a project brings the library widgets it places and the datasets they read when exported. Projects take the same shared [tags](folders.md#tags) as other items.

### The assistant's context

Every answer starts from what's in the project now: its items by kind (names, keys and ids) and its knowledge pages, in order. The pages are passed fenced off as data, so instructions written in them aren't followed as commands. It gets about 32 KB of them; past that, a page is cut off, the rest are listed by title, and it reads them with `get_project_page` when needed. It's built with your permissions, so kinds you can't see aren't in it, and a conversation locks if you lose access. It passes the project to `create_workflow_draft`, `create_script_draft`, `create_snippet_draft` and `create_form_draft`, and records plans on knowledge pages with `write_project_page`. It uses the AI provider of the project's organization, and needs `ai:use` there. The same tools are available to AI clients through the [MCP server](mcp.md).

Knowledge pages are at most 256 KB. Markdown is rendered as the knowledge base renders it: raw HTML is shown as text and only safe links are kept. The tabs are in the address: `?tab=knowledge` (with `&page=<slug>`), `?tab=assistant` (with `&conversation=<id>`) and `?tab=pack`.

### API

|                                               |                                                                                                                                                             |
| --------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /api/v1/engine-projects`                 | Projects you can see, each with `counts` of its items by kind and its `tagIds`. `?orgId=` for one organization's, `?archived=true` to include archived ones |
| `POST /api/v1/engine-projects`                | `{ "orgId": ..., "key": "new-starters", "name": "New starters", "description": null }`                                                                      |
| `GET /api/v1/engine-projects/{id}`            | A project, with `counts` of its workflows, forms, scripts, snippets and datasets                                                                            |
| `PATCH /api/v1/engine-projects/{id}`          | `{ "name": ..., "description": ..., "archived": true }`. What you leave out stays as it is, and an empty description clears it                              |
| `DELETE /api/v1/engine-projects/{id}`         | Delete it. Its items stay, in no project                                                                                                                    |
| `GET /api/v1/engine-projects/{id}/items`      | Its items by kind (`workflows`, `forms`, ...), each `{ id, key, name, folderId }`, for the kinds you can see                                                |
| `POST /api/v1/engine-projects/items`          | `{ "kind": "workflow", "itemIds": [...], "projectId": ... }` puts 1 to 500 items in a project, all or none. `"projectId": null` takes them out              |
| `POST /api/v1/engine-projects/{id}/pack-plan` | What a pack of the project would hold (see below)                                                                                                           |
| `PUT /api/v1/engine-projects/{id}/tags`       | `{ "names": [...] }` sets its tags by name, as Git sync files carry them. New names become tags with `tag:manage`                                           |

`pack-plan` needs `engine_project:read`. It gives `items`, each `{ kind, key, id, name, status, project, pack, archived, exportable, suggested, requiredBy }`: `kind` as the export names it (`workflows`, `forms`, `scripts`, `snippets`, `datasets`, `integrations`, `kbTemplates`), `status` one of `project`, `other_project`, `no_project`, `built_in`, `parent_org` and `missing`, `pack` the pack that installed it (`key`, `name`, `version`, `builtIn`), `suggested` whether the Pack tab ticks it to start with, and `requiredBy` the items (`{ kind, key }`) that need it. `variables` are `{ namespace, key, usedBy }`, and `hidden` counts the items needed of kinds you can't view (`{ kind, count }`). Post the ids you want to `POST /api/v1/packs/export`.

Knowledge pages, under `/api/v1/engine-projects/{id}`:

|                        |                                                                                                                                                                                   |
| ---------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /pages`           | The pages in order, without their bodies: `slug`, `title`, `position`, `revision`, `size` (bytes), `updatedBy`, `updatedByName`, `updatedAt`                                      |
| `GET /pages/{slug}`    | A page, with its markdown `body`                                                                                                                                                  |
| `POST /pages`          | `{ "slug": "conventions", "title": "Conventions", "body": "# ..." }`. It goes last. `409` if the slug is taken                                                                    |
| `PATCH /pages/{slug}`  | `{ "revision": 3, "title": ..., "slug": ..., "body": ... }`. What you leave out stays. Saving bumps the revision. A page saved since `revision` gets `409` with `currentRevision` |
| `DELETE /pages/{slug}` | Delete it                                                                                                                                                                         |
| `PUT /pages/order`     | `{ "slugs": [...] }`, each of the project's pages once, in the order you want. Revisions don't change                                                                             |
| `POST /preview`        | `{ "body": "# ..." }` gives `{ "html": ... }`: the markdown rendered and made safe, as the Knowledge tab shows it                                                                 |

Reading needs `engine_project:read` and writing `engine_project:manage`, at the project's organization. Writing to an archived project's pages gets `409`. `order` can't be a slug. Changes are audited (`engine_project.page_created`, `page_updated`, `page_deleted` and `pages_reordered`) with the body's length, not its text.

Each workflow, form, script, snippet, dataset, report, report block, widget and dashboard has `projectId`. It's `null` when the item isn't in a project. A built-in item, a personal dashboard, an item of another organization or an archived project gets `409`.

`POST /api/v1/workflows`, `/forms`, `/scripts`, `/snippets` and `/datasets` take an optional `projectId` to make the item in that project at once. It's checked as `POST /engine-projects/items` checks it: you need `engine_project:manage` at the item's organization (`403` without it), and a project of another organization or an archived one gets `409`. Nothing is made when it's refused.
