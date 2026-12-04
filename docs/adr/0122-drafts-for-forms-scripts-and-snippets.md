# ADR-122: Forms, scripts and snippets have drafts, like workflows

- **Status:** Accepted (owner's decision)
- **Date:** 2026-12-04

## Context

Workflows have an editable draft and immutable published versions: saving keeps work in progress, and only publishing changes what runs. The other library items didn't work that way:

- **Scripts and snippets** were versioned, but every save created the next version and made it live at once. A half-finished edit to a script or prompt went straight to every workflow using it, and there was nowhere to keep work in progress.
- **Forms** weren't versioned at all. Saving a form changed it in place, for the app, the client portal and public links, with no history.

## Decision

- **Each form, script and snippet has a draft** that's saved at will, with a `revision` that changes with each save. Saving a draft that changed meanwhile (another revision) is refused with a 409, as for workflows.
- **Publishing makes the draft the next immutable version**, with optional release notes. A draft that is the published version isn't published again (409).
- **What runs is the published version:** script steps run it, `snippet()` reads it, and forms are filled in with it, in the app, the portal and through public links. Submissions record the form version they answered.
- **A new item is a draft** until it's published: script steps and `snippet()` don't find it, and a form can't be filled in, offered as an Action or shown in the portal. `POST` with `"publish": true` creates and publishes version 1 at once.
- **For forms, the fields are versioned** (the schema and UI hints, in a new `form_versions` table). Its name, description, Action and portal settings change at once, as a snippet's name, description and format do.
- **The API:** `PUT /api/v1/{forms,scripts,snippets}/{id}/draft` saves the draft; `POST …/{id}/publish` publishes it; `GET …/{id}/versions` and `…/versions/{version}` read the history. `POST /api/v1/scripts/{id}/versions` and `POST /api/v1/snippets/{id}/versions` are gone, and `PUT /api/v1/forms/{id}` now takes only the details.
- **Packs, templates and file sync carry finished items, so they publish:** installing or upgrading a pack publishes its forms, scripts and snippets (noted "From pack …", unchanged content isn't published again), a template's form is published with it, and `huxley sync push` publishes changed files.
- **Existing items are already published:** the migration makes each one's draft its current version, and each existing form version 1.
- **Permissions don't change:** `form:manage`, `script:manage` and `snippet:manage` cover saving drafts and publishing.

## Consequences

- Library items can be worked on without affecting what runs, and every change that does is a recorded version with notes.
- The pages for forms, scripts and snippets have **Save draft** and **Publish**, with the same dialog as workflows, and the lists show unpublished drafts.
- API clients that saved versions directly must save a draft and publish it (or create with `"publish": true`).
- A separate publish permission, as workflows have, could follow if teams want reviews before changes go live.
