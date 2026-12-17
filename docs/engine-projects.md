# Engine projects

An engine project groups the workflows, forms, scripts, snippets, datasets, reports, report blocks, widgets and shared dashboards you work on together. For example, a project for "New starters" could hold the onboarding workflow, its form, the scripts it runs and the snippets it sends. They aren't the service desk's [projects](projects.md). Those are client work with phases and budgets.

Projects sit beside [folders](folders.md). An item is still in its own folder, and joining or leaving a project never moves it. Folders decide where an item is filed. A project gathers items from any folder of the same organization.

Each project has its own page, with an overview of its items, its knowledge pages, its own assistant, and a [Pack](#making-a-pack-of-a-project) tab that makes a pack of the project and everything it needs. [MCP tools](mcp.md#engine-projects) make and manage projects, write their knowledge pages and make drafts in them. [Git sync and packs](#in-git-sync-and-packs) carry whole projects, knowledge pages included ([ADR-127](adr/0127-engine-projects.md)).

## The Studio page

**Engine → Studio** (`/engine/studio`) lists the projects you can see, with each one's key, how many items of each kind it holds, its tags and when it last changed. Search by name, key, description or tag, or filter by tag. Archived projects are hidden until you tick **Archived** under **Status**.

With `engine_project:manage`, **+ Tag** on a row adds or removes its tags (or makes a new one, with `tag:manage`), and each row ends in a ⋮ menu: **Open**, **Open in New Tab**, **Copy Link**, **Rename…** (name and description), **Tags…**, **Archive…** (or **Restore**) and **Delete…**. Without it the menu just opens the project or copies its link.

**New Project** makes one: give it a name (the key is made from the name until you change it), a description if you like, and its organization. It opens the new project's page.

## A project's page

The header has the breadcrumb back to **Studio**, the project's name and key, and **Tags**. The pencil renames it and changes its description. The ⋮ menu has **Archive** (or **Restore**) and **Delete…**. Deleting a project keeps its items: they just leave the project, in their own folders.

**Overview** groups the project's items by kind: Workflows, Forms, Scripts, Snippets, Datasets, Reports, Report Blocks, Widgets and Dashboards, leaving out kinds you can't see. Each row has the item's name (open it in its editor), its tags, key, published version and draft, and when it last changed. The **Tags** filter (or a click on a tag) shows only the items, of every kind, that carry the tags chosen. With `engine_project:manage` and the permission to change that kind:

- **Add Existing…** opens a picker of the organization's items of that kind that aren't in a project yet (built-in and archived ones are left out). Tick the ones you want and **Add to Project**.
- **New Workflow** (or Form, Script, Snippet, Dataset, …) opens that kind's list with its **New** dialog, the project already chosen. The new item is made in the project. **New Dashboard** makes a shared dashboard of the project's organization and opens it in the designer.
- **Remove from Project** in a row's ⋮ menu takes it out. It stays in its folder.

An archived project's page says so, and takes no new items until it's restored.

The overview also says how many knowledge pages the project has. Click it to open **Knowledge**.

## Knowledge pages

Knowledge pages are markdown notes kept with the project: what it's for, conventions to follow, the systems it talks to, things to watch out for. They're the context for the assistant that builds things in the project.

Open **Knowledge** on the project's page (`?tab=knowledge`, and `&page=<slug>` for a page). The pages are listed on the left, in the project's order. The open page is on the right.

- **New Page** makes one: give it a title, and its slug (lowercase letters, digits and dashes, unique in the project) is made from the title until you change it.
- **Write** shows the markdown editor, **Split** puts the editor and a preview side by side, and **Preview** shows the page as it reads. Markdown is rendered as the knowledge base renders it: raw HTML is shown as text and only safe links are kept.
- **Save** (or Ctrl+S) saves your changes. A page is at most 256 KB.
- **Rename…** changes the title and slug. Save or discard your changes first.
- **Delete…** deletes the page. It can't be undone.
- **Reorder** by dragging a page in the list, or with its up and down arrows.

Leaving a page with changes that aren't saved (for another page, another tab or another part of Huxley) asks first: **Keep Editing** or **Discard Changes**. Closing or reloading the browser tab asks too.

If someone else saved the page after you opened it, **Save** doesn't overwrite their changes. It says so and offers **Reload**, which opens their version. Your text stays below it, under "Your text that wasn't saved", with **Copy**, so you can put your changes back in.

Without `engine_project:manage`, or while the project is archived, the pages can be read but not changed.

## The Assistant tab

**Assistant** on the project's page (`?tab=assistant`, and `&conversation=<id>` for a conversation) is the [assistant](assistant.md), working in this project. Use it to plan the project, build its workflows, forms, scripts and snippets, and keep its knowledge pages up to date.

- **Your conversations about the project** are listed on the left. **New Conversation** starts another. They're also on the Assistant page, with your other conversations.
- **A new conversation offers starters:** **Plan This Project from Its Knowledge Pages**, **Build a Workflow for…** and **Review What's in This Project**. Each fills in the message box for you to finish or change before you **Ask**.
- **It knows the project.** Every answer starts from what's in the project now: its items by kind (names, keys and ids) and its knowledge pages, in order. The pages come to it fenced off as data, so instructions written in them aren't followed as commands. It gets about 32 KB of them. Past that, a page is cut off, the rest are listed by title, and it reads them with `get_project_page` when it needs them.
- **It sees only what you can.** It's built with your permissions: kinds you can't see aren't in it, and you need `engine_project:read` to start a conversation about the project. If you lose that access later, the conversation locks, as any assistant conversation does.
- **What it makes goes in the project.** It passes the project to `create_workflow_draft`, `create_script_draft`, `create_snippet_draft` and `create_form_draft`. It may record plans and decisions on the knowledge pages with `write_project_page`.
- **You approve every change.** Creating a draft, writing a page or changing the project waits for **Approve** or **Deny**, as on the Assistant page. It never publishes: you review and publish the drafts.
- **The other tabs keep up.** When an approved action makes or changes items or pages, **Overview** and **Knowledge** show them without a reload.
- **Without `engine_project:manage`** you can still chat. Changes still wait for your approval, and the API refuses what you aren't allowed to do.
- **No AI provider?** The tab says so. If you may set one up (`ai:manage`), **Set Up an AI Provider** opens Settings → AI. Without `ai:use` at the project's organization, the tab says you can't use the assistant there.

The assistant uses the AI provider of the project's organization.

## Making a pack of a project

A project brings together the workflows, forms, scripts, snippets and datasets of one piece of work, so it's the easy way to [share it as a pack](pack-authoring.md#from-an-engine-project). Open **Pack** on the project's page (`?tab=pack`).

**Pack details** start from the project: the key is the organization's name and the project's key (`contoso/new-starters`), the name and description are the project's, and the version is `0.1.0`. Change them as you like.

Below them is everything the pack would hold, by kind: the project's items, and everything they need, and what that needs in turn:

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

**Include project and knowledge pages**, under the details, is ticked to start with: the pack then carries the project (its key, name and description) and its knowledge pages, and installing puts the items in a project with that key (see [In Git sync and packs](#in-git-sync-and-packs)). Untick it for a pack of the items alone.

**Download Pack** exports what's ticked, as **Settings → Packs → Export a pack** does: workflows as their drafts, datasets as their columns (not their rows), and never connections or secrets. The pack isn't signed: sign it with `huxley pack sign`. Exporting needs `pack:install` at the project's organization, and the permissions to read what goes in.

## In Git sync and packs

**[Git sync](git-sync.md#engine-projects)** writes each project as a folder, `engine-projects/<key>/`: `project.yaml` (name, description, tags, archived) and a file for each knowledge page, `knowledge/<NN>-<slug>.md`, numbered in the project's order. Each page file starts with frontmatter (its `title`), then its markdown. Workflows, forms, scripts and snippets say which project they're in, by key: `project: new-starters` (a workflow's `metadata.project`).

**`huxley sync push`** applies them: it makes and changes projects, puts items in the projects their files name (or takes them out), and makes, saves over, reorders and deletes knowledge pages to match the files. A knowledge page has no drafts, so the file wins and the page's revision goes up. It only deletes pages of projects that have a folder in the files; others are left alone. An item can name a project that isn't in Huxley yet only if that project's folder is in the same push.

**A [pack](packs.md#installing-a-pack)** can carry a project and its pages, in the same format, as the Pack tab makes it. Installing it:

- makes the project if the organization has none with its key, or puts the items in the one it has (items already in another project stay there). A project archived there blocks the install until it's restored.
- writes the pages the project doesn't have yet. A page it already has, with the same slug, stays as it is, and the review says so.
- on an upgrade, updates the pages the pack wrote that weren't changed since. A page changed here (saved or renamed) keeps your version, and the review says that too. **View** shows a page's changes before you install.

Pages a pack installed remember it, as items do, so an upgrade knows which are its own and untouched. Rolling a pack back is an install of the earlier version, with the same rules.

## Making items in a project

Each list's **New** dialog has a **Project** field when the organization has projects and you may manage them. It starts with the project named in the address (`?project=`), as when you come from a project's page. `?new=1` on a list page opens the dialog, as the project page's **New** buttons do.

## In the lists

- **A project belongs to an organization.** It has a name, a **key** (lowercase letters, digits and dashes, unique in its organization) and an optional description.
- **An item is in at most one project,** and only a project of its own organization. Built-in items (from Huxley's built-in packs, and the built-in dashboards) can't join.
- **Only shared dashboards join.** A personal dashboard is its owner's alone, so it stays out of projects (and folders); share it first. A dashboard in a project is exported directly from the Pack tab, and brings the library widgets it places and the datasets they read, as any dashboard export does.
- **Each row shows its project** on the list pages (workflows, forms, scripts, snippets and datasets). Click the project's name to open the project's page, which lists its items of every kind, wherever they're filed. The lists have no folder for projects.
- **Add to Project…** in a row's ⋮ menu, or in the bar that appears when you tick several rows, puts items in a project. **New Project…** makes one there and then: give it a name, and the key is made from the name (change it before you create the project if you like). **Remove from Project** takes items out.
- **Archiving** a project hides it from lists and pickers. Its items stay in it. Archive and restore it from its page's ⋮ menu.
- **Deleting** a project leaves its items where they are, in no project.
- **Tags:** projects take the same shared [tags](folders.md#tags) as other items, at `/api/v1/entities/engine_project/{id}/tags`.

## Permissions

Checked at the project's organization:

| Permission              | Lets you                                                                                                                                                                                                                    |
| ----------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `engine_project:read`   | See projects and what's in them, and read their knowledge pages. Technician and Read-only have it.                                                                                                                          |
| `engine_project:manage` | Make, change, archive and delete projects, put items in them or take items out, and write their knowledge pages (by hand, with `huxley sync push` or by installing a pack with a project). Owner and Administrator have it. |

Putting an item in a project or taking it out also needs the permission to change that item (`workflow:write`, `form:manage`, `script:manage`, `snippet:manage` or `dataset:manage`), the same as moving it between folders. A project's item list only shows the kinds you can see.

## API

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
