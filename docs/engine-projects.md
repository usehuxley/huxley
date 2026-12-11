# Engine projects

An engine project groups the workflows, forms, scripts, snippets and datasets you work on together. For example, a project for "New starters" could hold the onboarding workflow, its form, the scripts it runs and the snippets it sends. They aren't the service desk's [projects](projects.md). Those are client work with phases and budgets.

Projects sit beside [folders](folders.md). An item is still in its own folder, and joining or leaving a project never moves it. Folders decide where an item is filed. A project gathers items from any folder of the same organization.

Each project has its own page, with an overview of its items. Knowledge pages, its own assistant and MCP tools, and packing and Git sync for the whole project come later ([ADR-127](adr/0127-engine-projects.md)).

## The Projects page

**Engine → Projects** (`/engine/projects`) lists the projects you can see, with each one's key, how many items of each kind it holds, its tags and when it last changed. Search by name, key, description or tag, or filter by tag. Archived projects are hidden until you tick **Archived** under **Status**.

**New Project** makes one: give it a name (the key is made from the name until you change it), a description if you like, and its organization. It opens the new project's page.

## A project's page

The header has the breadcrumb back to **Projects**, the project's name and key, and **Tags**. The pencil renames it and changes its description. The ⋮ menu has **Archive** (or **Restore**) and **Delete…**. Deleting a project keeps its items: they just leave the project, in their own folders.

**Overview** groups the project's items by kind: Workflows, Forms, Scripts, Snippets and Datasets, leaving out kinds you can't see. Each row has the item's name (open it in its editor), key, published version and draft, and when it last changed. With `engine_project:manage` and the permission to change that kind:

- **Add Existing…** opens a picker of the organization's items of that kind that aren't in a project yet (built-in and archived ones are left out). Tick the ones you want and **Add to Project**.
- **New Workflow** (or Form, Script, Snippet, Dataset) opens that kind's list with its **New** dialog, the project already chosen. The new item is made in the project.
- **Remove from Project** in a row's ⋮ menu takes it out. It stays in its folder.

An archived project's page says so, and takes no new items until it's restored.

## Making items in a project

Each list's **New** dialog has a **Project** field when the organization has projects and you may manage them. It starts with the project you're looking at (`?project=` in the address). `?new=1` on a list page opens the dialog, as the project page's **New** buttons do.

## In the lists

- **A project belongs to an organization.** It has a name, a **key** (lowercase letters, digits and dashes, unique in its organization) and an optional description.
- **An item is in at most one project,** and only a project of its own organization. Built-in items (from Huxley's built-in packs) can't join.
- **On each list page** (workflows, forms, scripts, snippets and datasets), a **Projects** row comes after the System folder. Open it to see a row for each project, with how many items of that kind it holds. Open a project to list its items, wherever they're filed (`?project=` in the address). The breadcrumb goes back to **Projects** and to the whole list. You can't make folders or drag items in here.
- **Each row shows its project.** Click the project's name to open it.
- **Add to Project…** in a row's ⋮ menu, or in the bar that appears when you tick several rows, puts items in a project. **New Project…** makes one there and then: give it a name, and the key is made from the name (change it before you create the project if you like). **Remove from Project** takes items out.
- **Archiving** a project hides it from lists and pickers. Its items stay in it. Archive and restore it from its page's ⋮ menu.
- **Deleting** a project leaves its items where they are, in no project.
- **Tags:** projects take the same shared [tags](folders.md#tags) as other items, at `/api/v1/entities/engine_project/{id}/tags`.

## Permissions

Checked at the project's organization:

| Permission              | Lets you                                                                                                             |
| ----------------------- | -------------------------------------------------------------------------------------------------------------------- |
| `engine_project:read`   | See projects and what's in them. Technician and Read-only have it.                                                   |
| `engine_project:manage` | Make, change, archive and delete projects, and put items in them or take items out. Owner and Administrator have it. |

Putting an item in a project or taking it out also needs the permission to change that item (`workflow:write`, `form:manage`, `script:manage`, `snippet:manage` or `dataset:manage`), the same as moving it between folders. A project's item list only shows the kinds you can see.

## API

|                                          |                                                                                                                                                             |
| ---------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /api/v1/engine-projects`            | Projects you can see, each with `counts` of its items by kind and its `tagIds`. `?orgId=` for one organization's, `?archived=true` to include archived ones |
| `POST /api/v1/engine-projects`           | `{ "orgId": ..., "key": "new-starters", "name": "New starters", "description": null }`                                                                      |
| `GET /api/v1/engine-projects/{id}`       | A project, with `counts` of its workflows, forms, scripts, snippets and datasets                                                                            |
| `PATCH /api/v1/engine-projects/{id}`     | `{ "name": ..., "description": ..., "archived": true }`. What you leave out stays as it is, and an empty description clears it                              |
| `DELETE /api/v1/engine-projects/{id}`    | Delete it. Its items stay, in no project                                                                                                                    |
| `GET /api/v1/engine-projects/{id}/items` | Its items by kind (`workflows`, `forms`, ...), each `{ id, key, name, folderId }`, for the kinds you can see                                                |
| `POST /api/v1/engine-projects/items`     | `{ "kind": "workflow", "itemIds": [...], "projectId": ... }` puts 1 to 500 items in a project, all or none. `"projectId": null` takes them out              |

Each workflow, form, script, snippet and dataset has `projectId`. It's `null` when the item isn't in a project. A built-in item, an item of another organization or an archived project gets `409`.

`POST /api/v1/workflows`, `/forms`, `/scripts`, `/snippets` and `/datasets` take an optional `projectId` to make the item in that project at once. It's checked as `POST /engine-projects/items` checks it: you need `engine_project:manage` at the item's organization (`403` without it), and a project of another organization or an archived one gets `409`. Nothing is made when it's refused.
