# Engine projects

An engine project groups the workflows, forms, scripts, snippets and datasets you work on together. For example, a project for "New starters" could hold the onboarding workflow, its form, the scripts it runs and the snippets it sends. They aren't the service desk's [projects](projects.md). Those are client work with phases and budgets.

Projects sit beside [folders](folders.md). An item is still in its own folder, and joining or leaving a project never moves it. Folders decide where an item is filed. A project gathers items from any folder of the same organization.

This is the first part of engine projects. Each project will get its own page later, with an overview, knowledge pages, its own assistant and MCP tools, and packing and Git sync for the whole project ([ADR-127](adr/0127-engine-projects.md)).

## What's there now

- **A project belongs to an organization.** It has a name, a **key** (lowercase letters, digits and dashes, unique in its organization) and an optional description.
- **An item is in at most one project,** and only a project of its own organization. Built-in items (from Huxley's built-in packs) can't join.
- **On each list page** (workflows, forms, scripts, snippets and datasets), a **Projects** row comes after the System folder. Open it to see a row for each project, with how many items of that kind it holds. Open a project to list its items, wherever they're filed (`?project=` in the address). The breadcrumb goes back to **Projects** and to the whole list. You can't make folders or drag items in here.
- **Each row shows its project.** Click the project's name to open it.
- **Add to Project…** in a row's ⋮ menu, or in the bar that appears when you tick several rows, puts items in a project. **New Project…** makes one there and then: give it a name, and the key is made from the name (change it before you create the project if you like). **Remove from Project** takes items out.
- **Archiving** a project hides it from lists and pickers. Its items stay in it. Archive and restore projects through the API for now.
- **Deleting** a project leaves its items where they are, in no project.
- **Tags:** projects take the same shared [tags](folders.md#tags) as other items, at `/api/v1/entities/engine_project/{id}/tags`.

## Permissions

Checked at the project's organization:

| Permission | Lets you |
|---|---|
| `engine_project:read` | See projects and what's in them. Technician and Read-only have it. |
| `engine_project:manage` | Make, change, archive and delete projects, and put items in them or take items out. Owner and Administrator have it. |

Putting an item in a project or taking it out also needs the permission to change that item (`workflow:write`, `form:manage`, `script:manage`, `snippet:manage` or `dataset:manage`), the same as moving it between folders. A project's item list only shows the kinds you can see.

## API

| | |
|---|---|
| `GET /api/v1/engine-projects` | Projects you can see. `?orgId=` for one organization's, `?archived=true` to include archived ones |
| `POST /api/v1/engine-projects` | `{ "orgId": ..., "key": "new-starters", "name": "New starters", "description": null }` |
| `GET /api/v1/engine-projects/{id}` | A project, with `counts` of its workflows, forms, scripts, snippets and datasets |
| `PATCH /api/v1/engine-projects/{id}` | `{ "name": ..., "description": ..., "archived": true }`. What you leave out stays as it is, and an empty description clears it |
| `DELETE /api/v1/engine-projects/{id}` | Delete it. Its items stay, in no project |
| `GET /api/v1/engine-projects/{id}/items` | Its items by kind (`workflows`, `forms`, ...), each `{ id, key, name, folderId }`, for the kinds you can see |
| `POST /api/v1/engine-projects/items` | `{ "kind": "workflow", "itemIds": [...], "projectId": ... }` puts 1 to 500 items in a project, all or none. `"projectId": null` takes them out |

Each workflow, form, script, snippet and dataset has `projectId`. It's `null` when the item isn't in a project. A built-in item, an item of another organization or an archived project gets `409`.
