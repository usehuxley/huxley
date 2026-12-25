# The assistant

The assistant is an AI you chat with inside Huxley. Ask it about a ticket or a client, get a summary, find similar tickets, or have it build and fix workflows. It looks things up in Huxley for you and asks before it changes anything.

**Who this is for:** anyone on your team who uses Huxley day to day: technicians, dispatchers, account managers and automation builders.

**Before you start:**

- You need permission to use the AI assistant (`ai:use`) in the organization you're working in. Technicians, Administrators and Owners have it.
- An administrator must have set up an AI provider for your organization (or one above it). See [AI providers and steps](ai.md).

If you don't see **Assistant** under **Home**, or **Ask the Assistant** on tickets, you don't have the permission. Ask an administrator.

If no AI provider is set up, the **Assistant** page says **The assistant needs an AI provider** instead of showing the chat. If you can manage AI settings (`ai:manage`), click **Set Up an AI Provider** to go to **Settings → AI**; otherwise, ask an administrator to set one up. Your earlier conversations stay in the list.

## What it can do

The assistant can use the same tools as Huxley's [MCP server](mcp.md). Depending on which parts of Huxley your organization uses, you can ask it to:

- **Work with tickets:** find tickets, read a ticket and its notes, summarise it, find similar tickets, and suggest who should take it. With your approval, add an internal or public note, or change the priority, queue or assignee.
- **Look up clients and assets:** list a client's contacts, explain a client's health score, find assets and read their details.
- **Build automation:** explain an integration, write a workflow, script, snippet or form and save it as a draft, test-run a workflow, and find out why a run failed.
- **Look at your setup:** organizations, integrations, workflows, runs, scripts, snippets, forms, datasets and engine projects.
- **Run your own workflow tools:** workflows your team has published as tools (see [Your workflows as tools](mcp.md#your-workflows-as-tools)).

## What it can't see or do

- **It acts as you.** Every lookup and change goes through Huxley with your own permissions. It can't see a ticket, client or workflow you couldn't open yourself, and it can't do anything you aren't allowed to.
- **It only saves drafts.** It never publishes a workflow, script, snippet or form. A person reviews and publishes what it builds.
- **It asks before changing anything.** Looking things up happens straight away. Anything that creates or changes something waits for you to approve it (see [Approve what it wants to do](#approve-what-it-wants-to-do)).
- **It can be wrong.** It's an AI model. Check facts, especially anything you'll send to a client.

Everything it does is in the audit log, marked as done through the assistant on your behalf.

## Ask the assistant

1. On the rail, click **Home**, then **Assistant** in the menu.
2. Type your question in the box, for example *Which of my open tickets are about printers?* or *Build a workflow that emails the team when a form is submitted*.
3. Click **Ask**.

The answer appears as it's written. While it looks things up, you see each lookup as it runs (for example "Find tickets: running…"). If you leave the page, it carries on and saves the answer for when you come back.

To follow up, type in **Ask a follow-up…** and click **Send**. The assistant remembers the whole conversation.

<Screenshot alt="Home → Assistant: the conversation list on the left with New Conversation at the top, and on the right a question, the assistant's answer, and a collapsed 'find tickets' tool call under it, with the Ask a follow-up box and Send button below" />

::: tip
Be specific. Name the client, ticket number or workflow, and say what you want back: "Summarise T-1042 in three bullet points for the client" works better than "What's going on with that ticket?"
:::

### Ask about a ticket or a client

You can start a conversation that already knows what you're looking at:

- On a ticket, click **Ask the Assistant** in the bar at the top.
- On a client's page, click **Ask the Assistant** next to the client's name.

The assistant opens with **About the ticket** (or **About the client**) and the record's name above the box. "This ticket" or "this client" now means that one. Try:

- *Summarise this ticket and tell me what's been tried.*
- *Find similar tickets and how they were fixed.*
- *Who should take this?*
- *Add an internal note with what you found.* (You approve the note first.)

<Video title="Asking the assistant about a ticket" summary="45–60s: open a ticket, click Ask the Assistant, ask for a summary and similar tickets, ask it to add an internal note, approve the note, and see the note on the ticket" />

### Ask about an engine project

Automation builders can also chat in an [engine project](engine-projects.md): open the project under **Engine → Studio** and choose its **Assistant** tab. There, the assistant knows the project's items and knowledge pages, creates new items in the project, and can record decisions on its knowledge pages (with your approval). The tab offers starting points such as **Plan This Project from Its Knowledge Pages** and **Review What’s in This Project**.

## Approve what it wants to do

When the assistant wants to create or change something, it stops and shows a **Waiting for Your Approval** box. Each action lists exactly what it will do, such as the note's text or the ticket's new priority.

1. Read each action.
2. Choose **Approve** or **Deny** for each one.
3. Click **Continue**.

Approved actions run. Denied ones don't, and the assistant is told, so it can try another way or ask you what you want.

<Screenshot alt="The Waiting for your approval box with one 'add ticket note' action showing the note text, its Approve and Deny choices, and the Continue button" />

Actions that wait for approval include: adding a ticket note, changing a ticket, creating or updating a draft workflow, script, snippet or form, test-running a workflow, changing an engine project or its knowledge pages, and running one of your workflow tools.

## Your conversations

- **Only you see them.** Conversations are kept per person. Your list is on the left of **Home → Assistant**; click one to carry on.
- **Start fresh** with **New Conversation**. A new conversation is best when you change topic.
- **Delete one** with **Delete Conversation** under it.
- **Locked conversations.** A conversation remembers the access you had while it ran. If you later lose some of it (a role changes, or an organization is taken away from you), the conversation shows **locked**. You can't open or continue it, only delete it.

## Usage and cost

The assistant uses your organization's AI provider and counts towards its monthly token budget. Each turn appears in the AI call log under **Settings → AI** as `assistant`. If the budget runs out and it's set to **Stop at Budget**, the assistant can't answer until it's raised or the month ends.

## Technical details

### API

These need `ai:use` at the organization.

| | |
|---|---|
| `GET /api/v1/assistant/conversations` | Your conversations, each with its `context` (`{ kind, id, label }`) if it has one, and `locked`. Add `?contextKind=…&contextId=…` for only those about one ticket, client or engine project (give both, or `422`). |
| `POST /api/v1/assistant/conversations` | `{ orgId, text, context? }`: start one. Returns it answered, or with actions waiting. `context` is `{ kind, id }` with `kind` `ticket`, `client` or `engine_project`; you need to be able to read it (`ticket:read`, `crm:read` or `engine_project:read`), else `403` (`404` if there's no such record). |
| `GET /api/v1/assistant/availability?orgId=` | `{ provider }`: whether an AI provider is set up at the organization or above |
| `GET /api/v1/assistant/conversations/{id}` | Messages, tool calls and results, and `pending` actions |
| `POST /api/v1/assistant/conversations/{id}/messages` | `{ text }`: send a message (up to 20,000 characters) |
| `POST /api/v1/assistant/conversations/{id}/decisions` | `{ decisions: { "<call id>": true \| false } }`: approve or deny waiting actions |
| `DELETE /api/v1/assistant/conversations/{id}` | Delete a conversation |

A locked conversation answers `403` with the problem type `conversation-locked`. Actions are audited with `via = mcp`.

### Streaming

Send `Accept: text/event-stream` to the start, message and decision endpoints to get the answer as it's written. The response is a stream of Server-Sent Events, each with a JSON `data`:

| Event | Data |
|---|---|
| `text` | `{ text }`: the next piece of the assistant's text |
| `turn_ended` | One model turn ended. Text after this starts a new message. |
| `tool_started` | `{ id, name }`: a tool call started (only tools that run without approval) |
| `tool_finished` | `{ id, isError }` |
| `done` | `{ conversation }`: the conversation as saved, as `GET` returns it. The last event. |
| `failed` | `{ problem }`: why it couldn't answer (a problem object). The last event. |

Problems found before answering starts (validation, permissions, an action waiting for approval) are ordinary error responses, not events.

In an engine project, the assistant is given the items you can see, by kind, and the project's knowledge pages (fenced off as data, up to about 32 KB; it reads the rest with `get_project_page`).
