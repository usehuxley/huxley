# ADR-127: Engine projects

- **Status:** Accepted (owner's decision); implemented (all slices done)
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
- **In the lists,** each item's row shows its project, linking to the project's page, and Add to Project… / Remove from Project change membership. A project's items are reached from its own page, not from a folder in the lists. (2026-12-12, sc-95: the virtual Projects folder that first opened onto each project's items, `?project=`, was removed. `?project=` now only picks the project in a list's New … dialog, as the project page's New buttons link with `?new=1&project=`.)

## Later slices

1. A project page: overview of its items, recent runs and problems.
2. Knowledge pages kept with the project.
3. MCP tools scoped to a project.
4. An assistant tab that works within the project.
5. A pack tab: export a project as a pack.
6. Git sync of a whole project.

Slice 2 is done: Engine → Projects lists projects, and each project has a page with an overview of its items by kind, Add Existing… and New for each kind, archiving and deleting. The create endpoints take `projectId`.

Slice 3 is done: knowledge pages (`engine_project_pages`). Each page has a slug unique in its project, a title, a markdown body of up to 256 KB and a place in the project's order. Every save bumps its `revision`, and a save made on an older revision gets 409 with `currentRevision`, so editors (people now, the assistant and MCP tools later) don't overwrite each other. Pages go with their project. An archived project's pages can be read but not changed. Changes are audited against the project with the body's length, never the body. The project page's Knowledge tab edits them.

Slice 4 is done: MCP tools (`docs/mcp.md`). Projects are listed, read (with their items by kind and their pages' titles and revisions), made, changed and archived, and items are put in or taken out. Knowledge pages are listed, read, written by slug and deleted. `write_project_page` creates a missing page, won't overwrite an existing one without its revision, and on a stale revision says the current one. Scripts, snippets and forms got draft tools like workflows' (`create_…_draft`, `update_…_draft`, plus `get_script`, `list_snippets`, `get_snippet` and `get_form` to read them), and every create tool takes `project_id`. Nothing publishes: workflows have no publish tool either, and a person still publishes what an AI built. Every changing tool waits for approval in the assistant. They're core tools, like the engine items, not a module's.

Slice 5 is done: the project's Assistant tab. An assistant conversation can be about an engine project (`context { kind: "engine_project", id, label }`; starting one needs `engine_project:read`), and the conversation list filters by context (`?contextKind=&contextId=`). Its system prompt says the conversation works in the project, that new items go in it (with `project_id`), that knowledge pages may be updated with `write_project_page`, and that nothing is published by it. It carries the project's items by kind and its knowledge pages, fenced as data (ADR-095) and capped at 32 KB, with a note to read the rest with `get_project_page`. The prompt is read through the API as the person, every turn, so it holds only what they can see now. The tab lists the person's conversations about the project, offers starter prompts, and shares the Assistant page's chat (`$lib/assistant/Chat.svelte`), approvals included. An approved change to the project's items or pages reloads its Overview and Knowledge. `GET /api/v1/assistant/availability` says whether an AI provider is set up, so the tab can say so before anyone asks. The ticket and client contexts (ADR-053) stay as they were.

Slice 6 is done: the Pack tab. `POST /api/v1/engine-projects/{id}/pack-plan` walks from the project's items to everything they need, transitively (cycles end): the scripts their steps run, workflows they call, forms that start them (and, for a form in the project, the workflows it starts), snippets their expressions name, datasets, integrations and knowledge templates. Only keys written out count. Keys are looked up as runs do (the organization, then the nearest above). Each item is flagged: in this project, another, none, built in, an organization above's, or missing. Only the organization's own items that aren't built in can go in. Items a pack installed start unticked, since the installer can install that pack and a pack can't install over another's items. Variables are listed by name only. Kinds the caller can't view are counted, not listed or looked inside. The tab posts the ticked ids to the existing export, which now takes datasets (their definitions, never rows), so exporting still needs `pack:install`. The resolver is `huxley_workflows::dependencies`.

Slice 7 is done: projects in Git sync and in packs, which completes engine projects. Git sync writes each project as `engine-projects/<key>/project.yaml` (name, description, tags, archived) and its knowledge pages as `engine-projects/<key>/knowledge/<NN>-<slug>.md`, `NN` keeping the order, each with frontmatter (`title`, and `slug` when the name can't carry it) before the markdown (`huxley_packs::knowledge`). Workflows, forms, scripts and snippets carry `project: <key>` beside their tags (a workflow's `metadata.project`, now in the HWF model, never kept in versions). Membership and page revisions and order are part of the files' markers, so they commit like tag changes. `huxley sync push` applies projects first (made, changed, tagged with the new `PUT /engine-projects/{id}/tags`, restored), then items' membership (a key not on the server only if its `project.yaml` is in the push, else reported for that item), and archives last. Pages have no drafts: push saves over them (the revision goes up and is reported), deletes those whose files are gone only in projects with a folder in the files, and puts them in the files' order. Without `engine_project:read`, files carry no projects. Packs take an optional manifest `project` (key, name, description) and pages in the same format, covered by the manifest's hashes and so by its signature. Installing makes the project or joins the organization's (its name and description stay; items in another project stay there; an archived one refuses the install), writes pages it doesn't have, and leaves existing ones. Pages record the pack that wrote them and the revision it wrote (`pack`, `pack_revision`, as knowledge templates do), so an upgrade (or a rollback, which is an install) updates only the pack's untouched pages and keeps edited ones; the review lists each page's action and its changes.

## Consequences

- Items gain `projectId` in their list and summary DTOs.
- A project can't hold items from two organizations. Work spanning organizations needs a project in each, or a shared parent organization's items.
