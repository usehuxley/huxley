# The MCP server

Huxley has an MCP server, so you can work with Huxley from an AI app you already use, such as Claude Code, Claude Desktop or an AI assistant in your code editor. The AI app can look up tickets and assets, explore your integrations, and build, test and save drafts of workflows, scripts, snippets and forms, all as you.

**MCP** (the [Model Context Protocol](https://modelcontextprotocol.io)) is a standard way for AI apps to use another system's tools. Huxley's MCP server is at your Huxley's address followed by `/mcp`, for example `https://huxley.example.com/mcp`. The AI app uses its own AI model and key, not Huxley's AI provider.

**Who this is for:** automation builders and technicians who use an AI app outside Huxley. To chat with an AI inside Huxley instead, use [the assistant](assistant.md), which has the same tools.

**Before you start:**

- An AI app that supports MCP servers over HTTP (or over stdio, see [With an API token instead](#with-an-api-token-instead)).
- Your Huxley's web address. Your administrator must have set `auth.public_url` (the address people use in the browser) in the [server configuration](configuration.md), or signing in from the app won't work.
- The app gets your permissions, so you can only do through it what you could do in Huxley.

## Connect an AI app

1. In your AI app, add an MCP server with your Huxley's `/mcp` address. For Claude Code, run:

   ```sh
   claude mcp add --transport http huxley https://huxley.example.com/mcp
   ```

2. The first time the app connects, your browser opens Huxley. Sign in if you aren't already.
3. Huxley shows **Connect** *app name*?, with what the app will be allowed to do and where you'll go back to afterwards. Check that this is the app you just set up: apps choose their own names, so only approve a request you started yourself.
4. Click **Connect**. (Click **Cancel** to refuse.)
5. Go back to your AI app. It's connected.

<Screenshot alt="The Connect Claude Code? page in Huxley, explaining that the app wants to use Huxley as you through the MCP server and can do anything your roles allow, with the Cancel and Connect buttons" />

You get a security notice whenever an app connects to your account. The connection renews itself, so you don't need to sign in again each time.

### See and disconnect apps

1. Click your account button at the bottom of the rail and choose **Profile and Security**.
2. Under **Connected apps**, you see each app with when it connected and was last used.
3. Click **Disconnect** to stop an app at once.

<Screenshot alt="The Connected apps card on the profile page listing Claude Code, connected on a date and last used today, with its Disconnect button" />

### With an API token instead

Use an API token for scripts, automated jobs, or AI apps that can't sign in through the browser.

1. Go to **Profile and Security** and find **API tokens**.
2. Give the token a **Token name** and choose when it **Expires**.
3. Under **Can use**, choose **Only selected permissions** and tick only what the app needs (see [Permissions to give a token](#permissions-to-give-a-token)).
4. Click **Create Token** and copy the token (it starts `hxp_`). It's shown only once.

Then add it to your app. Over HTTP:

```sh
claude mcp add --transport http huxley https://huxley.example.com/mcp \
  --header "Authorization: Bearer hxp_…"
```

For apps that start MCP servers as local commands (stdio), the `huxley` command-line tool relays to your server:

```json
{ "mcpServers": { "huxley": {
    "command": "huxley", "args": ["mcp"],
    "env": { "HUXLEY_SERVER": "https://huxley.example.com", "HUXLEY_TOKEN": "hxp_…" } } } }
```

## What you can ask it to do

Once connected, ask your AI app in plain words. For example:

- *Find my open P1 tickets and summarise each one.*
- *Who should take ticket T-1042?*
- *Build a workflow that creates a ticket when a new user is added in Microsoft 365, test it, and save it as a draft.*
- *Why did the last run of the onboarding workflow fail?*

The app picks the tools it needs. Anything it builds is saved as a **draft**; a person opens it in Huxley, reviews it and publishes it.

<Video title="Building a workflow from Claude Code" summary="60–90s: connect Claude Code to Huxley, approve the connection, ask it to build and test a workflow, then open Engine → Workflows in Huxley and show the new draft ready to review and publish" />

## Safety

- **Every tool call runs as you.** It goes through Huxley's own API with your permissions, narrowed by the token's (or connected app's) permissions, and the same checks as the app. A refused call comes back as an error the AI can read.
- **Drafts only.** No tool publishes anything, and the only thing a tool deletes is an engine project's knowledge page. A person reviews and publishes what an AI built.
- **Audited.** Everything done through MCP is in the audit log, marked `via = mcp`.

## Your workflows as tools

You can turn a published workflow into a tool that AI apps and the assistant can call, for example "Reset a user's password". In the workflow editor, add an **MCP tool** trigger, fill in its **Tool description** (what the tool does, written for the AI), and publish the workflow. In the document it looks like this:

```yaml
spec:
  triggers:
    - { type: mcp_tool, description: "Resets a user's password and emails them a temporary one." }
  inputs: { type: object, required: [email], properties: { email: { type: string } } }
```

How workflow tools work:

- **Name:** each is `run_` followed by the workflow's key (hyphens become underscores; a suffix tells apart workflows with the same key in different organizations).
- **Inputs and description:** the workflow's inputs become the tool's, and the trigger's `description` tells the AI what it does (default: the workflow's description).
- **Calling one** starts a run of the **published** version as you, and waits up to 25 seconds. It returns the outputs, or the run's ID if it's still going.
- **Who sees them:** only people allowed to run the workflow (`workflow:run`).
- **In the [assistant](assistant.md):** these tools are offered there too, and each run waits for your approval.

## Reference

### What it can do

Documents can be YAML text or JSON objects.

| Tool | |
|---|---|
| `list_organizations`, `list_integrations`, `get_integration`, `list_actions` | What there is to build with |
| `get_workflow_schema` (also the resource `huxley://schemas/hwf/v1.json`) | Every step type and field |
| `list_workflows`, `get_workflow` | Existing workflows and their drafts |
| `validate_workflow` | A document's problems, without saving it |
| `test_workflow_document` | Test-run a document without saving it, with mocked steps; returns a run ID |
| `create_workflow_draft`, `update_workflow_draft` | Save it as a draft |
| `test_run_workflow` | Test-run a saved draft for real |
| `get_run`, `list_runs` | Runs, with each step's inputs, outputs and errors |
| `list_scripts`, `get_script`, `create_script_draft`, `update_script_draft` | Library scripts and their drafts |
| `list_snippets`, `get_snippet`, `create_snippet_draft`, `update_snippet_draft` | Snippets and their drafts |
| `list_forms`, `get_form`, `create_form_draft`, `update_form_draft` | Forms and their drafts |
| `list_datasets`, `query_dataset` | Data |
| `list_engine_projects`, `get_engine_project`, `create_engine_project`, `update_engine_project`, `add_project_items`, `remove_project_items` | [Engine projects](engine-projects.md) and what's in them |
| `list_project_pages`, `get_project_page`, `write_project_page`, `delete_project_page` | A project's knowledge pages |

These groups appear only while their module is on:

| Group | Tools |
|---|---|
| Service desk | `find_tickets`, `get_ticket`, `get_ticket_notes`, `recommend_assignees`, `similar_tickets`, `add_ticket_note` (internal by default, or public), `update_ticket` (priority, queue, assignee) |
| Clients (CRM) | `list_contacts`, `get_client_health` |
| Assets (CMDB) | `find_assets`, `get_asset` |

### Permissions to give a token

A connected app gets everything your roles allow unless it asks for less. For an API token, choose only what's needed:

| To… | Permissions |
|---|---|
| Build workflows | `workflow:read`, `workflow:write`, `integration:read`, `org:read`; to read run details, also the default read permissions |
| Save script, snippet or form drafts | `script:manage`, `snippet:manage` or `form:manage`, with `script:read`, `snippet:read` or `form:read` |
| Work with engine projects | `engine_project:read`, `engine_project:manage` |
| Work with tickets | `ticket:read`, and `ticket:write` to add notes or change tickets |

### Drafts of scripts, snippets and forms

The create tools make the item with only a draft; the update tools replace its draft on its current revision. A person publishes them.

| Tool | Arguments |
|---|---|
| `create_script_draft` | `org_id`, `key`, `name`, `language` (`pwsh`, `python` or `javascript`), `source`, and optionally `description`, `parameters` (a JSON Schema object of its inputs) and `project_id` |
| `update_script_draft` | `id`, `source`, and optionally `parameters` (left out, they stay) |
| `create_snippet_draft` | `org_id`, `key`, `name`, `format` (`text`, `markdown`, `html`, `json`, `yaml`, `xml` or `prompt`), `content`, and optionally `description` and `project_id` |
| `update_snippet_draft` | `id`, `content` |
| `create_form_draft` | `org_id`, `key`, `name`, `schema` (a JSON Schema object of its fields), and optionally `description`, `ui` (hints such as `order`, `help`, `placeholder`, `widget`, `show_if`) and `project_id` |
| `update_form_draft` | `id`, `schema`, and optionally `ui` (left out, the hints stay) |

`create_workflow_draft` takes `project_id` too. A form schema that doesn't fit comes back as an error naming each field, such as `422 Unprocessable Entity: schema.properties.photo: fields are strings, numbers, integers, booleans, or arrays of choices`, so the AI can fix it.

### Engine projects

| Tool | Arguments |
|---|---|
| `list_engine_projects` | Optionally `org_id`, and `archived: true` to include archived ones |
| `get_engine_project` | `id`. The project, its `items` by kind (`{ id, key, name, folderId }`) and its `pages` (`slug`, `title`, `revision`, `size`) |
| `create_engine_project` | `org_id`, `name`, and optionally `key` (made from the name if left out) and `description` |
| `update_engine_project` | `id`, and any of `name`, `description` (empty clears it) and `archived` |
| `add_project_items` | `project_id`, `kind` (`workflow`, `form`, `script`, `snippet` or `dataset`), `item_ids` |
| `remove_project_items` | The same. Items that aren't in that project are refused, and nothing changes |
| `list_project_pages` | `project_id` |
| `get_project_page` | `project_id`, `slug` |
| `write_project_page` | `project_id`, `slug`, and optionally `title`, `body` and `revision` |
| `delete_project_page` | `project_id`, `slug` |

`write_project_page` creates the page if there's none with that slug (its title is the slug unless given). To change a page, pass the `revision` that `get_project_page` returned. Without a revision, an existing page isn't overwritten: the error gives its revision. If someone saved it since that revision, nothing is saved, and the error says which revision it's at now, so the AI can read it again and merge its changes in.

The `create_` tools' `project_id` is checked as the API checks it: you need `engine_project:manage` at the item's organization, and the project must be in that organization and not archived. Nothing is made when it's refused.

### How sign-in works

- The app discovers how to sign in from `/mcp` itself, registers, and uses OAuth 2.1 with PKCE.
- **Access:** the app gets everything your roles allow, never more. An app can ask for less by requesting permission keys as scopes, such as `workflow:read workflow:write`; the **Connect** page then lists them.
- **Tokens:** the app's token works only with the MCP server, not the rest of the API. It lasts an hour, and the app renews it by itself.
