# Snippets

A snippet is a piece of reusable text that workflows read, such as an email's HTML, a Teams card, a Markdown message, an AI prompt or a block of default settings. You write it once, and any workflow can use it with `{{ snippet('<key>') }}`. When you change it, every workflow that uses it picks up the change.

**Who this is for:** automation builders, and anyone who looks after the wording of the emails, messages and AI prompts that workflows send.

**Before you start:**

- To see snippets you need permission to view snippets (`snippet:read`). Technicians and read-only users have it.
- To add, change, publish or archive snippets you need permission to add snippets and change them (`snippet:manage`).

## How snippets work

- **Formats.** A snippet is **Plain text**, **Markdown**, **HTML**, **JSON**, **YAML**, **XML** or an **AI prompt**. The format decides how the editor highlights it, and a **JSON** snippet comes back to a workflow as data rather than text.
- **Templates.** A snippet can contain `{{ … }}` placeholders, such as `{{ inputs.first_name }}`, which are filled in when a workflow asks for it to be rendered.
- **Drafts and versions.** Your changes are a **draft** until you publish them. Workflows always read the latest **published version**, so you can rework the wording without affecting anything that's running.
- **Shared down the organization tree.** A snippet at your MSP is available to every client below it. A client can have its own snippet with the same key, which its workflows use instead.

## Create a snippet

1. Go to **Engine → Snippets** and click **New Snippet**.
2. Type a **Name**. The **Key** is made from it; workflows use the key, as in `snippet('welcome-email')`.
3. Pick the **Format**, and the **Organization** (and optionally the **Project**).
4. Click **Create**. The snippet opens in its editor with some starter text.

<Screenshot alt="Engine → Snippets list with the Format and Status filters, rows showing each snippet's Key, Format, Version and Updated, and the New Snippet button" />

## Edit and publish a snippet

1. Write the text in the editor.
2. Click **Save Draft** (or press `Ctrl+S`). Workflows still read the published version. If someone else saved the draft in the meantime, Huxley asks you to reload rather than overwrite their work.
3. Click **Publish v**_n_, optionally add **Release notes**, and click **Publish Version** _n_. New workflow runs read this version.

A new snippet can't be read by workflows until it's published. The header shows **Not published** or **Draft not published** until then. **Versions** opens earlier versions to read.

The side panel shows how to **Use It** in a workflow, and the snippet's **Format**: change it and click **Save Format**. Renaming or describing the snippet (the pencil by its name) and changing its format apply at once, without a new version.

<Screenshot alt="The snippet editor: an HTML welcome email with {{ inputs.first_name }} in the code area, the header with Tags, Versions, Save Draft and Publish v2, and the side panel showing Use it with the snippet() line and the Format choice" />

## Use a snippet in a workflow

In any field of a step that takes an expression, type:

- `{{ snippet('welcome-email') }}` to use the text as it is, placeholders and all.
- `{{ snippet('welcome-email', render=true) }}` to fill in its placeholders first, from the workflow's inputs, steps and variables.

For example, an email step:

```yaml
- id: welcome
  type: core.email
  with:
    to: "{{ inputs.email }}"
    subject: Welcome aboard
    text: "{{ snippet('welcome-text', render=true) }}"
    html: "{{ snippet('welcome-email', render=true) }}"
```

See [Expressions](expressions.md) for the `{{ … }}` syntax.

## Archive or delete a snippet

In the editor's **…** menu (or the row's menu on the list):

- **Archive** keeps the snippet and its history, but workflows can no longer read it until you **Restore** it.
- **Delete…** removes it and its versions. Huxley won't delete a snippet while an active workflow or another snippet reads it, in its published version or its draft: the confirmation lists which.

Snippets installed from built-in packs show **Built in** and can't be deleted.

## Reference

This section is for automation builders.

### Formats

| Format | Editor highlighting | `snippet('key')` returns |
|---|---|---|
| Plain text | Jinja | The text |
| Markdown | Markdown | The text |
| HTML | HTML | The text |
| JSON | JSON | The **parsed value** (an object, a list…), not text |
| YAML | YAML | The text |
| XML | HTML-style | The text |
| AI prompt | Jinja | The text |

JSON and YAML snippets are checked when saved: they must parse, unless they contain Jinja (`{{ … }}` or `{% … %}`), which can only be checked once rendered. You can change a snippet's format later, as long as its content suits the new one.

### `snippet()` in detail

- `snippet('key', render=true)` renders the snippet as a template. It sees everything the expression calling it sees: `inputs`, `steps`, `vars`, `secrets`, loop variables and so on.
- **Other keyword arguments** render it too, and become names inside it: `snippet('ticket-summary', audience='the client', ticket=steps.get.output)`.
- A JSON snippet comes back as a value, rendered first when asked: `"{{ snippet('teams-card', render=true) }}"` is an object you can pass straight to an HTTP body.
- **Snippets can use snippets:** a prompt can include a shared preamble with `{{ snippet('house-style', render=true) }}`. They nest at most 8 deep.
- A snippet that doesn't exist (or is archived) fails the step, saying which one. Fix it and resume the run: it's looked up again.

**Which snippet and which version:**

- A run uses the snippet with that key in its own organization, or else the nearest organization above it.
- **A run keeps what it read.** The first time a run reads a snippet, the version it got is recorded with the run. Its later steps and resumes see the same text, even if someone publishes a new version mid-run. New runs get the new version.
- `snippet()` works while a workflow runs. In the editor's **Preview with the Last Run** it answers only with what that run recorded.
- Workflows read snippets as the run, whoever started it.

### Snippets in packs and files

[Packs](packs.md), [Git sync](git-sync.md) and `huxley sync` store snippets as `snippets/<key>.yaml`, a document like a workflow's:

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

Installed snippets arrive published, in the **System** folder (built-in packs) or under **Packs** (other packs); see [Folders](folders.md). Upgrading a pack publishes a new version of its own snippets (noted "From pack …"), and updates their name, description and format. **Settings → Packs → Export a Pack** includes the snippets you pick. Built-in AI packs keep their prompts as snippets; see [AI](ai.md).

### API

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

See the [API reference](https://docs.usehuxley.io/api/reference/).
