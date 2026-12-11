# The MCP server

Huxley is an [MCP](https://modelcontextprotocol.io) server, so AI clients such as Claude Code, Claude Desktop or IDE assistants can explore your integrations, build, test and save drafts of workflows, scripts, snippets and forms, and manage [engine projects](engine-projects.md) and their knowledge pages, using **your own AI key** (design doc §10.2, ADR-030).

## Connecting

Add the server's `/mcp` URL to your client. The first time it connects, your browser opens Huxley: sign in if you aren't, check the app's name, and select **Connect**.

```sh
claude mcp add --transport http huxley https://huxley.example.com/mcp
```

What happens behind that:

- The client discovers how to sign in from `/mcp` itself, registers, and uses OAuth 2.1 with PKCE (ADR-032).
- **Access:** the app gets **everything your roles allow**, never more. A client can ask for less by requesting permission keys as scopes, such as `workflow:read workflow:write`.
- **Tokens:** the app's token works only with the MCP server, not the rest of the API. It lasts an hour and the client renews it by itself.
- **Disconnecting:** connected apps are listed under **Profile → Connected apps**, and you get a security notice when one connects. **Disconnect** stops one at once.

The server needs `auth.public_url` (its address as browsers see it) for sign-in to work.

### With an API token instead

For scripts, CI, or clients without OAuth, make an API token (**Profile → API tokens**) scoped to what the client may do. For building workflows, that's `workflow:read`, `workflow:write`, `integration:read`, `org:read` and, to read run details, the default read scopes. Add `script:manage`, `snippet:manage` or `form:manage` (and their `:read`) for those drafts, and `engine_project:read` and `engine_project:manage` for projects.

Over HTTP:

```sh
claude mcp add --transport http huxley https://huxley.example.com/mcp \
  --header "Authorization: Bearer hxp_…"
```

Over stdio, for clients that start servers as local commands:

```json
{ "mcpServers": { "huxley": {
    "command": "huxley", "args": ["mcp"],
    "env": { "HUXLEY_SERVER": "https://huxley.example.com", "HUXLEY_TOKEN": "hxp_…" } } } }
```

## What it can do

| Tool | |
|---|---|
| `list_organizations`, `list_integrations`, `get_integration`, `list_actions` | what there is to build with |
| `get_workflow_schema` (also the resource `huxley://schemas/hwf/v1.json`) | every step type and field |
| `list_workflows`, `get_workflow` | existing workflows and their drafts |
| `validate_workflow` | a document's problems, without saving it |
| `test_workflow_document` | test-run a document without saving it, with mocked steps; returns a run id |
| `create_workflow_draft`, `update_workflow_draft` | save it as a draft |
| `test_run_workflow` | test-run a saved draft for real |
| `get_run`, `list_runs` | runs, with each step's inputs, outputs and errors |
| `list_scripts`, `get_script`, `create_script_draft`, `update_script_draft` | library scripts and their drafts |
| `list_snippets`, `get_snippet`, `create_snippet_draft`, `update_snippet_draft` | snippets and their drafts |
| `list_forms`, `get_form`, `create_form_draft`, `update_form_draft` | forms and their drafts |
| `list_datasets`, `query_dataset` | data |
| `list_engine_projects`, `get_engine_project`, `create_engine_project`, `update_engine_project`, `add_project_items`, `remove_project_items` | [engine projects](engine-projects.md) and what's in them |
| `list_project_pages`, `get_project_page`, `write_project_page`, `delete_project_page` | a project's knowledge pages |

These groups appear while their module is on:

| Group | Tools |
|---|---|
| Service desk | `find_tickets`, `get_ticket`, `get_ticket_notes`, `recommend_assignees`, `similar_tickets`, `add_ticket_note` (internal by default), `update_ticket` (priority, queue, assignee) |
| Clients (CRM) | `list_contacts`, `get_client_health` |
| Assets (CMDB) | `find_assets`, `get_asset` |

Documents can be YAML text or JSON objects.

### Drafts of scripts, snippets and forms

They work like workflow drafts ([ADR-122](adr/0122-drafts-for-forms-scripts-and-snippets.md)): the create tools make the item with only a draft, and the update tools replace its draft on its current revision. A person publishes them.

| Tool | Arguments |
|---|---|
| `create_script_draft` | `org_id`, `key`, `name`, `language` (`pwsh`, `python` or `javascript`), `source`, and optionally `description`, `parameters` (a JSON Schema object of its inputs) and `project_id` |
| `update_script_draft` | `id`, `source`, and optionally `parameters` (left out, they stay) |
| `create_snippet_draft` | `org_id`, `key`, `name`, `format` (`text`, `markdown`, `html`, `json`, `yaml`, `xml` or `prompt`), `content`, and optionally `description` and `project_id` |
| `update_snippet_draft` | `id`, `content` |
| `create_form_draft` | `org_id`, `key`, `name`, `schema` (a JSON Schema object of its fields), and optionally `description`, `ui` (hints such as `order`, `help`, `placeholder`, `widget`, `show_if`) and `project_id` |
| `update_form_draft` | `id`, `schema`, and optionally `ui` (left out, the hints stay) |

`create_workflow_draft` takes `project_id` too. A form schema that doesn't fit comes back as an error naming each field, such as `422 Unprocessable Entity: schema.properties.photo: fields are strings, numbers, integers, booleans, or arrays of choices`, so the model can fix it.

### Engine projects

| Tool | Arguments |
|---|---|
| `list_engine_projects` | optionally `org_id`, and `archived: true` to include archived ones |
| `get_engine_project` | `id`. The project, its `items` by kind (`{ id, key, name, folderId }`) and its `pages` (`slug`, `title`, `revision`, `size`) |
| `create_engine_project` | `org_id`, `name`, and optionally `key` (made from the name if left out) and `description` |
| `update_engine_project` | `id`, and any of `name`, `description` (empty clears it) and `archived` |
| `add_project_items` | `project_id`, `kind` (`workflow`, `form`, `script`, `snippet` or `dataset`), `item_ids` |
| `remove_project_items` | the same. Items that aren't in that project are refused, and nothing changes |
| `list_project_pages` | `project_id` |
| `get_project_page` | `project_id`, `slug` |
| `write_project_page` | `project_id`, `slug`, and optionally `title`, `body` and `revision` |
| `delete_project_page` | `project_id`, `slug` |

`write_project_page` creates the page if there's none with that slug (its title is the slug unless given). To change a page, pass the `revision` that `get_project_page` returned. Without a revision, an existing page isn't overwritten: the error gives its revision. If someone saved it since that revision, nothing is saved, and the error says which revision it's at now, so the model can read it again and merge its changes in.

The `create_` tools' `project_id` is checked as the API checks it: you need `engine_project:manage` at the item's organization, and the project must be of that organization and not archived. Nothing is made when it's refused.

## Your workflows as tools

A published workflow with an `mcp_tool` trigger becomes a tool of its own:

```yaml
spec:
  triggers:
    - { type: mcp_tool, description: "Resets a user's password and emails them a temporary one." }
  inputs: { type: object, required: [email], properties: { email: { type: string } } }
```

How workflow tools work:

- **Naming:** each is `run_<workflow key>` (hyphens become underscores; a suffix tells apart same-key workflows of different organizations).
- **Inputs and description:** the workflow's input schema becomes the tool's, and the trigger's `description` tells the model what it does (default: the workflow's description).
- **Calling one** starts a run of the **published** version as you, and waits up to 25 seconds. It returns the outputs, or the run's id if it's still going.
- **Who sees them:** only people who may run the workflow (`workflow:run`) see it as a tool.
- **In the [assistant](assistant.md):** these tools are offered there too, and every run waits for your approval.

## Safety

- **Every tool call runs as you.** It's made through Huxley's own API with your token, so it gets your permissions, narrowed by the token's (or connected app's) scopes, and the same validation. A refused call comes back as an error the model can read.
- **Drafts only.** No tool publishes anything, and the only thing a tool deletes is a knowledge page. A person reviews and publishes what an AI built.
- **Audited.** Everything done through MCP is in the audit log with `via = mcp`.
