# Snippets

A **snippet** is reusable text that workflows read: an email's HTML, a Teams card's JSON, a Markdown message, an AI prompt, a block of default settings. Write it once, keep it versioned, and use it from any workflow with `{{ snippet('<key>') }}`.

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
- **A run keeps what it read.** The first time a run reads a snippet, the version it got is recorded with the run. Its later steps and resumes see the same text, even if someone saves a new version mid-run. New runs get the new version.
- `snippet()` works while a workflow runs. In the editor's **Preview with the last run** it answers only with what that run recorded.

## Versions

Every save is a new, immutable **version**, with an optional note on what changed. Open any earlier version from the **Versions** list to read it. Saving with no change doesn't make a version. If someone else saved meanwhile, you're asked to reload rather than overwrite their work. Renaming a snippet or changing its description or format doesn't make a version.

**Archiving** a snippet keeps it and its history, but workflows can no longer read it (until it's restored).

## Folders

Snippets have their own [folder tree](folders.md), like workflows, forms, scripts and datasets. Snippets from built-in packs go into **System / _pack name_**; another pack's go into a folder named after it.

## Packs

[Packs](packs.md) can ship snippets as `snippets/<key>.yaml`:

```yaml
name: Welcome email
description: Sent on a new user's first day
format: html
content: |
  <p>Hi {{ inputs.first_name }},</p>
  <p>Welcome to {{ vars.company_name }}.</p>
```

Built-in AI packs keep their prompts as snippets this way; see [their prompts](ai.md#their-prompts-are-snippets).

Installing adds them. Upgrading saves a new version of the pack's own snippets (noted "From pack …"), and updates their name, description and format. **Settings → Packs → Export a pack** includes the snippets you pick.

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
| `POST /api/v1/snippets` | `{ "orgId": …, "snippet": { "key", "name", "description"?, "format", "content" } }` |
| `GET /api/v1/snippets/{id}` | One, with its current content |
| `PATCH /api/v1/snippets/{id}` | `{ "name", "description"?, "format" }` |
| `POST /api/v1/snippets/{id}/versions` | `{ "content", "notes"?, "baseVersion"? }`: the next version (409 if `baseVersion` is stale) |
| `GET /api/v1/snippets/{id}/versions` | Every version, newest first |
| `GET /api/v1/snippets/{id}/versions/{version}` | One version's content |
| `POST /api/v1/snippets/{id}/archive`, `/restore` | Archive or restore |
