# Workflows

A workflow automates a job: when something happens, such as a schedule coming round, a form being filled in, a ticket being created or another system calling Huxley, it carries out a list of steps for you and records exactly what it did. This page explains how to find, build, test, publish and run workflows, and ends with the full reference for the workflow format.

**Who this is for:** automation builders, and anyone who runs or looks after workflows. If you've never built one, do [Your first workflow](getting-started.md) first.

**Before you start:**

- The **Engine** space on the rail holds everything on this page. You see what your permissions allow, in the organizations where you have them:

  | You want to… | Permission |
  |---|---|
  | See workflows, their runs and variables | View workflows (`workflow:read`) |
  | Create and edit drafts, and test-run them | Edit workflows (`workflow:write`) |
  | Publish, archive, restore and delete workflows | Publish workflows (`workflow:publish`) |
  | Start, cancel and resume runs of published versions | Run workflows (`workflow:run`) |
  | Set variables and secrets | Manage variables (`variable:manage`) |

- Permissions are granted per organization and apply to the organizations below it. The **Technician** role can view and run workflows; **Owner** and **Administrator** can do everything.

## How workflows work

A few ideas come up everywhere in the engine:

- **Triggers** decide when a workflow runs: by hand, on a schedule, from a webhook, on an event in Huxley, from a form, and more. A workflow can have several.
- **Steps** are what it does, top to bottom. A step can call an API, open a ticket, ask AI a question, wait for someone's approval, repeat for each item in a list, and so on. Each step's result is kept, and later steps can read it.
- **Inputs** are what a workflow is given when it starts (for example a user's email address). **Outputs** are what it hands back at the end.
- **Expressions** are small formulas in `{{ }}` that fill in values as the workflow runs, such as `{{ inputs.email }}` or `{{ steps.lookup.output.name }}`. See [Expressions](expressions.md).
- **Drafts and versions.** You edit a **draft**. **Publishing** turns the draft into the next numbered **version**, which can never change afterwards. Triggers always run the published version, so editing the draft is safe.
- **Runs.** Each time a workflow runs, Huxley records a **run**: every step's input, output, timing and errors. Each step's result is saved before the next starts, so a run carries on where it was if the server restarts.

Under the hood, a workflow is a document in the **Huxley Workflow Format (HWF)**, written in YAML. The visual editor and the code view edit the same document; the [reference](#reference) at the end describes it.

## Find a workflow

Go to **Engine → Workflows**. The list shows, for each workflow:

- **Version**: the published version, with **Draft v…** when the draft has changes that aren't published yet.
- **Live triggers**: what starts the published version, such as a schedule, a webhook or a form. **Manual only** means it only runs when someone starts it.
- **Last run** and **Runs, 7 days**: how it's been doing (test runs don't count).

<Screenshot alt="Engine → Workflows: the list with Version, Live triggers, Last run and Runs, 7 days columns, a folder row at the top, the search box, the Tags, Trigger and Status filters, and the New Workflow button" />

To narrow the list:

- Type in the search box to search names, keys, tags and triggers.
- Use the **Tags**, **Trigger** and **Status** filters. **Status** picks published, unpublished changes, never published or archived workflows. Click a tag on a row to show only that tag.
- Click a folder to open it, and the breadcrumb above the title to go back up. Searching or filtering looks through the folder you're in and every folder below it.

### Organize workflows into folders and tags

Folders and tags keep a long list manageable. You need Edit workflows (`workflow:write`) in the folder's organization.

- **Make a folder:** click **New Folder** in the folder you're in.
- **Rename, move or delete a folder:** open it and use **Rename or Move** or **Delete Folder**. Deleting a folder moves what was in it up a level; it never deletes a workflow.
- **Move workflows:** drag a row onto a folder row or onto the breadcrumb. Or tick several rows and click **Move To…**.
- **Tag workflows:** point at a row and click **+ Tag**, or tick several rows and click **Tags…**. In the editor, use **Tags** in the top bar.

The **System** folder holds workflows installed from Huxley's built-in packs, one subfolder per pack (for example **System / ConnectWise Automate**). You can edit, publish and archive those workflows, but you can't rename, move or delete the System folders or add folders to them. Workflows from other [packs](packs.md) go into **Packs / *pack name***, which you can reorganize freely. See [Folders and tags](folders.md) for more.

## Create a workflow

1. Go to **Engine → Workflows** and click **New Workflow**.
2. Type a **Name**. Huxley makes the **Key** from it; change it if you like. The key is how forms, other workflows and packs refer to the workflow, and must be unique in the organization.
3. If you work in more than one organization, pick the **Organization** it belongs to. A workflow can see and act on its organization and the organizations below it.
4. Optionally pick an engine **Project** to put it in (see [Engine projects](engine-projects.md)).
5. Click **Create**. The editor opens with a draft that has one example step.

### Start from a template

Templates are ready-made workflows you fill in and adjust. Go to **Engine → Workflows**, click **New Workflow**, then click **Start From a Template Instead**.

The built-in templates include:

- **Request and notify**: a form, and a workflow that tells your team about each request.
- **Form that runs a script**: a form whose answers become a library script's parameters.
- **Approve, then call an API**: a webhook, an approval, then an HTTP request.
- **Scheduled health check**: calls a web address on a schedule and alerts when it fails.
- **Compliance tests** for Microsoft 365, Entra ID, Intune and the Huxley Agent, such as *MFA is enforced in Entra ID*, for [Compliance](compliance.md) control tests.

Pick one, give the workflow a **Name** and **Key**, pick its **Organization**, fill in what the template asks for (such as who to tell or which script to run) and click **Create Draft**. You get a draft, plus the template's form if it has one, to review and publish. Using a template needs Edit workflows (`workflow:write`), and Manage forms (`form:manage`) if it includes a form.

**Your own templates.** In a workflow's editor, **⋯ → Save as Template…** saves its draft as a template for its organization and every organization below. Give it a **Template name**, an optional **Category** and **Description**, and click **Save as Template**. If a form starts the workflow, the form is saved with it. This needs Publish workflows (`workflow:publish`). You can delete your own templates from the template gallery.

## Build a workflow in the editor

Open a workflow from **Engine → Workflows** to edit it. The editor has a bar along the top, the canvas in the middle and a side panel on the right.

<Screenshot alt="The workflow editor for a workflow with an If step: the top bar (name, problem count, Runs, Tags, Versions, Save Draft, Run, Publish, ⋯), the canvas with Start, steps branching into Then and Else and meeting again, Finish, and the If the run fails column; the selected step's settings in the side panel" />

**The top bar:**

- The workflow's name, with a pencil to rename it or change its description. A count of **problems** appears when something would stop it publishing; click it to see them.
- **Runs** and **Versions** open its recent runs and published versions. **Tags** sets its tags.
- **Save Draft** (or `Ctrl+S` / `⌘S`) saves your changes. **Discard** throws away unsaved changes.
- **Run** starts it (see [Test a draft](#test-a-draft) and [Run a workflow](#run-a-workflow)).
- **Publish v…** publishes the saved draft as the next version.
- **⋯** holds **Runs As…**, **Save as Template…**, **Archive…** (or **Restore**) and **Delete…**.

**Design and Code.** The switch at the top right of the canvas changes between **Design** (the flow chart) and **Code** (the same draft as YAML). Save before switching.

With nothing selected, the side panel shows the workflow's **Overview**: its description, its problems (click one to go to its step), who its runs act as, the published version's triggers (a webhook's address, a schedule's next run, the last failure), its recent runs and its versions.

### Add, change and remove steps

1. Point at any line on the canvas and click **+**.
2. The side panel shows **Add a step**. Type in **Find a step** (for example `ticket`, `AI` or `HTTP`), or browse the groups: **Actions**, **Data**, **Control flow** and **Finish**. Steps that belong to a module your organization hasn't turned on aren't offered.
3. Click a step type. It's inserted where you clicked, and selected.
4. Fill in its settings in the side panel. Each step has a **Step id**: other steps read its result as `steps.<id>.output`.
5. Click **Save Draft**.

To change a step, click it. Settings every step has, such as a display name, **Only if** (a condition), **Timeout**, **Retry**, **Continue if it fails** and **Act on AI output without approval**, are folded under **Name, condition, retries and more**. **Move Up**, **Move Down** and **Delete Step** are at the bottom of the panel.

<Screenshot alt="The Add a step side panel with the Find a step box and the Actions group listing HTTP request, GraphQL request, Run script, Send email and more" />

**Expression fields** are small code editors. Inside `{{ }}` they suggest what the step can read: the workflow's inputs, steps that have run by then, loop items, variables, filters and functions. Mistakes, such as a step that hasn't run yet, are underlined as you type. **Preview with the Last Run** shows what the field would give, using the workflow's most recent run (a test run is enough).

**Branches and loops.** **If**, **Switch**, **Parallel**, **For each** and **Try** steps split into labelled branches that meet again below. Click **+** inside a branch to add steps to it. **Switch** and **Parallel** have **Add Case** or **Add Branch** in their settings. A **For each** loop ends with a dashed **Next item** line back to its start.

The canvas only lets you build what the format allows, so connections follow from the order and nesting of the steps. Scroll or drag to move around. Double-click an empty part of the canvas to zoom in there (hold Shift to zoom out), or use the controls at the bottom left to zoom, flip the flow between top-to-bottom and left-to-right, and show or hide the minimap.

### Set the outputs

Click **Finish** at the bottom of the canvas. Under **Outputs**, each output has a name and a value (usually an expression such as `{{ steps.lookup.output.id }}`). **Add Output** adds one. Workflows that run this one read them as `steps.<id>.output.<name>`, and a webhook that waits for the run answers with them.

### Handle failures and other endings

Steps in a **completion handler** run after the main steps are done:

- **If the run fails** (always shown): runs when a step failed and nothing caught the error, for example to notify someone. The run still counts as failed.
- **Add Handler** (top left of the canvas) adds **If the run succeeds**, **If the run is cancelled** or **Always** (runs last, however the run ended).

An added handler with no steps has a remove button. See [Completion handlers](#completion-handlers) for exactly when each runs.

### Choose what starts it

Click **Start** at the top of the canvas. The side panel, **What Starts This Workflow**, lists its triggers.

1. Under **Add a trigger**, choose a type: **Manual**, **Schedule**, **Webhook**, **Event**, **Poll**, **Integration event**, **Form** or **MCP tool**.
2. Fill in its settings, for example a schedule's **Cron** or **Interval**, or a form's **Form key**.
3. Save and publish. Trigger changes take effect when you publish.

Every workflow can be started by hand, whether or not it lists **Manual**. To pause a trigger without removing it, clear **Starts runs**; it's shown as **Off**. **Remove Trigger** deletes it.

| Trigger | Starts a run when… |
|---|---|
| **Manual** | Someone clicks **Run**, or calls the API. |
| **Schedule** | A time comes round: a **Cron** expression (such as `0 7 * * 1-5` for 7am on weekdays) or an **Interval** (such as `15m`), in the organization's time zone unless you set another. **Inputs** gives each scheduled run its inputs. |
| **Webhook** | Another system sends a request to the workflow's own web address, shown in the Overview. |
| **Event** | Something happens in Huxley, such as `ticket.created`, in the workflow's organization or below. **Only if** narrows it down. |
| **Poll** | An integration's list (for example new users in Microsoft 365) has new or changed items, checked every so often. |
| **Integration event** | A connected system sends Huxley an event, such as a device going offline. |
| **Form** | Someone submits the [form](forms.md) with this key. Its answers are the inputs. |
| **MCP tool** | An AI client or [the assistant](assistant.md) calls it as a tool (see [MCP server](mcp.md)). |

The [trigger reference](#triggers) has every setting.

### Set the inputs

A workflow's inputs are what a run takes: the answers of a form, the body of a webhook, the inputs of a schedule or of a workflow that runs this one. Steps read them as `inputs.<name>`, and a run whose inputs don't fit is refused.

1. Click **Start** at the top of the canvas. **Inputs** is below the triggers.
2. Click **Add Input**, and fill in:
   - **Name**: what steps read, as in `inputs.email`. Letters, digits and underscores.
   - **Label**: shown instead of the name where people fill it in.
   - **Type**: **Text**, **Number**, **Whole number**, **Yes or no**, **List** or **Object**.
   - **Required**: a run must give it.
   - **Secret**: kept encrypted with the run and shown as `«redacted»`, like a password.
   - **Default**: used when a run doesn't give it. Lists and objects are typed as JSON.
   - **Allowed values** (text and numbers): comma-separated; empty allows any value.
   - **Description**: what it's for.
3. Save the draft. **Remove Input** deletes one.

Other JSON Schema settings an input has, such as `minimum` or `format`, are kept as they are; change them in **Code**. Inputs written in a way the panel can't show (for example with `$ref`) can only be edited in **Code**.

Adding a required input, or removing one, is a breaking change for workflows that run this one: the publish dialog says so (see [Publish a workflow](#publish-a-workflow)).

### Edit as YAML

Click **Code** at the top right of the canvas to edit the draft as YAML, with completion from the workflow schema. Problems are listed under the editor as you type. Click **Design** to go back (save first). The [reference](#reference) describes every field.

## Test a draft

A **test run** runs the saved draft without publishing it. It's real: steps that change other systems really change them, so test against test data where you can.

1. Click **Save Draft**, and fix any problems (a draft with problems can't be tested).
2. Click **Run**.
3. In **Inputs**, type the inputs as JSON, for example `{ "email": "ada@example.com" }`.
4. Click **Test Run the Draft**. The run page opens and follows the run live.

On the run page, **Run Again From Here** on a top-level step starts a new test run of the current draft from that step. The steps before it keep this run's results, so you don't repeat slow steps or ones that change things.

Test runs need Edit workflows (`workflow:write`).

## Publish a workflow

1. Save the draft and fix any problems.
2. Click **Publish v…** (for example **Publish v3**).
3. Read what the dialog says publishing changes (see below), and optionally type **Release notes**.
4. Click **Publish Version …**.

The new version replaces the previous one for every trigger straight away. Runs already going carry on with the version they started with. Every version is kept: **Versions** lists them, marks the **Live** one, and lets you compare any two versions, or a version and the draft.

**Changes other workflows rely on.** A workflow's inputs and outputs are what other workflows depend on when they run it as a step. The publish dialog lists what the draft changes in them. A change is **breaking** when a workflow that calls this one could now fail or miss what it reads: a new required input, an input or output removed, or a type or list of allowed values that got narrower. If a breaking change affects a published workflow that calls this one, the dialog lists it and what breaks, and you tick **Publish anyway: I'll update the workflows that call it** to go ahead. Breaking versions are marked **Breaking** in **Versions**.

<Screenshot alt="The Publish version dialog listing changes to inputs and outputs since the last version, one breaking change, a calling workflow with what breaks in it, the Release notes field and the 'Publish anyway' checkbox" />

## Run a workflow

To run the published version by hand:

1. Open the workflow and click **Run**.
2. Fill in **Inputs** as JSON (or leave `{}` if it takes none).
3. Click **Run Version …**.

A run you start acts as you, so it can only do what you're allowed to do. You need Run workflows (`workflow:run`).

## Follow and fix runs

### The run page

Each run has its own page. It draws the run on its workflow: the path it took is green and a step that failed is red. While the run is going, the page follows it live. Below, each step lists its **Input**, **Output** or **Error**, and any retries.

- **Cancel** stops a running run: nothing new starts, and workflows it started stop too.
- **Resume** restarts a failed run after you've fixed the cause (for example a missing permission in another system). Steps that succeeded aren't run again.
- **Run Again From Here** starts a test run of the draft from that step (see [Test a draft](#test-a-draft)).
- **Explain with AI**, on a failed run, asks the AI model chosen for chat in [Settings → AI](ai.md#choose-the-models) what went wrong, the likely cause and what to do. It sends the failed step's definition, input (with secrets already hidden) and error. Nothing is saved.

Very large inputs and outputs (over 256 KB by default) show their size and a download link instead.

<Screenshot alt="The run page of a failed run: the run graph with the path in green and the failed step in red, the steps list with the failed step's Error expanded, and the Resume button" />

### Engine → Runs

**Engine → Runs** has two views:

- **All Runs**: every run you can see, newest first. Filter by **All**, **Running**, **Failed**, **Succeeded** or **Cancelled**, and search by workflow name. Click a run to see its graph and steps beside the list.
- **Failures**: failed runs of published versions over the last 24 hours, 7 days or 30 days, grouped by workflow, the step that failed and the message (numbers and IDs are ignored, so "quota 12 exceeded" and "quota 99 exceeded" group together). Each group shows how often it happened and, when the cause is recognisable, a hint: a rate limit, refused credentials, a timeout, an expression mistake, a blocked address or a server error. Click a group to open its latest run on the failed step, with **Explain with AI**.

<Video title="Finding and fixing a failed run" summary="60–90s: open Engine → Runs → Failures, pick a group, read the failed step's error, click Explain with AI, fix the workflow's draft, test it, publish, then Resume the failed run" />

### Engine → Overview

**Engine → Overview** shows what the engine has been doing over the last 24 hours, 7 days or 30 days: the number of runs, the success rate, failures, typical run times (compared with the period before), what's running or waiting now, runs over time, the top failures, each workflow's figures and what started the runs. It counts runs of published versions in the organizations where you can view workflows; test runs aren't counted.

## Use variables and secrets

**Variables** hold values your workflows share, such as a site address, a client's tenant ID or a threshold, so you don't repeat them in every workflow. **Secrets** are variables for passwords and API keys: they're encrypted, never shown again once saved, and hidden in run history.

Variables are inherited down the organization tree: set one at your MSP and every client gets it, unless a client sets its own value. You can **lock** a variable so organizations below can't change it.

**Add a variable:**

1. Go to **Engine → Variables**.
2. Pick the **Organization** to set it in.
3. Click **Add Variable**, type a **Name**, pick a **Type** (choose **Secret** for passwords and keys), fill in the **Value** and an optional **Description**.
4. Click **Add Variable**.

The page shows each variable's value at each organization: **Set here**, **Override**, **Inherited**, or **Not set, but used** when a workflow reads one that has no value. Click a variable to change its value, override it for an organization, or see which workflows use it under **Used by**. **Copy** copies the expression to paste into a step.

<Screenshot alt="Engine → Variables: the Organization picker, a list of variables with Set here, Override and Inherited badges, a secret shown as hidden, and the Add Variable button" />

An **AI Model** variable holds an AI provider, optionally a connection, and a model, picked from those you've added. The `ai_model` variable is the one AI steps use when they don't choose their own (set it in **Settings → AI → Workflow Default**); add others, such as `ai_fast`, and choose them on a step with **From a Variable**. See [Choose the AI model for a step](ai.md#choose-the-ai-model-for-a-step).

In steps, read variables as `{{ vars.<name> }}` and secrets as `{{ secrets.<name> }}`. You need Manage variables (`variable:manage`) to change them. Variables can also be set on an organization's page under **Settings**.

**Secret inputs.** An input marked `writeOnly: true` in the workflow's inputs, such as a password typed into a form, is treated like a secret: kept encrypted with the run and shown as `«redacted»`.

## Choose who a workflow's runs act as

A run you start by hand acts as you. Runs started by a schedule, webhook, event or public form act as the workflow's **run-as** service account, or as no one if none is set. Workflows started by another workflow act as their parent. What a run may do is limited by who it acts as.

1. In the editor, click **⋯ → Runs As…**.
2. Pick a **Service account**, or **No identity**.
3. Click **Save**.

Setting it needs Publish workflows (`workflow:publish`) and Manage service accounts (`service_account:manage`), since whoever hands out an account's identity can act as it. If the service account is disabled, the workflow's triggers start nothing until it's enabled again or changed. Service accounts are managed under **Settings → Service Accounts** (see [Users and access](accounts.md)).

## Archive, restore or delete a workflow

- **Archive** (**⋯ → Archive…**) stops a workflow's triggers and runs, and keeps its history. Its webhook stops answering. **⋯ → Restore** brings the published version's triggers back.
- **Delete** (**⋯ → Delete…**, or **Delete…** in a row's ⋮ menu) removes the workflow with its draft, versions and triggers. Its past runs stay in **Runs**.

Deleting is refused while something still relies on the workflow, and Huxley lists what: an active form trigger, another active workflow that runs it as a step, or a run still going. Archived workflows don't count, so archive the caller first if you're removing both. Built-in workflows can't be deleted. Both need Publish workflows (`workflow:publish`).

## Scripts in workflows

The **Run script** step runs a PowerShell, Python or JavaScript script from **Engine → Scripts** on one of your [runners](runners.md), in a sandbox. The **Run a script on devices** step runs an approved script on computers with the [Huxley Agent](agents.md). See [Scripts and runners](runners.md) for writing scripts and setting up runners.

## Reference

The rest of this page is reference material for the workflow format. The HWF JSON Schema is at [`/schemas/hwf/v1.json`](/schemas/hwf/v1.json): point your editor at it to get completion in workflow files.

### The workflow document

```yaml
apiVersion: usehuxley.io/v1
kind: Workflow
metadata:
  key: onboard-user            # unique in the organization
  name: Onboard user
  tags: [onboarding]           # optional; used by files and packs
spec:
  inputs:                      # JSON Schema; runs are checked against it
    type: object
    required: [email]
    properties:
      email: { type: string }
  triggers:
    - type: webhook
      auth: { type: hmac, secret: "{{ secrets.hook_secret }}", prefix: "sha256=" }
  steps:
    - id: create
      type: http.request
      with:
        method: POST
        url: "https://api.example.com/users"
        headers: { Authorization: "Bearer {{ secrets.api_token }}" }
        body: { email: "{{ inputs.email }}" }
      retry: { max_attempts: 4, on: ["429", 5xx] }
    - id: tell
      type: core.notify
      with: { to: "role:admin", title: "Created {{ inputs.email }}" }
  outputs:
    id: "{{ steps.create.output.body.id }}"
  on_error:                    # optional completion handlers
    - id: alert
      type: core.notify
      with: { to: "role:admin", title: "Onboarding failed: {{ error.message }}" }
  settings:
    timeout: 1h                # the whole run
    concurrency: 5             # runs beyond this wait their turn
```

- **`inputs`**: a JSON Schema of what the workflow takes. Runs are checked against it.
- **`triggers`**: what starts it (below).
- **`steps`**: run in order. Each step's result is `steps.<id>.output`.
- **`outputs`**: what the run returns.
- **`on_error`**, **`on_success`**, **`on_cancel`**, **`finally`**: [completion handlers](#completion-handlers).
- **`settings`**: a run `timeout` and a `concurrency` limit.

### Triggers

| Type | Starts a run when… |
|---|---|
| `manual` | Someone runs it from the app or the API. Always possible, listed or not. |
| `schedule` | A five-field `cron` (in `timezone`, else the organization's time zone, else UTC) or an `interval` like `15m` comes round. `inputs` are given to each run, and inputs it doesn't give take their **Default**. Missed times run once, then the schedule continues. |
| `webhook` | `POST /hooks/{id}` arrives (the address is in the workflow's Overview and stays the same across versions). Auth: `hmac` (signature header, SHA-256/512/1, optional prefix and signed timestamp), `bearer`, or `basic`. The body becomes the inputs. `response: sync` waits (up to `timeout`, at most 5m) and answers with the outputs; `async` answers 202 with the run id. With a signed timestamp (`timestamp_header`), requests more than 5 minutes old are refused, and a request already received in that window starts no run: it gets `200 {"duplicate": true}`. Without one, a captured request can be replayed, so use a timestamp when the sender supports it. The run gets the request's headers (`trigger.headers`, without `Authorization` and cookies) and query (`trigger.query`); values whose names look like credentials are kept as `«redacted»`. |
| `event` | A domain event matches `event` (e.g. `org.created`, or `org.*`) in the workflow's organization or below, and the `filter` expression is true. The run happens in the event's organization. |
| `poll` | At each `interval` (at least `1m`), calls an integration's list action (`action`, optional `connection`, `with` passed as-is) and starts a run for each item it hasn't seen: `on: new` (default) or `new_or_changed`. `items` is where the list is in the response (e.g. `value`), `item_id` what identifies an item (default `id`). The first check only records what's there. The item is `trigger.item`, and `trigger.change` is `new` or `changed`. A failing check shows in the Overview's triggers. Or `feed` (an http(s) address) instead of `action`: each new item of that RSS, Atom or JSON feed starts a run, keyed on its `id`, with the feed's details in `trigger.feed`; see [Feeds](#feeds). Or `server` (an MCP server's integration key) and `resource` (a resource URI), with optional `connection`: the resource is read at each check and a run starts when its content changes; see [Watching an MCP resource](#watching-an-mcp-resource). |
| `integration_event` | A callback from an integration's vendor arrives on a connection's address (see [Integrations](integrations.md)): `integration` (its key), `event` (a type, `prefix.*`, `*`, or a list), optional `connection` (default: any connection to it in the workflow's organization or below) and `filter`. The run happens in the connection's organization. `trigger` holds `type`, `payload`, `connection` (`id`, `key`, `name`), `integration`, `id` and `received_at`. The workflow can't need inputs. Only events received after the trigger was first published count; **Replay Event** in the connection's inbox sends an older one again. |
| `form` | Someone submits the form with this `form` key, in the workflow's organization. The answers are the inputs (`inputs.<name>`), the run happens in the organization the form was submitted for, and it acts as the person who submitted it. `trigger` holds `form`, `submission` and `context` (the record, for a form run as an Action). A submission that doesn't fit the workflow's inputs doesn't start it. See [Forms](forms.md). |
| `mcp_tool` | Offers the published workflow as a tool to the [MCP server](mcp.md) and [the assistant](assistant.md), named `run_<key>`, with its inputs as the tool's input schema. Optional `description` (default: the workflow's). |

Every trigger can have an `id` (runs read it as `trigger.id`). Any trigger but `manual` can be switched off with `disabled: true`. It stays in the workflow, marked **Off**, but starts no runs once published: a webhook answers 404 and keeps its address, an integration event trigger no longer matches (events are still recorded), and a schedule or poll starts counting again when it's switched back on.

### Steps

Every step type, as the editor's **Add a step** panel lists them. This list is generated from the editor's step catalog; a step that needs a module is offered only while that module is on.

#### Actions

| In the editor | Type | What it does | Needs module |
|---|---|---|---|
| **HTTP request** | `http.request` | Call an API. |  |
| **Read a feed** | `feed.read` | Get the items of an RSS, Atom or JSON feed. |  |
| **GraphQL request** | `graphql.request` | Query or change data through a GraphQL API: one added under Integrations, or any endpoint URL. |  |
| **Call an MCP Server** | `mcp.call` | Call a tool, read a resource or get a prompt from an MCP server added under Integrations. |  |
| **SQL Query** | `sql.query` | Read rows from a database added under Integrations; values go in as parameters. |  |
| **SQL Execute** | `sql.execute` | Insert, update or delete in a database added under Integrations; gives the rows affected. |  |
| **Redis Command** | `redis.command` | Get, set, expire or count keys in a Redis or Valkey database added under Integrations. |  |
| **Find Documents** | `nosql.find` | Find documents in a MongoDB collection, Cosmos DB container, DynamoDB table or Azure table; filters are data, never text. |  |
| **Get a Document** | `nosql.get` | Get one document or item from a document store, by its key or a filter. |  |
| **Insert Documents** | `nosql.insert` | Insert a document (or several) into a document store. |  |
| **Update Documents** | `nosql.update` | Change documents in a document store with update operators. |  |
| **Delete Documents** | `nosql.delete` | Delete documents from a document store, by key or filter. |  |
| **Run script** | `script` | Run a library script in a sandboxed runner. |  |
| **Send email** | `core.email` | Email any address through the instance’s mail server. |  |
| **Run a script on devices** | `core.agent.run_script` | Run an approved library script on Huxley Agent devices (up to 25, of one client) and wait for each to finish. Each device checks the approvals and the policy itself. |  |
| **Ask how it went** | `core.csat.survey` | Ask a resolved ticket’s requester to rate it (by email with one-click links, and in the portal), unless their company opted out or sampling leaves it out. | Client experience |
| **Ask the net promoter question** | `core.nps.send` | Ask contacts here and below who raised a ticket lately (and weren’t asked lately) how likely they are to recommend you, by email and in the portal. | Client experience |
| **Decide a change** | `core.change.decide` | Record whether a submitted change is approved or rejected, by whom, and why. | Service desk |
| **Decide a scope change** | `core.project.scope.decide` | Record whether a project scope change is approved (adding its hours to the budget) or rejected. | Projects |
| **Decide a quote review** | `core.quote.review` | Record whether a quote submitted for review is approved, sent back for changes, or rejected. | Sales |
| **Decide a storefront request** | `core.storefront.decide` | Approve or reject a storefront request waiting for a client approver, with an approval step’s decision or the workflow’s own. Whoever approved must be a client approver at the company. | Storefront |
| **Decide an invoice review** | `core.invoice.review` | Record whether an invoice submitted for review is approved (which approves the invoice), sent back for changes, or rejected. | Billing |
| **Record an invoice sync** | `core.invoice.sync_result` | Record how syncing an invoice to the accounting system went: its ID there when it synced (the invoice is then sent), or why it didn't (it joins the sync error queue). | Billing |
| **List unpaid synced invoices** | `core.invoice.unpaid` | The invoices synced to an accounting system that are not known to be paid, least recently checked first, for reading their status. | Billing |
| **Record invoice payment status** | `core.invoice.status` | Record what the accounting system says is due and paid on invoices (by its IDs); paid invoices raise invoice.paid and clients' balances and credit holds are worked out again. | Billing |
| **Run billing** | `core.billing.run` | Draft invoices for what’s billable in a period. | Invoicing |
| **Submit an invoice for review** | `core.invoice.submit_for_review` | Send a draft invoice to its review workflow. | Invoicing |
| **Send an invoice to accounting** | `core.invoice.request_sync` | Sync an approved invoice to the accounting system. | Invoicing |
| **Read an expense's receipt** | `core.expense.read_receipt` | Have AI read the receipt on an expense (amount, tax, date, vendor) for the person to confirm; it never changes the expense by itself. | Expenses |
| **Decide an expense report** | `core.expense.report_decide` | Record whether a submitted expense report is approved (its expenses are locked), sent back for changes, or rejected. | Expenses |
| **Record an expense report sync** | `core.expense.sync_result` | Record how sending an expense report to the accounting system went: the bill's ID there, or why it didn't go. | Billing |
| **Send an expense report to accounting** | `core.expense.request_sync` | Send an approved expense report to the accounting system as a bill to the person. | Expenses |
| **Import card charges** | `core.expense.import_card_transactions` | Import company card transactions, for example from a bank integration. | Expenses |
| **Find someone’s team leads** | `core.team.leads` | The leads of a person’s teams, as recipients. |  |
| **Decide a purchase order** | `core.purchase_order.decide` | Approve a submitted purchase order or send it back, with an approval step’s decision or the workflow’s own. Whoever approved must be able to approve purchase orders there. | Inventory |
| **Reorder low stock** | `core.purchase_order.reorder` | Draft a purchase order per vendor for what’s at or under its reorder point at an organization’s locations. | Inventory |
| **Find vendors** | `core.vendor.find` | Vendors in the directory by name, or those a client uses. | Inventory |
| **Add or update a vendor** | `core.vendor.upsert` | Add a vendor to the provider’s directory, or update the one with this name; what you leave empty stays as it is. | Inventory |
| **Decide a dashboard submission** | `core.dashboard.decide` | Publish a submitted dashboard or send it back to its author, with an approval step’s decision or the workflow’s own. |  |
| **Record a control test** | `core.grc.record_test` | Keep what a compliance control test found as evidence. A pass counts for the test’s validity period; a failure raises control.failed. | Compliance |
| **Find expiring evidence** | `core.grc.expiring_evidence` | Compliance evidence about to expire, once per piece, with each program owner to tell. | Compliance |
| **Find risk reviews due** | `core.grc.risk_reviews` | Risks whose review is due, and client risk acceptances expiring or lapsed, once each, with each risk owner to tell. | Compliance |
| **Find policy reviews due** | `core.grc.policy_reviews` | Published policies whose review is due, once each, with how many people have not read them and each owner to tell. | Compliance |
| **Find vendor reviews due** | `core.grc.vendor_reviews` | Vendors whose review is due and vendor documents (SOC 2 reports, insurance certificates) about to expire, once each, with each owner to tell. | Compliance |
| **Refresh access maps** | `core.grc.access_map_sync` | Run the access map’s Import From Huxley for one organization, or for every one at or below the run’s whose map has been started. | Compliance |
| **Ask for evidence** | `core.grc.request_evidence` | Ask a client for evidence of a control, in their portal. | Compliance |
| **Ask for a sign-off** | `core.grc.request_signoff` | Ask a client to sign off a program’s control matrix. | Compliance |
| **Ask to accept a risk** | `core.grc.request_risk_acceptance` | Ask a client contact to accept a risk. | Compliance |
| **Ask to read a policy** | `core.grc.request_attestation` | Ask client contacts and staff to read a published policy and confirm it. | Compliance |
| **Record a standards check** | `core.advisory.record_check` | Keep what an automatic check found as a client's alignment with a standard; a drift to misaligned raises standard.misaligned. | Advisory |
| **Find business reviews due** | `core.advisory.reviews_due` | Create the next QBR, EBR or security review for clients whose tier's cadence says one is due, and find overdue action items. | Advisory |
| **Update a business review** | `core.advisory.review.update` | Change a business review’s owner, dates, meeting, summary or notes; what you leave empty stays as it is. | Advisory |
| **Turn a recommendation into work** | `core.advisory.recommendation.convert` | Make an approved recommendation into a ticket, a project or an opportunity. | Advisory |
| **Log a sales email** | `core.sales.log_email` | File an email on the contacts and leads it is to or from, and on their client's open opportunity. | Sales |
| **Capture a lead** | `core.lead.create` | Add a sales lead. | Sales |
| **Update a lead** | `core.lead.update` | Change a sales lead; what you leave empty stays as it is. | Sales |
| **Open an opportunity** | `core.opportunity.create` | Open a sales opportunity for a client. | Sales |
| **Update an opportunity** | `core.opportunity.update` | Change an opportunity’s details; what you leave empty stays as it is. | Sales |
| **Move an opportunity** | `core.opportunity.move` | Move an opportunity to another stage; won or lost closes it. | Sales |
| **Add a sales activity** | `core.sales.activity.create` | Add a task, call, meeting or note to a lead, opportunity, quote or contact. | Sales |
| **Draft a quote** | `core.quote.create_draft` | Draft a quote for people to review and send. | Sales |
| **Draft a storefront quote** | `core.storefront.draft_quote` | Draft the quote for a storefront request that reached sales. | Storefront |
| **Add to campaign** | `core.marketing.add_to_campaign` | Add contacts, or everyone on a list, to a marketing campaign, optionally at a status. | Marketing |
| **Set campaign member status** | `core.marketing.set_member_status` | Record how campaign members responded: registered, attended, no-show, converted and so on. | Marketing |
| **Add to list** | `core.marketing.add_to_list` | Put contacts on a static marketing list. | Marketing |
| **Remove from list** | `core.marketing.remove_from_list` | Take contacts off a static marketing list. | Marketing |
| **Add a campaign** | `core.campaign.create` | Add a marketing campaign. | Marketing |
| **Set campaign status** | `core.campaign.update_status` | Change a marketing campaign’s status. | Marketing |
| **Schedule a campaign email** | `core.marketing.schedule_email` | Schedule a campaign email: a draft, or a new one. | Marketing |
| **Campaign email recipients** | `core.marketing.email_recipients` | Who a campaign email went to, such as who didn’t open it. | Marketing |
| **Opt out of marketing** | `core.marketing.opt_out` | Opt contacts out of marketing email. Workflows can’t opt anyone in. | Marketing |
| **Read a bounce report** | `core.marketing.process_bounce` | Read a message the bounce reports mailbox received; addresses a campaign emailed lately that bounced for good are suppressed. | Marketing |
| **Make the sales order** | `core.sales_order.from_quote` | Make the sales order of an accepted quote, with the lines agreed to (or get the one it has). | Sales |
| **Send for signature** | `core.sign.send` | Send a document for signature: a signing template with each role filled, or a quote, agreement or policy as its PDF with a signature page. envelope.completed follows when everyone has signed. | Document Signing |
| **Void an envelope** | `core.sign.void` | Stop an envelope out for signature. Signers still due to sign are told why. | Document Signing |
| **Get an envelope** | `core.sign.get` | An envelope’s status and its recipients, for example to wait until it’s signed. | Document Signing |
| **Remind signers** | `core.sign.remind` | Email an envelope’s signers who haven’t signed yet their link again (each at most once an hour). | Document Signing |
| **Make a secret link** | `core.secret_link.create` | A one-time link for a password or a file, opened in the client portal. Its URL is sealed in the run’s history; send it with an email or ticket step. | Secret Links |
| **Ask for a secret** | `core.secret_request.create` | Ask a client for a password or file through a one-time link in the client portal. Its URL is sealed in the run’s history; what they send stays with staff. | Secret Links |
| **Read a scope to draft** | `core.scope.context` | Gather an opportunity scope's discovery, the client's environment and past scopes, as text for AI. | Sales |
| **Keep a drafted scope** | `core.scope.write` | Store the sections and open questions AI drafted (sections people edited are left alone). | Sales |
| **Read a scope to estimate** | `core.scope.estimate_context` | Gather a scope's Scope of Work, the client's environment, project templates, past hours, and numbered roles and products, as text for AI. | Sales |
| **Keep a drafted estimate** | `core.scope.write_estimate` | Store the tasks (WBS), products (BOM) and risk AI drafted (rows people edited are kept). | Sales |
| **Sync calendars** | `core.calendar.sync` | Read people's busy time from Microsoft 365 or their calendar feeds. | Workforce |
| **Put an appointment in a calendar** | `core.calendar.write` | Write a ticket's appointment or a sales meeting to its person's calendar, or update or remove it. | Workforce |
| **Gather project status** | `core.project.status` | What happened on a project (or every active one) lately, for a status report. | Projects |
| **Save a status report** | `core.project.report` | Save a status report on a project, optionally shared with the client. | Projects |
| **Create a project** | `core.project.create` | Start a project for a client, laid out from a template if you pick one. | Projects |
| **Get a project** | `core.project.get` | A project with its budget burn, health, progress, phases, milestones and tasks. | Projects |
| **Update a project** | `core.project.update` | Change a project’s status, manager, dates, budget or billing; what you leave empty stays as it is. | Projects |
| **Mark a milestone reached** | `core.project.milestone` | Mark a project milestone reached (or not), by its ID or name. | Projects |
| **Email a report** | `core.report.send` | Email a report as a PDF (or a record’s PDF, such as an invoice), or a dashboard as a PDF, Excel or CSV attachment, with this organization’s numbers. |  |
| **Draft a knowledge article** | `core.kb.draft` | Draft an article (tagged ai-draft) and submit it for review, linked to a ticket if you like. | Knowledge base |
| **Suggest time** | `core.time.suggest` | Suggest a time entry to whoever worked a ticket (unless they logged time on it); they log or dismiss it from My time. | Service desk |
| **Record ticket insight** | `core.ticket.insight` | Show a summary, the people, devices, applications and errors a ticket mentions, and a next step on the ticket. | Service desk |
| **Apply triage** | `core.triage.apply` | Record an AI triage answer and apply it while no one has worked the ticket (or record it in an accuracy evaluation). | Service desk |
| **Score client health** | `core.health.compute` | Score each client here and below for today, from satisfaction, NPS, SLA misses, reopened tickets, ticket volume and renewals; declining clients raise an event. | Client experience |
| **Ask AI** | `ai.prompt` | Send a prompt to an AI provider; the answer is text. |  |
| **Classify with AI** | `ai.classify` | Have AI pick one of your labels for some text. |  |
| **Extract with AI** | `ai.extract` | Have AI pull structured data out of some text. |  |
| **Notify** | `core.notify` | Tell people in the app and by email. |  |
| **Announce** | `core.announce` | Show clients an announcement in the portal, and tell staff. |  |
| **Integration action** | `integration.action` | Call an action of an imported integration. |  |
| **Run workflow** | `subworkflow` | Run another workflow and use its outputs. |  |

#### Data

| In the editor | Type | What it does | Needs module |
|---|---|---|---|
| **Query a dataset** | `dataset.query` | Read rows of a dataset: this organization’s and those below it. |  |
| **Find contacts** | `core.contact.find` | Look contacts up by email or an external id, such as their Entra ID. | Clients and contacts |
| **Get a contact** | `core.contact.get` | Read a contact: their name, email, phones and companies. | Clients and contacts |
| **Get a quote** | `core.quote.get` | Read a quote, with its lines and totals. | Sales |
| **Find sales follow-ups** | `core.sales.follow_ups` | Sent quotes about to expire, overdue tasks and deals past their close date, once each when run daily. | Sales |
| **Add or update a contact** | `core.contact.upsert` | Update the contact with this email (or external id), or add them. | Clients and contacts |
| **Get company details** | `core.company.get` | An organization’s company details, sites and account team. | Clients and contacts |
| **Update company details** | `core.company.update` | Change status, relationship, website, phone or notes; the rest stays. | Clients and contacts |
| **Open a ticket** | `core.ticket.create` | Open a ticket for an organization; the SLA applies as usual. | Service desk |
| **Get a ticket** | `core.ticket.get` | Read a ticket, and its notes if asked. | Service desk |
| **Find tickets** | `core.ticket.find` | Tickets here and below, by queue, assignee, state or search. | Service desk |
| **Update a ticket** | `core.ticket.update` | Change fields, assignment or status; what’s left out stays. | Service desk |
| **Add a ticket note** | `core.ticket.note` | An internal (default), public or resolution note. | Service desk |
| **Dispatch a ticket** | `core.ticket.dispatch` | Assign it by its queue's dispatch: round-robin, by load or by skills. | Service desk |
| **Escalate a ticket** | `core.ticket.escalate` | Move it up to the next support tier: its queue and team, with nobody assigned (e.g. on an SLA breach). | Service desk |
| **Fetch mail** | `core.mail.fetch` | Fetch new mail from IMAP and Microsoft 365 mailboxes; each new message raises email.received. | Service desk |
| **Embed tickets** | `core.ticket.embed` | Embed new and changed tickets with the embeddings provider, so they can be searched by meaning. | Service desk |
| **Sync assets** | `core.asset.sync` | Run a dataset → asset mapping: rows become assets, matched and kept up to date. | Assets |
| **Get a device task** | `core.agent.get_task` | A Huxley Agent task: its status, exit code and output. |  |
| **List devices** | `core.agent.list_devices` | Huxley Agent devices in this organization and below. |  |
| **Get a device’s inventory** | `core.agent.get_inventory` | Hardware, OS, disks, network and software a Huxley Agent device last reported. |  |
| **Revoke a device** | `core.agent.revoke_device` | Stop trusting a Huxley Agent device, e.g. after a security alert; it must enrol again to come back. |  |
| **Quarantine a device** | `core.agent.quarantine_device` | Stop a Huxley Agent device until staff approve it again, e.g. while a security alert is looked at. |  |
| **Get agent evidence** | `core.agent.get_evidence` | For GRC control tests and audits: the Huxley Agent signing root, signed policy rules, the organization’s controls, approvers, devices, and what ran with who approved it. |  |
| **Sync a device to its asset** | `core.agent.sync_inventory` | Match a Huxley Agent device’s latest inventory to an asset (its id, serial number, then hostname) and update it, or make one. | Assets |
| `core.discovery.ingest` | Feeds devices into [network discovery](discovery.md) from somewhere other than an agent's scan, such as a DHCP server's leases or a vendor's API. `hosts` is a list in the discovery results format (`{ ip, macs: [{ mac, via }], hostname, open_tcp, snmp, mdns, ssdp, netbios }`; `via` is `dhcp` or `api` for imports). They're kept as a scan of `org_id` (default: the run's organization, or one below it) at `site_id`, named by `source` (default `import`), and matched to devices found before and to assets at once. `create_missing` is `review` (default: new devices wait for review), `auto` (devices Huxley is sure about become assets) or `never`. A host that isn't in the format (an address that isn't an IP address, say) is left out with a warning; the rest are imported. Fails with `kind: discovery_off`, importing nothing, when the client has [switched network discovery off](discovery.md#the-clients-off-switch) in the portal. Output: `{ scanId, found, new, changed, linked, created, review, links, deviceIds, skipped, warnings }`, where `links` is how many links between devices the hosts show (from `snmp` `lldp`, `cdp` and `fdb`, kept as `api` links; see [Topology](discovery.md#topology)), `skipped` how many hosts were left out and `warnings` why (the first 50). Needs [Assets](assets.md). |
| `core.discovery.reconcile` | Matches a discovery scan's (`scan_id`) devices to devices found before and to assets again, from the results it kept. `create_missing` as above (default: the scan's profile's, or `review`). Output: as `core.discovery.ingest`'s. Needs Assets. |
| `core.discovery.list_devices` | Devices network discovery found at the run's organization and below, most recently seen first: optionally by `status` (`new`, `approved`, `ignored` or `managed`), `org_id`, `site_id`, `suggested_type` (an asset type's key) or `missing` (`true`: not seen lately), and up to `limit` (1 to 1000, default 200). Output: `{ devices }`. Needs Assets. |
| `core.discovery.approve` | Keeps discovered devices as assets: each of `device_ids` (up to 200) becomes a new asset of `type_key` (an asset type's key; default: its suggested type), or one device is merged into the existing asset `merge_into`, whose values set by hand stay. The run's identity (the person who started it, or the workflow's run-as service account) needs `discovery:review` where each device is. Devices that can't be approved are listed, and the rest go ahead. Raises `discovery.device_approved`. Output: `{ devices, problems: [{ id, reason }] }`. Needs Assets. |
| `core.discovery.ignore` | Sets discovered devices aside: each of `device_ids` (up to 200) leaves the review queue, and scans stop updating its asset. Optionally with a `reason`. Needs the same identity as `core.discovery.approve`. Raises `discovery.device_ignored`. Output: `{ devices, problems }`. Needs Assets. |
| `core.discovery.scan` | Scans a [discovery profile](discovery.md#profiles) (`profile_id`, at the run's organization or below) with its first collector that's ready, one of the profile's own organization's agent devices; one that doesn't take the scan in time hands it to the next. Optionally a `collector` of the profile's to try first, and only some of its `ranges` (each inside one of the profile's) or `methods`. The scan needs every gate open (the client's opt-in, the client not having switched discovery off, and the signed agent policy); otherwise the step fails with the reason. With `wait` (default true), waits until the scan has finished and its results are in, up to the step's `timeout`. Output: `{ scanId, profileId, deviceId, status, succeeded, reason, found, refusedRanges, stats }`. Needs Assets and the Huxley Agent. |
| `core.discovery.connected_clients` | The organizations below the run's (or below `org_id`) with their own connection to `integration` (its key, e.g. `unifi`), for importing each client's devices with its own connection: run the import as a `subworkflow` with `org_id` set to each one. Only those with Assets on; clients that have switched network discovery off are in `skipped` instead. Output: `{ clients: [{ orgId, name, connections }], skipped: [{ orgId, name, reason }] }`. Needs Assets. |
| `core.discovery.list_profiles` | [Discovery profiles](discovery.md#profiles) at the run's organization and below (or `org_id` and below): optionally only `enabled` ones, those at `site_id`, or `allowed` ones (the MSP opted the client in and the client hasn't switched discovery off). Output: `{ profiles }`. Needs Assets. |
| `core.discovery.missing_devices` | Marks discovered devices that no scan has seen for `days` (1 to 365, default 14) as missing, at the run's organization and below (or `org_id` and below), and raises `discovery.device_missing` for each, once. A device seen again is no longer missing. Ignored devices and agents' own are left out. Output: `{ count, devices: [{ id, orgId, siteId, status, assetId, displayName, ips, lastSeen }] }`. Needs Assets. |
| **Move a story** | `core.story.move` | Move a Development story to a state, or to the first state of a category. | Development |
| **Update a story** | `core.story.update` | Change a Development story’s title, description, type, owners, labels, estimate or deadline. | Development |
| **Create a story** | `core.story.create` | Add a Development story, for example from a bug ticket. | Development |
| **Get a story** | `core.story.get` | A Development story by its ID or number (DEV-42). | Development |
| **Find stories** | `core.story.find` | Development stories by title words, state, epic, iteration, owner or label. | Development |
| **Comment on a story** | `core.story.comment` | Add a comment to a Development story, telling the people mentioned. | Development |
| **Record a warranty** | `core.asset.set_warranty` | Record a warranty a vendor lookup found for an asset; the same reference is updated, not repeated. | Assets |
| **Find expiring warranties** | `core.asset.expiring_warranties` | Warranties of assets in use ending within some days, once each; each raises asset.warranty_expiring. | Assets |
| **Find expiring certifications** | `core.workforce.expiring_certifications` | Certifications people hold that expire within some days, once each, with the person and their leads to tell. | Workforce |
| **Renew an agreement** | `core.contract.renew` | Roll an agreement whose term has ended on to its next term, as an automatic renewal does. | Agreements |
| **Update an agreement** | `core.contract.update` | Change an agreement’s status, end date, automatic renewal, renewal notice or notes. | Agreements |
| **Get an agreement** | `core.contract.get` | Read an agreement: its status, term, allowances and lines. | Agreements |
| **Agreement usage** | `core.contract.usage` | The time that fell under an agreement in a period, and its totals. | Agreements |
| **Embed articles** | `core.kb.embed` | Embed newly published knowledge base articles, so they can be searched by meaning and suggested on tickets. | Knowledge base |
| **Read a knowledge template** | `core.kb.template` | A knowledge template by key (here or the nearest organization above), for an AI step to write to. found is false if there is none. | Knowledge base |
| **Find skill gaps** | `core.workforce.insights` | Find work few people are qualified for, recent tickets worked without their requirements, and certifications about to expire. | Workforce |
| **Check timesheets** | `core.timesheet.check` | Find whom to remind about timesheets: not submitted, under-logged days, or entries without notes. | Workforce |
| **Decide a timesheet** | `core.timesheet.decide` | Approve or reject a submitted timesheet, with an approval step’s decision or the workflow’s own. Whoever approved must review the person’s timesheets. | Workforce |
| **Decide time off** | `core.time_off.decide` | Approve or decline requested time off, with an approval step’s decision or the workflow’s own. Whoever approved must manage the workforce. | Workforce |
| **Recommend who takes it** | `core.dispatch.recommend` | Rank who should take a ticket by skills, certifications, availability, load, history and familiarity with the client, with reasons. | Service desk |
| **Triage options** | `core.triage.options` | List the queues (with descriptions) and priorities a ticket can be triaged to, for an AI step. | Service desk |
| **Record sentiment** | `core.sentiment.record` | Store how a client message sounds, -2 (very negative) to 2 (very positive), with a reason: it feeds client health. | Client experience |
| **Email a reply** | `core.ticket.email_reply` | Email a public note to the ticket’s requester, threaded so their answer comes back to the ticket. | Service desk |
| **Email to ticket** | `core.ticket.from_email` | Open a ticket from a received email, or add it to the ticket it replies to. Skips auto-replies and loops. | Service desk |
| **Write to a dataset** | `dataset.upsert` | Add or update rows (by the dataset’s key), or replace an organization’s rows. |  |
| **Transform** | `transform` | Compute a value with an expression. |  |
| **Set variables** | `set_var` | Set run variables (run.vars). |  |

#### Control flow

| In the editor | Type | What it does | Needs module |
|---|---|---|---|
| **Approval** | `approval` | Pause until someone approves, rejects or (if allowed) asks for changes. |  |
| **Wait for callback** | `wait_for_callback` | Pause until another system calls a single-use URL. |  |
| **Wait** | `wait` | Pause for a while or until a time. |  |
| **If** | `if` | Branch on a condition. |  |
| **Switch** | `switch` | Choose a branch by value. |  |
| **For each** | `foreach` | Repeat steps for every item of a list. |  |
| **Parallel** | `parallel` | Run branches at the same time. |  |
| **Try** | `try` | Handle errors from a group of steps. |  |

#### Finish

| In the editor | Type | What it does | Needs module |
|---|---|---|---|
| **Return** | `return` | Finish the run with outputs. |  |
| **Fail** | `fail` | Stop the run with an error. |  |

### Step settings and outputs

What each step takes (under `with`, unless noted) and what it returns as `steps.<id>.output`.

#### General

| Type | Settings and output |
|---|---|
| `http.request` | Calls an API: `method`, `url`, `headers`, `query`, `body`, `body_type` (`json`, `form` or `text`). Output: `{status, headers, body}`. 4xx/5xx fail the step (with `status`, so retries can match) unless `allow_error_status`. Only public addresses are reachable unless the operator allows private ones; cloud metadata addresses never are. With `paginate` it follows the pages (see [Paging](#paging)). |
| `feed.read` | Reads an RSS 2.0, RSS 1.0 (RDF), Atom or JSON feed at `url` (a GET, with optional `headers`; same address rules and size limit as `http.request`). Output: `{feed, items, total, truncated, latest, not_modified, status, etag, last_modified}`. Each item has `id` (its guid, or a stable hash of its link and title), `title`, `link`, `published` and `updated` (RFC 3339, UTC), `summary`, `content`, `authors` (`{name, email, uri}`), `categories` and `enclosures` (`{url, type, length}`); `feed` has `type`, `title`, `link`, `description`, `language`, `updated` and `image`. `since` (an RFC 3339 time) keeps only items published (or updated) after it; undated items are kept. `limit` (default 100, at most 1000) caps the items, in the feed's order; `truncated` says it did. `latest` is the newest item's time, for the next run's `since`. Pass the last read's `etag` or `last_modified` and an unchanged feed returns `not_modified: true` with no items. A page that isn't a feed fails the step (`kind: feed`). See [Feeds](#feeds). |
| `graphql.request` | Sends a GraphQL query or mutation to a GraphQL API added under Integrations (step-level `api`, and optionally `connection`; then leave `url` out, see [Add a GraphQL API](integrations.md#add-a-graphql-api)) or to any `url`: `query`, optionally `variables` (an object), `operation_name` and `headers` (e.g. `Authorization: "Bearer {{ secrets.github_token }}"`). Same address rules and size limit as `http.request`. Output: `{data, errors, extensions, status, headers}`. A response with `errors` fails the step (`kind: graphql`) unless `allow_errors`. With `paginate` it follows the pages, such as relay `pageInfo`. With `subscription: { events, seconds, init }` it runs a subscription over a WebSocket (graphql-transport-ws) until it has `events` events (default 1, at most 1000) or `seconds` pass (default 30, at most 120); output `{events, count, ended, errors}` (see [Subscriptions](integrations.md#subscriptions)). |
| `integration.action` | Calls an action of an imported integration: `action: <integration>/<action>` (on the step), inputs under `with` (parameters by name, the request body as `body`; for a GraphQL API's operation, its variables), and optionally `connection: <key>`. Output: the response body. `all_pages: true` or `each_page` follows its pages (see [Paging](#paging)). See [Integrations](integrations.md). |
| `mcp.call` | Calls a tool on an [MCP server](integrations.md#add-an-mcp-server): `server: <key>` and `tool: <name>` (on the step, not expressions), the tool's arguments under `with`, and optionally `connection: <key>`. Output: `{content, structured, text}`: the result's content blocks, its structured content (or `null`), and its text blocks joined with newlines. A result marked as an error fails the step with `kind: tool` (its `content` and `text` kept); the server refusing the call (an unknown tool, bad arguments) fails with `kind: mcp` and the JSON-RPC `code`. Instead of `tool`, give `resource: <uri>` (may be an expression; no `with`) to read a resource, output `{contents, text}`, or `prompt: <name>` (on the step, with its arguments under `with`, sent as text) to get a prompt, output `{description, messages, text}`. Exactly one of the three. Same address rules and size limit as `http.request`. In a test run, mock it like any step. |
| `storage.list` … `storage.presign` | Work with objects in a [storage integration](integrations.md#add-storage-s3-or-azure-blob) (S3, S3-compatible or Azure Blob): see [Storage](#storage). |
| `sql.query` | Runs a query against a [database](integrations.md#add-a-database): `database: <key>` and optionally `connection: <key>` (on the step), `sql` (fixed text: `{{ }}` isn't allowed in it), `params` (a list of values or expressions, bound to the placeholders `$1`/`?`/`@P1` in order, never put into the SQL) and `max_rows` (1 to 10000; the database's own limit applies too). Output: `{rows, columns, row_count, truncated}`: rows as objects by column name, and `columns` with each one's `name` and `type`. Fails with `kind: database` (with the server's `code`), `read_only`, `auth`, `connection`, `egress`, `route` (through an agent, with a `code`) or `timeout`. See [Querying databases](integrations.md#querying-databases). |
| `sql.execute` | Runs a statement that changes data: the same settings as `sql.query` but `max_rows`. Output: `{rows_affected}`. A read-only database refuses it (`kind: read_only`) before connecting. |
| `redis.command` | Runs one Redis command on a [Redis or Valkey database](integrations.md#running-redis-commands): `database: <key>`, optionally `connection: <key>`, `command` (fixed, from the allowlist: `GET`, `SET`, `DEL`, `EXPIRE`, `INCR`, `HGETALL`, `LPUSH`, `SCAN`, …) and `args` (a list of values or expressions, each sent as one argument). Output: `{result}`, the reply as JSON. Fails with `kind: database` (with the error's `code`, e.g. `WRONGTYPE`), `read_only` (a write on a read-only database), `auth`, `connection`, `egress`, `route` (through an agent), `timeout` or `too_large`. |
| `nosql.find`, `nosql.get`, `nosql.insert`, `nosql.update`, `nosql.delete` | Work on a [MongoDB database](integrations.md#querying-mongodb)'s or [cloud store](integrations.md#querying-cloud-stores)'s `collection` (fixed: a MongoDB collection, a Cosmos DB container, a DynamoDB table or an Azure table): `database: <key>`, optionally `connection: <key>`, and the operation's fields under `with` (`filter`, `key`, `id`, `projection`, `sort`, `limit`, `skip` (MongoDB only), `document`, `documents`, `update`, `many`, `upsert`), whose values may be expressions. Outputs: `{documents, count, truncated}`, `{document}`, `{inserted_id}` or `{inserted_ids, count}`, `{matched, modified, upserted_id}`, `{deleted}`. Fails with `kind: database` (with the server's or store's `code`), `read_only`, `auth`, `connection`, `egress`, `route` (through an agent), `timeout`, `too_large` or `definition`. |
| `subworkflow` | Runs another published workflow (`workflow`: its key, found here or in an organization above) with inputs in `with`, and by default (`wait`) waits for its outputs. With `org_id` (the run's organization or one below it) it runs in that organization, with that organization's variables and connections, e.g. a client's own; the workflow is still found from the calling run's organization, never one an organization below made. |
| `script` | Runs the published version of the library script `script` (this organization's, or the nearest above with that key) with the parameters in `with`, checked against the script's parameter schema. A runner runs it in a sandbox. Output: what the script returns (PowerShell's pipeline output, Python's `result`, JavaScript's default export). `timeout` (default `15m`) includes waiting for a runner. A failed script fails the step with `kind: script`, its `exit_code` and the end of its `logs`. `env` sets environment variables, which can come from variables or secrets. `connections` (`NAME: <integration>` or `<integration>/<connection>`) gives the script a connection's credentials: `NAME_URL`, and `NAME_TOKEN` (OAuth 2.0 or bearer), `NAME_KEY` (API key), or `NAME_USERNAME` and `NAME_PASSWORD` (basic), plus `NAME_HEADER_<HEADER>` for each header the connection sends with every call (such as `NAME_HEADER_CLIENTID` for ConnectWise Manage). Secrets are scrubbed from the output and logs. See [Scripts and runners](runners.md). |
| `core.email` | Emails any address through the instance's own email (**Settings → Email**): `to` (an address or a list, at most 20; each gets their own copy; `contact:<id>` is a contact at the run's organization or below, and `client_approvers` the run's company's client approvers and client admins with portal access), `subject`, `text`, and optionally `html`. With `link` (an `https://` address, or a path such as `/tickets` in the client portal of the run's organization), it's Huxley's simple layout with a button: `button` (its label, default `Open`), and optionally a `greeting` (such as `Hello,`) before the text and a small `footer` after it; not with `html`. Output: `{sent, to}`. Fails with `kind: email` if mail isn't set up, or a portal link is asked for and the portal's address isn't. For Microsoft Teams, post to a channel's **Workflows** webhook address with `http.request`; for Slack, use the built-in Slack integration. |
| `core.notify` | Notifies `to`: `user:<id>`, `team:<id>`, `role:<key>` (holders at the run's organization), `account_team:<role name>` (the people in that role on the [account team](crm.md#account-teams) of the run's client, e.g. `account_team:Account Manager`), `permission:<key>` (the active people who hold that [permission](accounts.md#permission-reference) at the run's organization, granted there or inherited from above, e.g. `permission:kb:publish`) or a list, in the app and by email as each person's preferences say. Only active people are notified: disabled users are left out of every form. `fallback` (the same forms) is who to notify instead when `to` finds no one active, e.g. `role:admin` for a client without an account manager, or whose only account manager is disabled; the output's `fallback` says whether it was used. `title`, `message`, `url` (a path in the app). `kind` is `workflow.notification` (default), `ticket.assigned`, `ticket.replied` or `ticket.sla`. `exclude` lists user ids to leave out. Sent exactly once. |
| `core.announce` | Sends an announcement: client contacts see it in the portal, with a banner until they dismiss it or it expires. `title`, `body` (Markdown), `severity` (`info`, `warning` or `critical`), `link`, `email: true` to also email it, `expires_in` (such as `3d`) or `expires_at`, and who: `clients` (`all` or client organization ids), `admins_only: true` for their client admins only, and `staff` (`everyone` or `user:`/`team:`/`role:` entries). Clients are only ever those of the run's organization and below where the portal is on. Only a workflow at the top organization may announce to staff. Output: `{announcement_id, staff_recipients, client_recipients}`. |
| `core.report.send` | Emails a [report](reports.md) as a PDF: `report` (a report's key, or a record kind such as `invoice` for that kind's PDF) with `params`, or for `record_id`. Or a dashboard (`dashboard_id`) over `range`, as `format` (`pdf`, `xlsx` or `csv`; a PDF on `paper` `a4` or `letter`). Sent to `to`: `user:`, `team:` or `role:` entries, or email addresses. Output: `{sent, file_name}`. |
| `transform` | Computes a value: `output` (on the step) is any value; strings may be expressions. |
| `set_var` | Sets run variables (`vars` on the step), read later as `run.vars.<name>`. |
| `dataset.query` | Reads rows of a [dataset](datasets.md) (`dataset`: its key, here or the nearest above). Only rows of the run's organization and below are read. `filters` (column values rows must equal), `org_id`, `order_by` (a column; `-column` for descending), `limit` (default 100, at most 1000). Output: `{rows, total}`. |
| `dataset.upsert` | Writes rows to a dataset: `dataset`, `rows` (a list of objects), `org_id` (default the run's, or one below it), `replace: true` to replace all of that organization's rows, `map` (column → dot path into each item, e.g. `{ upn: userPrincipalName }`). Rows whose key exists are updated. Rows can't contain secrets. Output: `{written}`. |

#### Control flow and finishing

| Type | Settings and output |
|---|---|
| `approval` | Pauses until one of the `approvers` decides: `user:<id>`, `team:<id>`, `role:<key>` at the run's organization, or client contacts in the portal (`contact:<id>`, `client_approvers`). They're notified with a link and decide under **Home → Approvals** (contacts in the [portal](portal.md)). `title` and `message` explain what's asked. The first decision counts. With `changes: true` they may also ask for changes. Output: `{decision: approved \| rejected \| changes_requested, by: {id, name}, comment, decided_at}`. `expires` (default `7d`) fails it with `kind: timeout`; an in-app Approve or Reject on its record after that expires it there and then, and decides the record directly once the run has stopped. When what it asks about is withdrawn before anyone decides (a purchase order recalled or cancelled, a timesheet withdrawn, time off or a storefront request cancelled, a dashboard submission withdrawn), the approval is **cancelled** and the run stops. So is a storefront request's approval when the request is decided some other way (say, by another workflow), and the approval of a run cancelled from **Runs**. |
| `wait_for_callback` | Pauses until another system calls a single-use address, then continues with the request (`method`, `query`, `content_type`, `body`) as output. `send` tells the other system the address (`{{ callback.url }}`) with an integration action (`action`, `with`) or an HTTP request (`request`). `expires` (default `24h`) fails it with `kind: timeout`. Needs `auth.public_url` set on the server. |
| `wait` | Pauses for a `duration` or `until` a time. |
| `if` | Runs `then` when `condition` is true, else `else`. |
| `switch` | Runs the `cases` entry whose `when` equals `value`, else `default`. |
| `foreach` | Runs its `steps` for each of `items` (`as` names the item, default `item`; `concurrency` runs up to 50 at once). Output: the last step's output for each item. |
| `parallel` | Runs `branches` at the same time; `join: any` finishes with the first to succeed. |
| `try` | Runs `catch` if its `steps` fail (with `error` in scope), and `finally` either way. |
| `return` | Ends the run with `outputs`. |
| `fail` | Ends the run with an error (`message`). |

#### Service desk

These need the [Service desk](servicedesk.md) module.

| Type | Settings and output |
|---|---|
| `core.ticket.create` | Opens a ticket at `org_id` (default the run's organization) with `title` and optionally `description`, `type`, `impact`, `urgency`, `priority`, `queue_id`, `requester_id`, `assignee_user_id`, `assignee_team_id`, `project_id` (a project of the same organization the ticket is about) and `source` (default `workflow`). The SLA applies as usual. Output: `{ ticket }`. |
| `core.ticket.get` | Reads a ticket (`ticket_id`), with its notes if `notes` is true. Output: `{ ticket, notes }`. |
| `core.ticket.find` | Finds tickets at the run's organization and below (or `org_id`'s) by `queue_id`, `assignee` (an id, or `none`), `state` (`open`, the default, `resolved`, `closed` or `all`), `search`, `priority` (e.g. `p1,p2`) and `project_id` (tickets related to that project), most urgent first, at most `limit` (default 50). Output: `{ tickets, total }`. |
| `core.ticket.update` | Changes `title`, `description`, `impact`, `urgency`, `priority` (or `auto`), `queue_id`, `requester_id`, `assignee_user_id`, `assignee_team_id`, `project_id` (`null` clears these and `description`; `""` also clears an id), then `status`, with `resolution` where the status needs one. What's left out stays. Output: `{ ticket }`. |
| `core.ticket.note` | Adds a note (`body`) of `kind` `internal` (default), `public` or `resolution`. Notes from workflows aren't emailed to the requester. Output: `{ note }`. |
| `core.ticket.dispatch` | Assigns a ticket (`ticket_id`) by its queue's dispatch setting, or by `strategy` (`round_robin`, `load` or `skills`). An assigned ticket is left alone unless `reassign` is true. Output: `{ assigned, assignee, strategy, reason, considered }`; `reason` is `dispatched`, or why nobody was chosen: `assigned`, `no_queue`, `manual` or `nobody_available`. |
| `core.ticket.escalate` | Escalates a ticket (`ticket_id`) to the next support tier: it takes that tier's queue and team and loses its assignee, with `reason` on its activity. An escalation request waiting on it is approved. At the top tier, without tiers or once it's closed, the step fails, unless `if_possible` is true: then the ticket is left alone. Output: `{ escalated, ticket, reason }`; `reason` says why when it wasn't escalated. A step that runs again in the same run (after a restart or a retry) doesn't escalate a second time: it returns its first result. |
| `core.ticket.email_reply` | Emails a public note (`note_id`, from `ticket.note_added`) to the ticket's requester, from the mailbox the ticket's mail came to (else the nearest at its organization or above), threaded so their answer comes back to the ticket. Internal notes, notes from the requester and notes already sent are skipped. Output: `{ sent: true, to, message_id }` or `{ sent: false, reason }`. |
| `core.ticket.from_email` | Turns a received email (`email_id`, from `email.received`) into ticket work, following its mailbox's rules: skips automatic mail and loops, adds a reply to the ticket it belongs to (reopening a resolved one), or opens a ticket for the sender, with the attachments. Output: `{ outcome, detail, ticket_id, created, attachments }`. Running it again for the same email changes nothing. |
| `core.mail.fetch` | Fetches new mail from the enabled IMAP and Microsoft 365 mailboxes at the run's organization and below (or just `mailbox_id`), up to `limit` per mailbox (default 50). Each new message raises `email.received`. A mailbox that can't be reached is reported without failing the step. Output: `{ mailboxes: [...] }`. |
| `core.ticket.embed` | Embeds tickets whose embedding is missing or out of date, newest changes first, up to `limit` (default 200), with each organization's embeddings provider, so they can be searched by meaning. Does nothing without pgvector. Output: `{ available, embedded, errors }`. |
| `core.triage.options` | The queues (with descriptions) at a ticket's organization or above, and the priorities, for an AI step. Output: `{queues, queue_names, priority_keys, guide}`. |
| `core.triage.apply` | Records an AI triage answer (`queue`, `priority`, `reason`): with `ticket_id`, applied while no one has worked the ticket; with `evaluation_id` and `sample_id`, recorded in an accuracy evaluation. Output: `{mode, applied, queue_id, priority}`. |
| `core.dispatch.recommend` | Who should take a ticket, best first, by skills, certifications, availability, load, history and familiarity with the client, with reasons and cautions. Output: `{recommendations, top}`. |
| `core.ticket.insight` | Shows a ticket's AI `summary`, its `entities` (`{people, devices, applications, errors}`) and a `next_step` on the ticket. Output: the insight. |
| `core.time.suggest` | Suggests `minutes` on a ticket to `user_id` (default its assignee) unless they logged time on it; they log or dismiss it from **My Time**. Output: `{suggestion}`. |
| `core.change.decide` | Records a submitted change's decision (`decision`: approved or rejected, `by`, `comment`), raising `change.approved` or `change.rejected` (see [Changes and problems](changes.md)). Output: the change. |

#### Clients, contacts and satisfaction

| Type | Settings and output |
|---|---|
| `core.contact.find` | Finds contacts by `email` and/or `external_id` (`{ entra: "<object id>" }`) among the run's organization and below. Output: `{ contacts, total }`. Needs [Clients and contacts](crm.md). |
| `core.contact.get` | Reads `contact_id` (a contact at the run's organization or below). Output: the contact (`name`, `first_name`, `last_name`, `email`, `phone`, `mobile`, `org_id`, `companies`…). Needs [Clients and contacts](crm.md). |
| `core.contact.upsert` | Updates the contact matched by `match` (`email`, the default, or an external id's system such as `entra`) at `org_id`, or adds one: `first_name`, `last_name`, `email`, `phone`, `mobile`, `job_title`, `external_ids` (merged). Fields left out keep their values, and so do fields given as `null`, so a sync that maps a missing source field to `null` doesn't wipe it. With `clear_nulls: true`, `null` clears `email`, `phone`, `mobile` or `job_title` instead (names are never cleared). Output: `{ contact, created }`. |
| `core.company.get` | An organization's company details, sites and account team (`org_id`, default the run's). Output: `{ company, sites }`. |
| `core.company.update` | Changes `status`, `relationship`, `website`, `phone` or `notes`; the rest stays, and `null` clears `website`, `phone` or `notes`. Output: `{ company }`. |
| `core.csat.survey` | Asks a resolved ticket's requester (`ticket`) how it went, unless their company opted out or sampling leaves it out (see [Satisfaction and NPS](csat.md)). Output: `{sent, skipped, survey, emailed}`. |
| `core.nps.send` | Asks contacts who raised a ticket lately how likely they are to recommend you; optional `campaign`, `limit`. Output: `{asked, emailed, campaign}`. |
| `core.health.compute` | Scores client companies of the run's organization and below for today (see [Client health](health.md)); declining ones raise `client.health_declining`, and falling sentiment `client.sentiment_declining`. Declining is a drop of `decline_points` (default 10) from `window_days` before (default 7). Output: `{companies, declining}`. |
| `core.sentiment.record` | Stores a client message's sentiment, -2 to 2 with a reason; it feeds client health. Output: `{id, org_id, ticket_id, score}`. |

#### Sales and projects

| Type | Settings and output |
|---|---|
| `core.quote.review` | Records a quote review's decision (`review_id` from `quote.submitted_for_review`, `decision`: approved, changes_requested or rejected, `by`, `comment`). A changed quote fails it with `kind: conflict`. Raises `quote.approved`, `quote.changes_requested` or `quote.rejected` (see [Sales and quoting](sales.md)). |
| `core.storefront.decide` | Approves or rejects a storefront request waiting for client approval (`request_id`, at the run's organization or below). `approval`, an approval step's id, to apply its decision, approver and comment; or `decision` (`approved` or `rejected`) and `comment` for the workflow's own. An approver must be an active client approver or client admin at the request's company, other than whoever asked; staff can't approve for the client. Approved, it goes to sales. Output: the request. Needs the [storefront](sales.md#storefront). |
| `core.sales.log_email` | Logs an email from a sales mailbox (`email_id`) as activities on the contacts it's from or to and on open leads with those addresses, each once. Output: `{logged, unmatched}`. |
| `core.lead.create` | Captures a lead at `org_id` (the run's organization or below; default the run's): `company_name`, and optionally `first_name`, `last_name`, `email`, `phone`, `source`, `notes`, `owner_id`, `campaign_id` and `status` (`new`, the default, or `working`). Raises `sales.lead.created`. Output: the lead. Needs [Sales](sales.md). |
| `core.lead.update` | Changes `lead_id` (at the run's organization or below): the same fields as `core.lead.create`; what's left out stays as it is. A converted lead can't change. Output: the lead. |
| `core.opportunity.create` | Opens an opportunity for the client `org_id` (default the run's organization): `name`, and optionally `description`, `stage_id` (default the first open stage), `amount`, `recurring` (monthly), `currency` (default USD), `probability` (overrides the stage's), `close_date` (`YYYY-MM-DD`), `forecast` (`pipeline`, `best_case`, `commit`, `omitted`), `owner_id`, `contact_id`, `source` and `campaign_id`. Raises `sales.opportunity.created`. Output: the opportunity. |
| `core.opportunity.update` | Changes `opportunity_id`'s details (the fields of `core.opportunity.create` but the stage); what's left out stays as it is. Raises `sales.opportunity.updated`. Output: the opportunity. |
| `core.opportunity.move` | Moves `opportunity_id` to `stage_id`, or the stage named `stage`. A won or lost stage closes it, optionally with `reason_id` and `reason_note`. Raises `sales.opportunity.stage_changed` (and `sales.opportunity.won` or `lost`). Output: the opportunity. |
| `core.sales.activity.create` | Adds a `kind` (`task`, `call`, `meeting`, `note`) of activity with a `subject` on `lead_id`, `opportunity_id`, `quote_id` or `contact_id` (at the run's organization or below), optionally with `body`, `owner_id`, `due_at`, `starts_at`, `ends_at` (RFC 3339 times), `duration_minutes`, `outcome`, `location` and `done`. A meeting over one of its owner's ticket appointments is refused. Raises `sales.activity.created`. Output: the activity. |
| `core.quote.get` | Reads `quote_id` (at the run's organization or below). Output: the quote, with its status, lines and totals. |
| `core.quote.create_draft` | Drafts a quote with a `title` for the client `org_id` (default the opportunity's, else the run's organization): optionally `opportunity_id`, `currency`, `valid_until` (`YYYY-MM-DD`), `contact_id`, `owner_id`, `intro`, `terms` and `lines` (each with a `product_id` or a `name`, and `quantity`, `unit_price`, `billing` (`one_time`, `monthly`, `quarterly`, `annual`), `description`, `discount_pct`, `optional`…). People review and send it. Raises `sales.quote.created`. Output: the quote. |
| `core.sales.follow_ups` | What to follow up today, in the run's organization and below: sent quotes expiring in exactly `quotes_expiring_days` days (default 7), open tasks that fell due in the last day (`overdue_tasks`, default true) and open opportunities whose close date was yesterday (`past_close`, default true), so a daily run brings each up once. Output: `{ follow_ups, total }`, each with a `kind` (`quote_expiring`, `task_overdue`, `past_close`), `id`, `title`, `on`, `link` and the owner as a `recipient`. |
| `core.storefront.draft_quote` | Drafts the quote for storefront request `request_id` (at the run's organization or below) once it's reached sales: its lines (products at their catalog price, the rest at the estimate) and anything not listed, for the request's opportunity and requester. Output: the quote. Needs [Storefront](sales.md#storefront). |
| `core.marketing.add_to_campaign` | Adds contacts to a campaign in the run's organization or below: `campaign_id`, and `contact_ids` (one id or a list) or `list_id` (everyone on the list now), or both. Contacts must be in the campaign's organizations. With `status` (and `note`) it's set on them too, e.g. `registered`. Output: `{added, already, changed}`. |
| `core.marketing.set_member_status` | Sets members' `status` on a campaign: `campaign_id`, `contact_ids` (one id or a list), `status` (`targeted`, `sent`, `responded`, `registered`, `attended`, `no_show`, `converted`, `unsubscribed` or `bounced`) and an optional `note`. Contacts who aren't members are skipped. Output: `{changed}`. |
| `core.marketing.add_to_list` / `core.marketing.remove_from_list` | Puts contacts on, or takes them off, a static list at the run's organization or below: `list_id`, `contact_ids` (one id or a list, in the list's organizations). A dynamic list's contacts come from its filter, so it's refused. Output: `{added}` or `{removed}`. |
| `core.campaign.create` | Adds a campaign at the provider `org_id` (the run's organization or below; default the run's, which must then be a provider): `name`, and optionally `kind`, `status`, `starts_on`, `ends_on`, `owner_id`, `description`, `budget`, `expected_revenue`, `currency`. Output: the campaign. |
| `core.campaign.update_status` | Sets `campaign_id`'s `status` (`planned`, `active`, `completed`, `cancelled`); raises `marketing.campaign.status_changed` when it changes. Output: the campaign. |
| `core.marketing.schedule_email` | Schedules a draft (`email_id`), or a new email for `campaign_id` with `subject`, `body` (Markdown) and optionally `statuses` (the member statuses that get it). `{{ }}` in a step is a workflow expression, so for merge fields such as `{{contact.firstName}}` write the draft in Marketing and give its `email_id`. Sent at `at` (RFC 3339; default now, at most a year ahead). Consent, unsubscribes and suppressions apply as for any campaign email. Output: the email. |
| `core.marketing.email_recipients` | The contacts a campaign email (`email_id`) was sent to; with `opened` or `clicked` (true or false), only those who did or didn't; `sent_only: false` includes those skipped. Output: `{total, contact_ids}`. |
| `core.marketing.opt_out` | Opts `contact_ids` (one id or a list, at most 1,000, at the run's organization or below) out of marketing, with an optional `note`, recorded with the source `workflow`. There's no step that opts anyone in: consent comes from the person or from staff. Output: `{opted_out, already}`. |
| `core.marketing.process_bounce` | Reads a message the [bounce reports mailbox](marketing.md#bounces) received (`email_id`, from `email.received`; at the run's organization or below) as a delivery status report. A permanent failure for an address a campaign email went to in the last 30 days suppresses the address and marks those members bounced, raising `marketing.email.bounced`; anything else changes nothing, so a forged report can't suppress others. Each message is read once. Mail from another mailbox fails with `kind: input`. Output: `{outcome, bounced}`, `outcome` being `bounced`, `delayed`, `unmatched` or `not_a_report`. The built-in **Marketing bounces** pack runs it. |
| `core.sales_order.from_quote` | Makes the [sales order](sales.md#deliver-an-order) of an accepted quote (`quote_id`, at the run's organization or below) with the lines agreed to, or returns the one it has. A quote that isn't accepted fails with `kind: conflict`. Raises `sales_order.created`. Output: the order. The built-in **Sales fulfilment** pack runs it on `sales.quote.accepted`. |
| `core.sign.send` | Sends a document for signature. **From a template** (`template_id`): `roles` maps each of its role keys to `{ "user_id" }`, `{ "contact_id" }` or `{ "name", "email" }`, and `org_id` is who it's for (the run's organization or one below it; default the run's); the template must be the run organization's, one above it or one below it. **From a record** (`source`): `{ "quote": <id> }` (a sent quote), `{ "agreement": <id> }` or `{ "policy": <id> }` (its published version), at the run's organization or below, sent as its PDF with a signature page; `recipients` lists who signs, in order, as `{ "user_id" }`, `{ "contact_id" }` or `{ "name", "email" }`, each with an optional `step` (default 1) and `"cc": true` for a copy only (a quote's contact signs when no one's listed). Signing a quote accepts it; signing a policy records the signers' attestations. Optionally `title`, `message`, `require_code`, `expires_in_days`, and `send: false` to leave a draft. Output: the envelope. `envelope.completed` and the other `envelope.*` events follow (see [Document signing](signing.md)). |
| `core.sign.void` | Voids an envelope out for signature (`envelope_id`, `reason`). Output: the envelope. |
| `core.sign.get` | An envelope (`envelope_id`) in the run's organization or below: its `status`, recipients and their statuses. Output: the envelope. |
| `core.sign.remind` | Emails the current step's signers of an envelope (`envelope_id`, at the run's organization or below), or only `recipient_id`, their link again; each is reminded at most once an hour. Output: `{reminded}`. |
| `core.secret_link.create` | Makes a [secret link](secret-links.md) for `text` or a `file` (or both) at the run's organization (or `org_id` below it). `file` is a `storage.get` step's output as it is, or `{base64, name, content_type}`; its name defaults to the last part of its `key`, and files must be allowed in Settings → Secret Links. Optional: `label`, `views`, `expires_in` (e.g. `24h`), `passphrase`, `contact_id` (only that contact, signed in to the portal), `retrieval_step`, `ticket_id`; defaults and limits from Settings → Secret Links. The step encrypts the secret with a new key that's only in the URL. Its input and output are kept encrypted with the run and shown as `«redacted»`, as are steps that use them (and a workflow's outputs can't include it). Output: `{id, url, expires_at, views}`. Needs the portal's address. |
| `core.secret_request.create` | Makes a [secret request](secret-links.md#request-a-secret) at the run's organization (or `org_id` below it): `message` (shown to them), `label` (staff only), `contact_id` (only that contact, signed in to the portal, may answer), `ticket_id`, `allow_file` and `expires_in` (a duration). Output: `{id, url, expires_at}`; the URL is sealed in the run's history like a secret link's. What they send never reaches the workflow, and no step saves it to the vault. |
| `core.scope.context` | Gathers what drafting a scope reads (`scope_id`): the opportunity, its discovery numbered [1], [2]…, the client's environment and agreements, and past approved scopes. Output: `{text, sections, sources}`. |
| `core.scope.write` | Keeps a drafted Scope of Work (`scope_id`, `sections: [{key, body, sources}]`, `questions: [{section, question}]`), leaving sections people edited alone; or, with `error`, records that drafting failed. Output: `{written}`. |
| `core.scope.estimate_context` | Gathers what estimating a scope reads (`scope_id`): its Scope of Work, the client's environment, project templates, past hours, and numbered labour roles and catalog products. Output: `{text, roles, products}`. |
| `core.scope.write_estimate` | Keeps a drafted estimate (`scope_id`, `tasks`, `items`, `risk`), keeping rows people edited; or, with `error`, records that estimating failed. Output: the estimate. |
| `core.project.scope.decide` | Records a project scope change's decision (`scope_change_id`, `decision`, `by`, `comment`). An approved change's hours are added to the budget (see [Projects](projects.md)). Output: the scope change. |
| `core.project.status` | What happened on one project (`project_id`) or every active one over the last `days` (default 7): health, budget burn, tasks, milestones, scope changes and a `manager_recipient` for `core.notify`. Output: `{ projects: [...] }`. |
| `core.project.report` | Saves a status report on a project: `project_id`, `body` (Markdown), `client_visible` (default false), `period_start`, `period_end`, `author`. Raises `project.status_report`. Output: the report. |
| `core.project.create` | Makes a [project](projects.md) for a client company (`org_id`, the run's organization or below; default the run's): `name`, `start_on` (YYYY-MM-DD), and optionally `description`, `manager_user_id`, `end_on`, `budget_hours`, `billing_method`, `template_id` (its phases, milestones and task tickets), `assignees` (a template task's key → a user id), `thresholds` and `agreement_id`. Raises `project.created`. Output: the project. |
| `core.project.get` | A project (`project_id`) at the run's organization or below, with its budget burn, health, progress, phases, milestones and tasks. |
| `core.project.update` | Changes a project (`project_id`); what's left out stays: `name`, `description`, `manager_user_id`, `status`, `end_on`, `budget_hours`, `billing_method`, `thresholds`, `portal_visible`, `agreement_id`, `fee_amount`, `cost_budget` and `qc_required`. Output: the project. |
| `core.project.milestone` | Marks a milestone (`milestone_id`, or by its `milestone` name) on `project_id` reached, or not with `reached: false`. Reaching one raises `project.milestone_reached`. Output: the project. |

#### Billing and expenses

| Type | Settings and output |
|---|---|
| `core.invoice.review` | Records an invoice review's decision (`review_id`, `decision`: approved, changes_requested or rejected, `by`, `comment`). Approving it approves the invoice (see [Invoicing](billing.md)). |
| `core.invoice.sync_result` | Records how syncing an invoice (`invoice_id`) to the accounting system went: `ok`, and its `remote_id`, `remote_number` and `remote_url` there (the invoice is then sent), or `error` (it joins the sync error queue). |
| `core.invoice.unpaid` | The invoices synced to an accounting system (`target`, such as `quickbooks` or `xero`) not known to be paid, least recently checked first, at most `limit`. |
| `core.invoice.status` | Records what the accounting system (`target`) says about invoices: `statuses`, a list of `{ remote_id, amount_due, amount_paid, status, pay_url }`. Paid invoices raise `invoice.paid`, and clients' balances and credit holds are worked out again. |
| `core.billing.run` | Drafts invoices for what's billable at the provider `org_id` (the run's organization or below; default the run's) between `from` and `to` (`YYYY-MM-DD`; default the start of this month to today), one per client and currency; only `client_ids`' when given. Raises `invoice.created` for each and `billing_run.completed`. Output: the run, with how many `invoices` it made. Needs [Invoicing](billing.md). |
| `core.invoice.submit_for_review` | Submits draft invoice `invoice_id` (at the run's organization or below) for review: raises `invoice.submitted_for_review` for the review workflow. Output: its review status. |
| `core.invoice.request_sync` | Syncs approved invoice `invoice_id` (at the run's organization or below) to the accounting system: raises `invoice.sync_requested`, or fails saying what to map. Use it to sync on a condition rather than on every approval. Output: its sync status. |
| `core.expense.read_receipt` | Has AI read the receipt on an expense (`expense_id`; optional `integration`, `connection` and `model`, as for AI steps): amount, tax, date and vendor, for the person to confirm. It never changes the expense by itself (see [Expenses](expenses.md)). |
| `core.expense.report_decide` | Records an expense report's decision (`report_id`, `decision`: approved, changes_requested or rejected, `by`, `comment`). Approved reports' expenses are locked. |
| `core.expense.sync_result` | Records how sending an expense report (`report_id`) to accounting went: `ok`, and the bill's `remote_id`, `remote_number` and `remote_url`, or `error`. |
| `core.expense.request_sync` | Sends approved expense report `report_id` (at the run's organization or below) to accounting as a bill to the person: raises `expense_report.sync_requested`, or fails saying what to map. Output: its accounting status. Needs [Expenses](expenses.md). |
| `core.expense.import_card_transactions` | Imports card transactions for the MSP `org_id` (default the run's organization): `rows` (at most 5,000), each with `posted_on` (`YYYY-MM-DD`), `description`, `amount`, and optionally `merchant`, `currency`, `card_last4`, `external_id` (the bank's ID; rows imported before are skipped) and `user_id`. Each is matched to an expense where it clearly fits. Output: `{imported, skipped, matched}`. |
| `core.team.leads` | The active leads of `user_id`'s teams (not them). Output: `{leads, recipients, total}`, the recipients as `user:<id>` for `core.notify` or an approval; empty when they have none. |
| `core.purchase_order.decide` | Approves a submitted purchase order (`purchase_order_id`, at the run's organization or below) or sends it back to draft. Give `approval`, the id of an approval step earlier in the run, to apply its decision, approver and comment; or `decision` (`approved` or `rejected`) and `comment` for the workflow's own. An approver must hold `procurement:approve` at the order's organization and, where self-approval is off, not have submitted it. Output: the order. Needs [Inventory](purchasing.md#approval-workflow). |
| `core.purchase_order.reorder` | Drafts a purchase order per vendor for low stock at `org_id`'s locations (default the run's organization), as **Reorder Low Stock** does. Output: `{ orders, noVendor }`. Needs [Inventory](purchasing.md#reordering). |
| `core.vendor.find` | [Vendors](vendors.md) the run's organization can see (at a provider, its directory; at a client, those it uses), by exact `name` (ignoring case) or `q` (name contains), optionally only those `client_id` uses, and with `include_inactive`. Needs Inventory or Compliance on. Output: `{vendor, vendors}` (`vendor`: the first, or null). |
| `core.vendor.upsert` | The run's provider organization's vendor by `name` (ignoring case) gets what's given of `account_number`, `email`, `phone`, `website`, `address`, `currency`, `payment_terms`, `notes` and `active`, or is added. A client run can't: the directory is the provider's. With `client_id` (a client below the run's organization), marks it as using the vendor. Output: `{vendor, created}`. |
| `core.dashboard.decide` | Publishes a pending dashboard submission (`submission_id`) to the audience asked for, or sends it back. `approval` or `decision` and `comment`, as for `core.purchase_order.decide`. An approver must hold `dashboard:manage` there and not be its author. Output: the submission. See [Analytics](analytics.md). |

#### Compliance and advisory

| Type | Settings and output |
|---|---|
| `core.grc.record_test` | Keeps what a control test (`test_id`) found as evidence: `passed`, `summary`, `data`. A pass counts for the test's validity period; a failure raises `control.failed` (see [Compliance](compliance.md)). |
| `core.grc.expiring_evidence` | Compliance evidence expiring within `days`, once per piece, with each program owner to tell. |
| `core.grc.risk_reviews` | Risks whose review is due within `days`, and client risk acceptances expiring or lapsed, once each, with each risk owner to tell. |
| `core.grc.policy_reviews` | Published policies whose review is due within `days`, once each, with how many people haven't read them and each owner to tell. |
| `core.grc.vendor_reviews` | Vendors whose review is due, and vendor documents (SOC 2 reports, insurance certificates) expiring within `days`, once each, with each owner to tell. |
| `core.grc.access_map_sync` | Runs the access map's Import From Huxley (ADR-160) for `org_id` (the run's organization or one below it), or, left out, for every organization at or below the run's whose map has been started and has Compliance on. Output: `organizations` (each with `orgId`, `orgName`, `nodesAdded`, `nodesUpdated`, `nodesDisabled`, `nodesEnabled`, `edgesAdded`, `edgesRemoved`) and `synced`, how many were refreshed. |
| `core.grc.request_evidence` | Asks the client of `program_id` (at the run's organization or below) for evidence of `control_id`: `title`, and optionally `instructions`, `due_on` (`YYYY-MM-DD`) and `contact_id` (a contact of the program's company; left out, any client approver or admin answers). Raises `evidence.requested`. Output: the request. |
| `core.grc.request_signoff` | Asks the client of `program_id` to sign off its control matrix in the portal. Raises `grc.signoff_requested`. Output: the sign-off status. |
| `core.grc.request_risk_acceptance` | Asks `contact_id` (a contact of the risk's company) to accept `risk_id`: the `statement` they read, and `expires_on` (`YYYY-MM-DD`, in the future). One request per risk waits at a time. Raises `risk_acceptance.requested`. Output: the acceptance. |
| `core.grc.request_attestation` | Asks people to read the published version of `policy_id` and confirm it: `contact_ids`, `all_portal_contacts` (true), `user_ids` and `team_ids` (at least one). People already asked stay as they are. Raises `policy.attestation_requested`. Output: `{ asked }`, how many were newly asked. |
| `core.advisory.record_check` | Keeps what an automatic check found about a client's (`org_id`) alignment with a standard (`standard`): `aligned`, `summary`, `data`. A drift to misaligned raises `standard.misaligned` (see [Advisory](advisory.md)). |
| `core.advisory.reviews_due` | Creates the next QBR, EBR or security review for clients whose tier's cadence says one is due, and finds overdue action items. |
| `core.advisory.review.update` | Changes a business review (`review_id`, at the run's organization or below); what's left out stays: `title`, `period_start`, `period_end`, `owner_id`, `due_on`, `meeting_at`, `location`, `summary`, `talking_points`, `notes` and `shared`. Once delivered, only its notes and sharing change. Output: the review. |
| `core.advisory.recommendation.convert` | Turns an approved recommendation (`recommendation_id`) `into` a `ticket`, a `project` (from `template_id`, starting `start_on`) or an `opportunity`, with that module on at the client, and links it. Output: `{into, id, link}`. |

#### Assets and the Huxley Agent

| Type | Settings and output |
|---|---|
| `core.asset.sync` | Runs dataset → asset mapping rules: `mapping_id` for one rule, or `dataset` (a key) for every rule on it that's on. Rows become assets, matched and kept up to date. Put it after the step that fills the dataset. Output: `{ rows, created, updated, unchanged, skipped, problems }`. Needs [Assets](assets.md). |
| `core.asset.set_warranty` | Records a warranty a lookup found for an asset: `asset_id`, `source` (e.g. `dell`), `ends_on` (`YYYY-MM-DD`), and optionally `starts_on`, `kind` (`manufacturer`, `extended`, `support`, `other`), `provider`, `reference`, `notes`. The same lookup and reference updates the warranty rather than adding another. |
| `core.agent.list_devices` | [Huxley Agent](agents.md) devices in the run's organization and below, optionally by `status` (`active`, `pending`, `quarantined`, `revoked`) and `os` (`windows`, `macos`, `linux`), or only those not seen for `offline_minutes`. |
| `core.agent.run_script` | Runs an approved library `script` on agent `devices` (a list of ids, up to 25, of one client) with `parameters`, and by default (`wait`) waits for each to finish. `secrets` maps each of the script's secrets to a vault item's id; only the ids pass through the workflow ([details](agents.md#give-a-script-secrets-from-the-vault)). `timeout_secs`; `expires_in_minutes` is how long an offline device may still start it. Each device checks the approvals and its policy itself. |
| `core.agent.get_task` | An agent task (`task_id`): its status, exit code and output. |
| `core.agent.get_inventory` | The hardware, OS, disks, network and software a device (`device_id`) last reported. |
| `core.agent.revoke_device` | Revokes a device (`device_id`, at the run's organization or below), with an optional `reason`: its certificate stops working, and it must enrol again. Output: the device. |
| `core.agent.quarantine_device` | Quarantines a pending or active device (`device_id`), with an optional `reason`: it stops working until staff approve it again. No step approves devices. Output: the device. |
| `core.agent.get_evidence` | For compliance control tests and audits: the agent signing root, signed policy rules, the organization's (`org_id`) controls, approvers and devices, and what ran with who approved it over `days` (1 to 366, default 30). |
| `core.agent.sync_inventory` | Merges a device's (`device_id`, at the run's organization or below) latest inventory into the CMDB, as asset sync does: matched to an asset of the device's organization by the device's id, then serial number, then hostname. `create_missing` (default `true`) makes a Server or Workstation asset for a device that matches none; `conflict` is `manual_wins` (default: values someone set by hand are kept) or `source_wins`. Output: `{ deviceId, assetId, outcome, problem, synced }`, `outcome` being `created`, `updated`, `unchanged`, `not_found`, `skipped` or `no_inventory`. The built-in **Agent inventory** pack runs it on `agent.inventory_changed`. Needs [Assets](assets.md). |
| `core.story.move` | Moves a [Development](development.md) story (`story_id`, at the run's organization or below) to `state_id`, or to the first state of `category` (`unstarted`, `started` or `done`), at the bottom of its column. Raises `story.state_changed` when it moves. Output: the story. The built-in **Development Git** pack uses it to finish a story when its pull request merges. |
| `core.story.update` | Changes a Development story (`story_id`); what's left out stays: `title`, `description`, `story_type` (`feature`, `bug`, `chore`), `owner_ids` and `label_ids` (lists, replacing them), `estimate`, `deadline` (`YYYY-MM-DD`), `epic_id`, `iteration_id`, `billable`, `archived`. An empty string clears `estimate`, `deadline`, `epic_id` or `iteration_id`. Output: the story. |
| `core.story.create` | Makes a Development story at the run's organization (or `org_id` below it): `title`, and optionally `description`, `story_type`, `state_id`, `epic_id`, `iteration_id`, `owner_ids`, `label_ids`, `estimate`, `deadline` and `billable`. Output: the story. |
| `core.story.get` | A story by `story_id` or `number` (`42` or `DEV-42`), at the run's organization or below. |
| `core.story.find` | Stories at the run's organization or below by `search`, `org_id`, `state_id`, `epic_id`, `iteration_id`, `owner_id`, `label_id`, `story_type` and `archived`; at most `limit` (default 100, at most 500). Output: `{stories}`. |
| `core.story.comment` | Comments `body` (Markdown) on a story (`story_id`), optionally replying to `parent_id` and telling `mentions` (user ids). Output: the comment. |

#### Workforce and knowledge

| Type | Settings and output |
|---|---|
| `core.asset.expiring_warranties` | Warranties of assets in use (not retired or disposed) at the run's organization and below that end within `days` (default 60, 0 to 365), each announced once as `asset.warranty_expiring` at the asset's organization; a new end date re-arms it. Output: `{ warranties: [...] }`, each with `assetId`, `orgId`, `orgName`, `name`, `kind`, `provider`, `reference`, `endsOn`, `daysLeft` and `link`. Needs [Assets](assets.md). |
| `core.workforce.expiring_certifications` | Certifications people hold that expire within `days` (default 30, 0 to 365), each announced once as `certification.expiring`; renewing one re-arms it. Output: `{ certifications: [...] }`, each with `user_id`, `person`, `vendor`, `certification`, `expires_on`, `days_left`, and `recipient` and `lead_recipients` to pass to `core.notify`. Needs [Workforce](workforce.md). |
| `core.contract.renew` | Renews `agreement_id` (an active agreement at the run's organization or below whose term has ended): its next term starts the day after the last one ended and is as long, or ends on `ends_on` (`YYYY-MM-DD`). Raises `contract.renewed`. A term still running can't be renewed early; move its end date with `core.contract.update`. Output: the agreement. Needs [Agreements](agreements.md). |
| `core.contract.update` | Changes `agreement_id` (at the run's organization or below): `status` (`draft`, `active`, `cancelled`), `ends_on` (`YYYY-MM-DD`; re-arms the renewal notice), `auto_renew`, `renewal_notice_days` (0 to 365) and `notes`. What's left out stays as it is. Output: the agreement. Needs [Agreements](agreements.md). |
| `core.contract.get` | Reads `agreement_id` (at the run's organization or below). Output: the agreement, with its status, term, allowances (`monthlyMinutes`, `blockMinutes`) and lines. Needs [Agreements](agreements.md). |
| `core.contract.usage` | The time that fell under `agreement_id` between `from` and `to` (`YYYY-MM-DD`; default the start of this month to today), optionally only on approved timesheets (`approved_only`). Output: `{entries, coveredMinutes, billableMinutes, amount, currency, from, to}`, to compare with its allowances, for example on a schedule for block-hour alerts. |
| `core.timesheet.check` | Finds whom to remind about timesheets. `check` is `unsubmitted` (the last period that ended at least `days_late` days ago, default 1, still open or rejected), `under_logged` (a `date`, default yesterday, logged under the schedule) or `missing_notes`. Output: `{ check, people: [...] }`, each with `recipient` and `lead_recipients` to pass to `core.notify`. Needs [Workforce](workforce.md). |
| `core.timesheet.decide` | Approves or rejects a submitted timesheet (`timesheet_id`). `approval` or `decision` and `comment`, as for `core.purchase_order.decide`. An approver must review the person's timesheets (a lead of theirs with `timesheet:approve`, or `workforce:manage` when nobody leads them). Output: the timesheet. Needs [Workforce](workforce.md). |
| `core.time_off.decide` | Approves or declines requested time off (`time_off_id`). `approval`, or `decision` (`approved` or `declined`) and `comment`. An approver must hold `workforce:manage` and not be the person. Output: the time off. Needs [Workforce](workforce.md). |
| `core.calendar.sync` | Reads people's busy time from Microsoft 365 and iCalendar feeds, a day back to 60 days ahead (`user_id` for one person). Raises `calendar.conflict` for each new clash with an upcoming appointment. Output: `{ people, blocks, failed, conflicts }`. |
| `core.calendar.write` | Puts an appointment (`appointment_id`) or a sales meeting (`activity_id`; give one of them) in its person's Microsoft 365 calendar when writing back is on: created, moved, or removed with it. Output: `{ written, action, event_id }` or `{ written: false, reason }`. |
| `core.workforce.insights` | Skill gaps: coverage of each queue's and ticket type's requirements, recent work done without them, and certifications expiring within `days` (default 60). Output: `{coverage, unqualified, expiring, summary}`. |
| `core.kb.draft` | Drafts a knowledge article (`title`, Markdown `body`) tagged `ai-draft`, submits it for review unless `submit` is false, and links it to `ticket_id`. With `template` (a knowledge template's key), it takes the template's category, visibility and tags. Output: `{article_id, status}`. Needs [Knowledge base](knowledge.md). |
| `core.kb.template` | Reads the knowledge template with key `template`, at the run's organization (or `org_id`) or the nearest above. Output: `{found, key, name, description, title, body, visibility, tags}`; `found` is false when there's none. |
| `core.kb.embed` | Embeds published articles whose embedding is missing or out of date, up to `limit` (default 200), so they can be searched by meaning and suggested on tickets. Output: `{ available, embedded, errors }`. |

#### AI

| Type | Settings and output |
|---|---|
| `ai.prompt` | Asks an [AI provider](ai.md): `prompt`, optional `system` (instructions). Output: `{text, model, integration}`. |
| `ai.classify` | Has AI pick one of `labels` for some `text`. Output: `{label, model, integration}`. |
| `ai.extract` | Has AI pull data out of `text`, shaped as a JSON `schema` describes. |

Every AI step takes optional `integration` (an AI provider's key), `connection` and `model`; without them it uses the `ai_model` variable. AI steps refuse input carrying secrets, and their failures have `kind: ai`. See [AI providers and steps](ai.md) for every setting and for acting on AI output safely.

### Settings every step has

| Setting | In the editor | What it does |
|---|---|---|
| `id` | **Step id** | Unique across the workflow and its handlers. Others read the result as `steps.<id>.output`. |
| `name` | **Display name** | Shown on the canvas and run page instead of the id. |
| `if` | **Only if** | Skip the step unless this is true. |
| `timeout` | **Timeout** | How long one attempt may take, such as `30s` or `5m`. |
| `retry` | **Retry** | `max_attempts`, `backoff` (`fixed`, `exponential` or `jitter`), `delay`, `max_delay`, and `on`: what to retry, such as `429`, `4xx`, `5xx`, `timeout` or `network`. |
| `continue_on_error` | **Continue if it fails** | Carry on with the next step even if this one fails. |
| `trust_ai` | **Act on AI output without approval** | Act on AI output without an approval; see [AI providers and steps](ai.md). |

### Completion handlers

| Block | Shown as | Runs | In scope |
|---|---|---|---|
| `spec.on_error` | If the run fails | When a step failed and nothing caught it. The run still fails. | `error` |
| `spec.on_success` | If the run succeeds | After the steps succeed and the outputs are set. If a step here fails, the run fails, and `on_error` doesn't run. | `outputs` |
| `spec.on_cancel` | If the run is cancelled | When someone cancels a run that has started. Its steps in flight are cancelled first. The run ends cancelled whatever these steps do. Cancelling again stops them. | |
| `spec.finally` | Always | Last, after whichever of the above ran (or none). If a step here fails, a run that would have succeeded fails; a failed or cancelled run stays as it was. | `outcome`, `outputs`, `error` |

`outcome` is `succeeded`, `failed` or `cancelled`. In `finally`, `outputs` is null unless the run succeeded and `error` is null unless something failed, so test them first: `{{ error.message if error }}`. `return` isn't allowed in `on_success`, `on_cancel` or `finally`; in `on_error` it ends the block. A cancelled run that hasn't started, or one already running `finally`, ends at once. A run that goes over its `settings.timeout` fails without running any handler.

### Paging

APIs return long lists a page at a time. Three steps can follow the pages for you: `http.request` and `graphql.request` with `paginate`, and `integration.action` with the pagination set on its integration (see [Integrations](integrations.md)).

`paginate` takes a `style`: `next_url`, `link_header`, `cursor` (in a query parameter, or a POST body with `body_field`), `page`, `offset` or `relay` (GraphQL `pageInfo`). Any style also takes `items`, `has_more`, `stop_when` and `headers`. For GraphQL, paths start at the response body, so they begin with `data.`. A next-page address must stay on the first request's server.

**Every page at once.** The step's output is `{ items, pages, truncated }`. `max_pages` defaults to 20, at most 100; `truncated` says it stopped there. For an action, set `all_pages: true`.

```yaml
- id: tickets                      # ConnectWise PSA, page by page
  type: http.request
  with:
    url: "https://{{ vars.cw_site }}/v4_6_release/apis/3.0/service/tickets"
    headers: { Authorization: "Basic {{ secrets.cw_key }}", clientId: "{{ vars.cw_client_id }}" }
  paginate: { style: page, param: page, page_size: 1000, size_param: pageSize }
- id: issues
  type: graphql.request
  with:
    url: https://api.example.com/graphql
    query: "query($after: String) { viewer { issues(first: 100, after: $after) { nodes { title } pageInfo { endCursor hasNextPage } } } }"
  paginate: { style: relay, page_info: data.viewer.issues.pageInfo, items: data.viewer.issues.nodes }
```

**One page at a time.** Add `each_page` (in the editor, the **Each page** block): its steps run once per page, with `page.items` (this page's list), `page.number` (from 1) and `page.count` in scope. Only the current page is kept, so a sync can read far more than fits in one output. `max_pages` defaults to 1000, at most 10,000, and the run's `timeout` still applies. The step's output is `{ pages, items_seen, truncated }`. Steps inside `each_page` can't be read after it: use `set_var`, or write each page somewhere, such as with `dataset.upsert`.

```yaml
- id: computers                    # ImmyBot, with offset pagination set on listComputers
  type: integration.action
  action: immybot/listComputers
  each_page:
    - id: save
      type: dataset.upsert
      with:
        dataset: immybot-computers
        rows: "{{ page.items }}"
        replace: "{{ page.number == 1 }}"
```

Each page's fetch is a step attempt of its own (`computers#page[0]`, `[1]`, … on the run page), retried by the step's `retry` and paced by the integration's rate limit. If a worker restarts, the run carries on from the last page it recorded; resuming a failed run fetches the page that failed again, not the ones before it.

### Feeds

`feed.read` gets a feed's items, whatever its format: RSS 2.0, RSS 1.0 (RDF), Atom or JSON Feed. To start a run for each new item, use a **Poll** trigger with `feed` in place of `action`. It needs no other steps:

```yaml
triggers:
  - type: poll
    feed: https://vendor.example.com/advisories.xml
    interval: 30m
steps:
  - id: tell
    type: core.notify
    with:
      to: role:admin
      title: "{{ trigger.item.title }}"
      message: "{{ trigger.item.summary }} {{ trigger.item.link }}"
```

- **Each run** has the item in `trigger.item` (the same fields as `feed.read`'s items), the feed's details in `trigger.feed`, and `trigger.change`.
- **New items** are told apart by their `id`. `feed.read` makes that stable even when a feed has no ids, so undated items work too. `item_id` picks another field, and `on: new_or_changed` also starts runs for items whose content changed.
- **The first check** only records what's there, as for any poll; so does the first after the trigger changes.
- **Unchanged feeds** aren't downloaded again: the feed's `etag` and `last_modified` are kept between checks and sent back, and a `304 Not Modified` ends the check.
- **Headers:** `headers` are sent with each request. Their values are expressions over `vars`, `secrets` and `org`, so a token stays in a [secret variable](#variables-and-secrets) rather than in the document: `headers: { Authorization: "Bearer {{ secrets.feed_token }}" }`. A header that looks like a credential (`Authorization`, `Cookie`, or a name with `token`, `key`, `secret`, `password` or `auth`) must be an expression. Secret values are masked in the trigger's error and in each run's `trigger`.
- **Limits:** a check reads up to 500 items. The feed is fetched with the same address rules and size limit as `http.request`.
- **What's remembered:** an item that's dropped out of the feed (or the action's list) is forgotten after 30 days, and a trigger remembers at most 5,000 items, forgetting the longest unseen first. An item still in the latest check is never forgotten, so it doesn't start a second run. One that comes back after it's forgotten counts as new. Both limits are server settings, `HUXLEY_ENGINE__POLLS__FORGET_AFTER_DAYS` and `HUXLEY_ENGINE__POLLS__KEEP_ITEMS` (see [Configuration](configuration.md#workflows)).

To read a feed in a step instead (for example to send a digest), run the workflow on a **Schedule** and keep what the last run saw in a [dataset](datasets.md) (here `feed-state`, keyed by `feed`, with text columns `latest` and `etag`):

```yaml
triggers:
  - type: schedule
    interval: 30m
steps:
  - id: news
    type: feed.read
    with:
      url: https://vendor.example.com/advisories.xml
      since: "{{ (lookup('feed-state', feed='vendor') or {}).latest }}"
      etag: "{{ (lookup('feed-state', feed='vendor') or {}).etag }}"
  - id: each
    type: foreach
    items: "{{ steps.news.output.items }}"
    steps:
      - id: tell
        type: core.notify
        with:
          to: role:admin
          title: "{{ item.title }}"
          message: "{{ item.summary }} {{ item.link }}"
  - id: remember
    type: dataset.upsert
    if: "{{ not steps.news.output.not_modified }}"
    with:
      dataset: feed-state
      rows:
        - feed: vendor
          latest: "{{ steps.news.output.latest }}"
          etag: "{{ steps.news.output.etag }}"
```

The first run, with nothing stored, takes every item (up to `limit`). For a feed whose items have no dates, keep the ids you've seen instead: write each item to a dataset keyed by `id`, and skip those `lookup()` already finds.

Feed text you already have, such as an `http.request` body, reads the same way with the `parse_feed` filter: `{{ steps.get.output.body | parse_feed }}` gives `{feed, items}` (see [Expressions](expressions.md)).

### Watching an MCP resource

An [MCP server](integrations.md#add-an-mcp-server) may offer resources: documents or data at a URI, such as a status page or a configuration file. To start a run when one changes, add a **Poll** trigger of the kind **MCP resource** (in the editor's trigger list). Pick the **MCP server** and, optionally, its **Connection** from the lists, then the **Resource** from those the server lists (Refresh lists them again). To type a URI instead, such as a resource template with its parts filled in, choose **Another URI…** (a server that lists no resources shows the box straight away). In YAML, `server` is the server's integration key and `resource` the URI:

```yaml
triggers:
  - type: poll
    server: vendor-docs
    resource: docs://status
    interval: 15m
steps:
  - id: tell
    type: core.notify
    with:
      to: role:admin
      title: Vendor status changed
      message: "{{ trigger.item.text }}"
```

- **Each check** reads the resource as an `mcp.call` step would, through `connection` (or the nearest connection, as for steps).
- **A run starts** each time the content differs from the last check's: `trigger.item` has `uri`, `text` (the text parts) and `contents` (everything the server sent), and `trigger.change` is `changed`. The first check only records what's there.
- **A failed read** (the server is down, or doesn't have the resource) shows as the trigger's error in the Overview, and the next check tries again.
- A resource that changes on every read (for example one with the time in it) starts a run at every check. For those, run the workflow on a **Schedule** and compare the part that matters with what a [dataset](datasets.md) kept.
- Servers that support `resources/subscribe` aren't subscribed to: Huxley polls instead (ADR-141).

### Storage

In the editor they're under **Actions** (**List Objects**, **Get Object**, **Put Object**, **Get Object Details**, **Delete Object**, **Copy Object**, **Make a Download or Upload Link**); pick the **Storage** and, optionally, the **Connection** from the lists. **List Buckets** (**List Containers** on Azure) asks the service which ones the connection can see; choosing one fills in `bucket`. You can still type a name or an expression if the connection isn't allowed to list them. The storage steps work with objects in a [storage integration](integrations.md#add-storage-s3-or-azure-blob): an S3 bucket (Amazon S3, MinIO, Wasabi, Cloudflare R2, Backblaze B2, …) or an Azure Blob container. Each names the integration by its key in `storage` and, optionally, a `connection` (both on the step, not expressions; the nearest connection the run's organization can use otherwise). Their settings go under `with`, where expressions are fine. `bucket` (a container, for Azure) defaults to the integration's.

```yaml
steps:
  - id: export
    type: storage.put
    storage: client-backups
    with:
      key: "exports/{{ run.id }}.csv"
      text: "{{ steps.report.output.csv }}"
      content_type: text/csv
      metadata: { run: "{{ run.id }}" }
  - id: share
    type: storage.presign
    storage: client-backups
    with: { key: "{{ steps.export.output.key }}", expires: 24h }
```

| Type | `with` | Output |
|---|---|---|
| `storage.list` | `bucket`, `prefix`, `delimiter` (`/` folds deeper keys into `prefixes`, like folders), `limit` (default 1000, at most 10000), `cursor` (the previous output's, for the next page) | `{bucket, objects: [{key, size, modified, etag}], prefixes, truncated, cursor}` |
| `storage.get` | `bucket`, `key`, `as` (`auto`: text if it's UTF-8, else base64; `text`; `base64`; `json`), `max_bytes` (default 5 MiB, at most 25 MiB) | `{key, size, content_type, etag, modified, metadata, encoding, content}` |
| `storage.put` | `bucket`, `key`, one of `text`, `base64`, `json` or `from_url` (a URL to download, with `headers` for it); `content_type` (default from which one, or the download's own), `metadata` (text values), `overwrite` (default `true`) | `{bucket, key, size, etag}`, plus `parts` with `from_url` |
| `storage.head` | `bucket`, `key` | `{exists, key, size, content_type, etag, modified, metadata}`; a missing object is `exists: false` |
| `storage.delete` | `bucket`, `key` | `{key, deleted}` (`false` when Azure says it wasn't there; S3 doesn't say) |
| `storage.copy` | `bucket`, `key`, `to_bucket` (default the same), `to_key` | `{bucket, key, etag, status}` (`pending` while Azure copies a large blob) |
| `storage.presign` | `bucket`, `key`, `method` (`get` or `put`), `expires` (default `1h`, at most `7d`), `content_type` (for `put`) | `{url, method, headers, expires_at}`; whoever uses the URL sends `headers` with it |

- Objects up to 25 MiB go in and out of a step as `text`, `base64` or `json`.
- **Bigger files:** use `from_url`. The step downloads the URL and streams it into the object in parts (multipart uploads on S3, blocks on Azure), so it isn't held in memory. Up to 5 GiB by default; the operator sets the cap with `HUXLEY_ENGINE__EGRESS__MAX_TRANSFER_BYTES`. If anything fails part way, the partial upload is given up. To move a file from one storage to another, make a download link on one and put it on the other:

  ```yaml
  - id: link
    type: storage.presign
    storage: old-backups
    with: { key: "{{ inputs.key }}", expires: 1h }
  - id: move
    type: storage.put
    storage: client-backups
    with: { key: "{{ inputs.key }}", from_url: "{{ steps.link.output.url }}" }
  ```

- A presigned URL lets anyone who has it read (or write) that object until it expires, and it's kept in the run's history like any output: keep `expires` short. On Azure it needs an account key or an Entra ID app connection; the Entra ID app also needs the **Storage Blob Delegator** role.
- Failures have a `kind`: `not_found` (404), `exists` (`overwrite: false` and the object is there), `denied` (the credentials were refused), `storage` (anything else the service refused, with its `status` and `code`), `limit`, and as for `http.request`, `egress`, `network` and `timeout`. Retries can match the `status` (`retry: { on: [5xx, 429] }`).
- `storage.put`, `storage.delete`, `storage.copy` and `storage.presign` act on what they're given, so they need an approval after AI output they use, as other acting steps do. `storage.list`, `storage.get` and `storage.head` don't.

### Variables and secrets

Variables are `vars.<key>`; secrets are `secrets.<key>`. Any step input that used a secret is stored redacted (the real value is encrypted for the step to use), and secret values are masked in what such steps return. Inputs marked `writeOnly: true` behave the same way. See [Expressions](expressions.md#secrets).

### Workflows as code

`huxley workflows` keeps workflows in files (HWF YAML or JSON), for example in a Git repository, and syncs them with a Huxley server. To write them in TypeScript, see the [TypeScript SDK](sdk.md). To sync every kind of item (forms, scripts, snippets and more), use [`huxley sync`](git-sync.md).

```sh
export HUXLEY_SERVER=https://huxley.example.com
export HUXLEY_TOKEN=hxp_…          # an API token: your profile → API tokens
export HUXLEY_ORG="Contoso MSP"    # the organization's name or id

huxley workflows pull --dir workflows/           # write every workflow's draft as YAML
huxley workflows validate workflows/             # check files locally (no server needed)
huxley workflows diff workflows/                 # how the files differ from the server's drafts
huxley workflows push workflows/                 # save them as drafts (creating new workflows)
huxley workflows push workflows/ --publish --notes "Release 12"
huxley workflows run greet -i name=Ada           # run the published version, print its outputs
huxley workflows run greet --draft -i name=Ada   # test-run the draft
huxley workflows run greet --no-wait             # start it and print the run id
huxley workflows test workflows/                 # run the *.test.yaml fixture tests
huxley workflows codegen --out integrations.ts   # TypeScript types for your integration actions
huxley workflows build src/ --out dist           # compile *.workflow.ts with @usehuxley/sdk
```

- **Exit codes:** `validate` and `diff` exit 1 when there are problems or differences, so they work as CI checks. `run` exits 1 if the run fails, and `test` if any case fails.
- **Pulled files** use the same key order as the editor's Code view, so they diff cleanly, and start with a `yaml-language-server` comment pointing at the HWF schema, so editors complete them.
- **Matching:** files are matched to workflows by `metadata.key`. The same key in two files is an error.
- **Folders are directories.** `pull` writes each workflow into its folder's directory (`workflows/System/ConnectWise Automate/…`), and unfiled ones at the top; when a workflow has moved, its old file is removed. Given a directory, `push` files each workflow by where its file is, making folders as needed, and `diff` reports folders that differ. A file named on its own keeps its workflow where it is. Built-in workflows stay in their System folder. Hidden directories such as `.git` are skipped.
- **Tags travel by name** as `metadata.tags`. `push` sets the workflow's tags to the file's. They aren't part of versions, so changing only tags needs no publish. New names become tags if the token has `tag:manage`; otherwise `push` reports them and carries on.
- **Permissions:** `push` needs `workflow:write`, and `--publish` also `workflow:publish`. Use a token scoped to what CI needs.
- **Inputs:** `-i name=value` parses the value as JSON when it can (`-i count=3`, `-i 'tags=["a"]'`), and `--inputs-file` takes a JSON object.

#### Fixture tests

A `*.test.yaml` file next to a workflow file describes test cases:

```yaml
workflow: lookup.yaml          # relative to this file
cases:
  - name: uses the API's count
    inputs: { name: Ada }
    mocks:                     # these steps don't run: they return this
      fetch: { status: 200, body: { count: 3 } }
    expect:
      outputs: { line: Ada has 3 friends }
  - name: fails when the API can't be reached
    inputs: { name: Ada }
    expect: { status: failed, error: { kind: network } }
```

- Each case test-runs its copy of the workflow file on the server, without saving anything, so integrations, connections and variables behave as they do for real.
- A mocked step doesn't run: it returns the given output. Mock a step inside a loop with its iteration indices, e.g. `inner[2][0]`.
- `expect.status` defaults to `succeeded`. `outputs` and `error` match as subsets: every key you give must be there and equal; extra keys are fine.
- `--timeout` sets how long one case may take (default 120 seconds).
- `validate`, `diff` and `push` skip `*.test.yaml` files.

#### Publishing from Git

Keep workflows in a repository and let CI publish them: pull requests validate, test and show the diff, and merges to the main branch publish. Ready-made pipelines are in [`examples/git-sync`](../examples/git-sync):

- [GitHub Actions](../examples/git-sync/github-actions.yml)
- [GitLab CI](../examples/git-sync/gitlab-ci.yml)
- [Azure Pipelines](../examples/git-sync/azure-pipelines.yml)

Each needs `HUXLEY_SERVER`, `HUXLEY_ORG` and a secret `HUXLEY_TOKEN`. The token should belong to a service account, scoped to `workflow:read`, `workflow:write` and `workflow:publish`, plus the permissions for any other kinds the repository keeps. The pipelines use [`huxley sync`](git-sync.md) and run the CLI from the `ghcr.io/usehuxley/huxley` image, so pin the version that matches your server. Each published version's notes record the commit. `push --publish` skips workflows whose file matches their published version, so a pipeline that pushes every file publishes only what changed.

To start a repository from what's in Huxley, run `huxley sync pull --dir .` and commit the result. To keep the repository up to date as people publish in Huxley, turn on [Git sync](git-sync.md).

### API

The workflow endpoints are in the [API reference](https://docs.usehuxley.io/api/reference/). The ones the app uses most:

| Endpoint | What |
|---|---|
| `GET /api/v1/workflows` | The list, with `triggers`, `lastRun`, `runs7d`, `draftChanged`; `?folderId=` for one folder. |
| `POST /api/v1/workflows/{id}/runs` | Start a run. `test: true` runs the draft; `from: { runId, stepId }` reruns from a step. |
| `POST /api/v1/workflows/test-runs` | Test-run a document without saving it (`orgId`, `document`, `inputs`, `mocks`). |
| `POST /api/v1/workflows/{id}/preview` | Evaluate an expression against the last run (`expression`, optional `runId`). |
| `GET /api/v1/workflows/{id}/impact` | What the draft changes in inputs and outputs, and which callers break. |
| `DELETE /api/v1/workflows/{id}` | Delete; 409 with `usedBy` while something relies on it. |
| `POST /api/v1/workflows/{id}/template` | Save as a template. `GET /api/v1/templates`, `POST /api/v1/templates/{key}/use`, `DELETE /api/v1/templates/{id}`. |
| `GET /api/v1/runs` | Runs (`?q=` searches workflow names). `GET /api/v1/runs/failures` groups failures; `GET /api/v1/runs/stats?range=24h\|7d\|30d` feeds the Overview. |
| `GET /api/v1/runs/{id}/insight`, `POST /api/v1/runs/{id}/explain` | Where and why a run failed; Explain with AI. |
| `GET /api/v1/runs/{id}/steps/{key}/{attempt}/{input\|output}` | A large step input or output. |
| `/api/v1/folders` | Folders (`kind: workflow`); `POST /api/v1/folders/move` moves items. |
