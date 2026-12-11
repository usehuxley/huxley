# ADR-127: Engine projects

- **Status:** Accepted (owner's decision)
- **Date:** 2026-12-10

## Context

Folders file each kind of engine item (workflows, forms, scripts, snippets, datasets) in its own tree. Real work cuts across kinds. An onboarding automation is a workflow, its form, a few scripts and snippets, and maybe a dataset. Nothing groups them, so there's nowhere to keep notes about them, point the assistant at them, or pack and sync them as one piece.

The PSA already has `projects` (client work with phases, budgets and `project:*` permissions), so the new idea needs a name of its own.

## Decision

- **"Engine projects", everywhere.** Table `engine_projects`, API `/api/v1/engine-projects`, permissions `engine_project:read` and `engine_project:manage` (organization scope). The PSA's `projects`, `/projects` and `project:*` are untouched.
- **A project belongs to an organization** and has a `key` (`^[a-z][a-z0-9-]{0,63}$`, unique in the organization), a name, a description and `archived`. Projects take the shared tags (entity type `engine_project`), dropped with the project by a trigger.
- **Membership is a nullable `project_id` on each item table,** beside `folder_id`. Joining or leaving never changes the folder. An item is in at most one project. A composite foreign key, `(project_id, org_id) REFERENCES engine_projects (id, org_id) ON DELETE SET NULL (project_id)`, keeps it in its own organization's projects, and deleting a project takes its items out without touching `org_id` (PostgreSQL 15+; we run 18).
- **Built-in items can't join** (409). They belong to their pack.
- **Changing membership needs both** `engine_project:manage` at the organization and the kind's own write permission (as for moving between folders).
- **Archiving hides a project** from lists and pickers. Its items stay in it, and it takes no new items until restored.
- **Default grants:** Technician and Read-only get `engine_project:read` (they have the engine items' read permissions). Owner and Administrator hold `*`. They're the only built-in roles with `workflow:write`, so they're the ones who manage projects.
- **In the lists,** a virtual Projects folder after the System folder opens onto each project's items (`?project=`). It's not a folder: no new folders, renames or drops, and items still count in their own folders.

## Later slices

1. A project page: overview of its items, recent runs and problems.
2. Knowledge pages kept with the project.
3. MCP tools scoped to a project.
4. An assistant tab that works within the project.
5. A pack tab: export a project as a pack.
6. Git sync of a whole project.

Slice 2 is done: Engine → Projects lists projects, and each project has a page with an overview of its items by kind, Add Existing… and New for each kind, archiving and deleting. The create endpoints take `projectId`.

Slice 3 is done: knowledge pages (`engine_project_pages`). Each page has a slug unique in its project, a title, a markdown body of up to 256 KB and a place in the project's order. Every save bumps its `revision`, and a save made on an older revision gets 409 with `currentRevision`, so editors (people now, the assistant and MCP tools later) don't overwrite each other. Pages go with their project. An archived project's pages can be read but not changed. Changes are audited against the project with the body's length, never the body. The project page's Knowledge tab edits them.

## Consequences

- Items gain `projectId` in their list and summary DTOs.
- A project can't hold items from two organizations. Work spanning organizations needs a project in each, or a shared parent organization's items.
