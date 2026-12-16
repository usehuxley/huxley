# Snippets

A **snippet** is reusable text that workflows read: an email's HTML, a Teams card's JSON, a Markdown message, an AI prompt, a block of default settings. Write it once, publish versions of it, and use it from any workflow with `{{ snippet('<key>') }}`.

Snippets are under **Engine → Snippets**.

## Formats

| Format | In the editor | `snippet('key')` returns |
|---|---|---|
| Plain text | Jinja highlighting | the text |
| Markdown | Markdown | the text |
| HTML | HTML | the text |
| JSON | JSON | the **parsed value** (an object, list…), not text |
| YAML | YAML | the text |
| XML | HTML-style | the text |
| AI prompt | Jinja highlighting | the text |

JSON and YAML snippets are checked when saved: they must parse, unless they contain Jinja (`{{ … }}` or `{% … %}`), which can only be checked once rendered. You can change a snippet's format later, as long as its content suits the new one.

## Using a snippet in a workflow

```yaml
- id: welcome
  type: core.email
  with:
    to: "{{ inputs.email }}"
    subject: Welcome aboard
    text: "{{ snippet('welcome-text', render=true) }}"
    html: "{{ snippet('welcome-email', render=true) }}"
```

- `snippet('key')` gives the snippet as it is, `{{ … }}` and all.
- `snippet('key', render=true)` renders it as a template first. It sees everything the expression calling it sees: `inputs`, `steps`, `vars`, `secrets`, loop variables and so on.
- **Other keyword arguments** render it too, and become names inside it: `snippet('ticket-summary', audience='the client', ticket=steps.get.output)`.
- A JSON snippet comes back as a value, rendered first when asked: `"{{ snippet('teams-card', render=true) }}"` is an object you can pass straight to an HTTP body.
- **Snippets can use snippets:** a prompt can include a shared preamble with `{{ snippet('house-style', render=true) }}`. They nest at most 8 deep.

A snippet the workflow names but that doesn't exist (or is archived) fails the step, saying which one. Fix it and resume the run: it's looked up again.

### Which snippet, which version

- **Shared down the tree.** A run uses the snippet with that key in its own organization, or else the nearest organization above it. A client can override an MSP-wide snippet by adding one with the same key.
- **A run keeps what it read.** The first time a run reads a snippet, the version it got is recorded with the run. Its later steps and resumes see the same text, even if someone publishes a new version mid-run. New runs get the new version.
- `snippet()` works while a workflow runs. In the editor's **Preview with the Last Run** it answers only with what that run recorded.

## Drafts and versions

Like a workflow, a snippet has a **draft** and published **versions** ([ADR-122](adr/0122-drafts-for-forms-scripts-and-snippets.md)):

- **Save Draft** keeps your changes without affecting any workflow. If someone else saved the draft meanwhile, you're asked to reload rather than overwrite their work.
- **Publish** makes the saved draft the next immutable version, with optional release notes. Workflows read the published version: a new snippet isn't found by `snippet()` until it's published.
- Open any earlier version from **Versions** to read it, in the editor's place. The list of snippets shows which have an unpublished draft.
- Renaming a snippet or changing its description (the pencil by its name) or its format (in the side panel) applies at once, without a version.

The editor is laid out like the workflow editor: the snippet's text where the canvas would be, and a side panel with how to use it in a workflow and its format.

The API is `PUT /api/v1/snippets/{id}/draft` (with the `revision` you loaded) and `POST /api/v1/snippets/{id}/publish`. Creating with `"publish": true` publishes version 1 at once.

**Archiving** a snippet keeps it and its history, but workflows can no longer read it (until it's restored).

**Deleting** one (**Delete…** in its **⋯** menu or its row's ⋮ menu) removes it with its versions. It's refused while an active workflow or another snippet reads it with `snippet('<key>')`, in its published version or its draft: the confirmation lists which.

## Folders

Snippets have their own [folder tree](folders.md), like workflows, forms, scripts and datasets. Snippets from built-in packs go into **System / _pack name_**; another pack's go into a folder named after it.

## Packs

[Packs](packs.md) can ship snippets as `snippets/<key>.yaml`, a document like a workflow's ([ADR-130](adr/0130-item-documents.md)):

```yaml
apiVersion: usehuxley.io/v1
kind: Snippet
metadata:
  key: welcome-email
  name: Welcome email
  description: Sent on a new user's first day
spec:
  format: html
  content: |
    <p>Hi {{ inputs.first_name }},</p>
    <p>Welcome to {{ vars.company_name }}.</p>
```

Built-in AI packs keep their prompts as snippets this way; see [their prompts](ai.md#their-prompts-are-snippets).

Installing adds them. Their snippets arrive published. Upgrading publishes a new version of the pack's own snippets (noted "From pack …"), and updates their name, description and format. **Settings → Packs → Export a pack** includes the snippets you pick.

## Permissions

| Permission | Allows |
|---|---|
| `snippet:read` | Viewing snippets and their versions (technicians and read-only users have it) |
| `snippet:manage` | Adding snippets, saving versions, changing details, archiving, and their folders |

Workflows read snippets as the run, whoever started it.

## API

| | |
|---|---|
| `GET /api/v1/snippets` | Snippets you can see |
| `POST /api/v1/snippets` | `{ "orgId": …, "snippet": { "key", "name", "description"?, "format", "content" }, "publish"? }`: a draft, or version 1 with `"publish": true` |
| `GET /api/v1/snippets/{id}` | One, with its published `content` and its `draft` |
| `PATCH /api/v1/snippets/{id}` | `{ "name", "description"?, "format" }` |
| `PUT /api/v1/snippets/{id}/draft` | `{ "content", "revision" }`: saves the draft (409 if `revision` is stale) |
| `POST /api/v1/snippets/{id}/publish` | `{ "notes"? }`: publishes the draft as the next version (409 if it's unchanged) |
| `GET /api/v1/snippets/{id}/versions` | Every version, newest first |
| `GET /api/v1/snippets/{id}/versions/{version}` | One version's content |
| `POST /api/v1/snippets/{id}/archive`, `/restore` | Archive or restore |
| `DELETE /api/v1/snippets/{id}` | Delete it (409 with `usedBy` while something reads it) |
