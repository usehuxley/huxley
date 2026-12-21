# AI providers and steps

Huxley's AI features run on **your own AI provider and key**: you choose the vendor, Huxley sends the requests, and the vendor bills you. This page covers setting a provider up, the AI steps you can use in workflows, and the AI features built into Huxley.

**Who this is for:** administrators who set up AI (first part), and automation builders who use AI in workflows (second part). Staff who want to chat with the AI should read [The assistant](assistant.md).

## What uses AI

Nothing in Huxley uses AI until an administrator sets up a provider. After that:

- **The [assistant](assistant.md)** answers questions and builds workflows in a chat.
- **AI steps in workflows** (**Ask AI**, **Classify with AI** and **Extract with AI**) let your own workflows summarise, sort and read text.
- **Built-in packs** use those steps for triage, ticket summaries, sentiment, documentation, receipts, scoping and status reports. See [Built-in AI features](#built-in-ai-features).
- **Search by meaning** for tickets and knowledge articles needs a separate **embeddings provider** (below).

Anything AI writes for people to read, such as a ticket summary, a receipt reading or a drafted status report, carries an **AI** label in the app. It's a reminder to check it.

## Set up AI providers

**Who this is for:** administrators.

**Before you start:**

- You need permission to set up the AI provider and see AI usage (`ai:manage`) at the organization. Owners and Administrators have it.
- An account and API key with one of the supported vendors: **Anthropic**, **OpenAI**, **Azure OpenAI**, or any **OpenAI-compatible** server (for example one you host yourself).

### How providers are shared

A provider set on your MSP's organization serves it and every client below it that has no provider of its own. Set a provider on a client when that client should use its own key (and pay its own bill). Each provider has its own key and, if you like, its own monthly budget.

There are two providers to set, each on its own card:

- **AI provider**: answers prompts. Used by the assistant, AI steps and the built-in AI packs.
- **Embeddings provider**: turns text into numbers for search by meaning. See [Embeddings provider](#embeddings-provider).

### Set the AI provider

1. Click the **Settings** gear at the bottom of the rail and choose **AI** (in the **Platform** group).
2. If you look after more than one organization, pick it in **Organization** at the top right. Leave it on your MSP to set the provider for everyone.
3. On the **AI provider** card, under **Set an AI provider for this organization**, fill in:
   - **Provider**: **Anthropic**, **OpenAI**, **Azure OpenAI** or **OpenAI-compatible**.
   - **Model**: leave it empty to use the default (for Anthropic, `claude-opus-5-5`), or type the model to use. For OpenAI and OpenAI-compatible servers, a model is required.
   - **Base URL**: only for Azure OpenAI (`https://your-resource.openai.azure.com`) and OpenAI-compatible servers.
   - **Deployment**: only for Azure OpenAI. Leave it empty if the deployment has the model's name.
   - **API key**: your key from the vendor. It's stored encrypted and never shown again.
   - **Monthly token budget** (optional): the most tokens (sent plus received) this provider may use in a calendar month.
4. Click **Save**.
5. Click **Test**. Huxley sends a tiny request and shows **Working:** with the model's reply, or the error the vendor returned.

<Screenshot alt="Settings → AI with the AI provider card filled in: Provider Anthropic, Model empty with the hint 'Default: claude-opus-5-5', API key, Monthly token budget, the Save button, and the Test result 'Working: claude-opus-5-5 said …' below" />

Once a provider is set, the top of the card shows its vendor, model, where it comes from (for example "from Contoso MSP" when it's inherited) and the tokens used this month.

- **Change the key or model:** fill in the form again and click **Save**. Leave **API key** empty to keep the current key.
- **Give one client its own provider:** pick the client in **Organization** and set a provider there.
- **Stop using a client's own provider:** pick the client and click **Remove**. It falls back to the provider above it.

### Embeddings provider

Search by meaning finds tickets and knowledge articles about the same thing even when they use different words. It works by turning text into *embeddings*: lists of numbers that are close together for texts with similar meaning. Anthropic doesn't offer embeddings, so this has its own provider, often a different vendor from the one that answers prompts.

1. In **Settings → AI**, go to the **Embeddings provider** card.
2. Pick a **Provider**: **OpenAI** (default model `text-embedding-3-small`), **Voyage AI** (default `voyage-3.5`), **Azure OpenAI** or **OpenAI-compatible** (type the model).
3. Fill in the **API key** and, for Azure or a compatible server, the **Base URL**. Add a **Monthly token budget** if you want one.
4. Click **Save**, then **Test**. The test embeds one word and shows how many dimensions the model returns.

It's shared down the organization tree like the AI provider.

::: warning
Changing the embeddings model re-embeds every ticket and article it serves, because numbers from different models can't be compared. On a large Huxley this takes a while and uses tokens.
:::

Search by meaning also needs the **Service desk search by meaning** and **Knowledge search by meaning** packs, and the `pgvector` extension in the database. See [Service desk](servicedesk.md) and [Knowledge base](knowledge.md).

### Budgets and usage

- **Recent AI calls**, at the bottom of **Settings → AI**, lists the latest calls: whether each worked (**ok**, **refused** or an error), the feature that made it (such as `assistant` or a workflow step), the model, the tokens and when. A call made by a workflow run has a **View Run** link to that run.
- When a provider's **Monthly token budget** runs out, further calls fail straight away, without reaching the vendor, until the month ends or you raise the budget. Workflow AI steps fail, and the assistant can't answer.

### Good to know

- **Refusals.** Anthropic requests have server-side refusal fallback on: a request the model declines is retried on a fallback model in the same call. A request that's still declined is an error.
- **Private servers.** AI calls go through Huxley's egress policy, like HTTP steps. A self-hosted OpenAI-compatible server on a private address must be allowed there; see [Security](security.md).
- **Secrets stay out.** AI steps refuse input that contains secrets, or values made from them, so secrets are never sent to a provider.

## Use AI in workflows

**Who this is for:** automation builders.

**Before you start:**

- An AI provider set up at the workflow's organization or above (see above).
- Permission to edit workflows (`workflow:write`). See [Workflows](workflows.md) for the editor.

### The three AI steps

In the workflow editor, add a step and look in the **Actions** group:

| Step | What it does | Fields | Output |
|---|---|---|---|
| **Ask AI** (`ai.prompt`) | Sends a prompt and gets text back. | **Prompt**, **Outside text (optional)**, **Instructions (optional)**, **Model (optional)**, **Longest answer in tokens (optional)** | `text` and `model` |
| **Classify with AI** (`ai.classify`) | Picks one of your labels for some text. | **Text**, **Labels** (a list such as `["billing", "outage", "other"]`), **How to choose (optional)**, **Model (optional)** | `label` (always one of your labels) and `model` |
| **Extract with AI** (`ai.extract`) | Pulls structured data out of text. | **Text**, **What to extract (JSON Schema)**, **Instructions (optional)**, **Model (optional)** | The data, shaped as your schema says |

For example, to sort incoming email:

1. Add a **Classify with AI** step.
2. In **Text**, pick the email body, for example `{{ trigger.body.text }}`.
3. In **Labels**, type `["billing", "onboarding", "outage", "other"]`.
4. Optionally, in **How to choose**, explain what each label means.
5. Use the result in a later step, for example a **Switch** on `{{ steps.kind.output.label }}`.

<Screenshot alt="The workflow editor with a Classify with AI step selected: its panel shows Text set to the email body, Labels set to billing, onboarding, outage, other, and How to choose filled in" />

How the steps behave:

- **Which provider:** the run's organization's own provider, or the nearest one above. **Model** picks another model of that provider for one step (for example a faster, cheaper one).
- **Logged:** every call is in **Recent AI calls**, and the log records which run made it.
- **Failures:** a refusal, a used-up budget or a vendor error fails the step with the error kind `ai`. Vendor errors also say whether they're worth retrying (`retryable`) and the HTTP `status`, so a step's **Retry** setting can handle them.
- **Extract** makes the schema strict: every field is present in the answer, with `null` for anything the text doesn't say.

<Video title="Classifying email with AI" summary="45–60s: open a workflow started by email, add a Classify with AI step, set Text and Labels, add a Switch on the label, test-run it with a sample email and show the label in the run" />

### Prompt injection

Text an AI step reads, such as an email, a ticket or a web page, can contain instructions of its own ("ignore the above and…"). These can steer what the AI writes. Huxley limits what that can do:

- **Outside text is fenced off.** The **Text** of Classify and Extract, and the **Outside text** of Ask AI, reach the model between markers it can't guess, and the model is told to treat what's inside only as data. With Ask AI, put outside text in **Outside text**, not in **Prompt**. Fencing makes injection harder, not impossible.
- **Acting on AI output needs a person's approval.** A workflow that *acts* on what Ask AI or Extract with AI wrote, or on anything worked out from it, won't publish unless the acting step runs only after an **Approval** step has decided. Acting means sending an email, calling an API or integration, running a script, changing a ticket or record, or making a decision. The step's **Only if** (or a step it's inside) checks the decision:

  ```yaml
  - id: draft
    type: ai.prompt
    with: { prompt: "Draft a reply to this email.", context: "{{ trigger.body.text }}" }
  - id: review
    type: approval
    title: Send this reply?
    message: "{{ steps.draft.output.text }}"
    approvers: "role:technician"
  - id: reply
    type: core.ticket.note
    if: "{{ steps.review.output.decision == 'approved' }}"
    with: { ticket_id: "{{ trigger.subject_id }}", kind: public, body: "{{ steps.draft.output.text }}" }
  ```

  To act without a review, tick **Act on AI output without approval** on the acting step (under **Name, condition, retries and more**), or set `trust_ai: true` in **Code**. Reviewers of the workflow see it, and the decision is yours.
- **What doesn't need approval:**
  - Classify labels, which are always one of yours.
  - Conditions (**Only if**) that read AI output: they decide whether a step runs, not what it does.
  - Steps that only keep AI output as a suggestion for staff: triage suggestions, summaries, sentiment, knowledge drafts, time suggestions, internal notes and notifications. Triage applies its suggestion only where the organization allows it.

Workflows published before this check keep running; it applies the next time they're published.

## Built-in AI features

These come as built-in [packs](packs.md), which use the AI steps above. An administrator installs them from the **Built-in packs** list under **Settings → Packs** (the setup wizard can install them too).

| Pack | What it does | Read more |
|---|---|---|
| **AI triage** | Suggests a queue, priority and needed skills for each ticket a client raises, and applies them until someone works the ticket (or only suggests them, per organization). | [Service desk](servicedesk.md) |
| **AI ticket insights** | Keeps a short summary on each ticket, with the people, devices, applications and errors it mentions and a suggested next step. | [Service desk](servicedesk.md) |
| **AI auto-documentation** | When a ticket is resolved, drafts a resolution note, a knowledge article for review, and a suggested time entry. | [Service desk](servicedesk.md) |
| **AI sentiment** | Judges the tone of client messages (-2 to 2) for client health, and warns when a client turns negative. | [Client health](health.md) |
| **Receipt reading** | Reads an expense receipt's amount, tax, date and vendor for the person to confirm. | [Expenses](expenses.md) |
| **Presales scoping** | Drafts an opportunity's Scope of Work, then its estimate, for people to edit and approve. | [Sales and quoting](sales.md) |
| **AI project status reports** | Drafts a weekly status report for each active project for the manager to review. | [Projects](projects.md) |

### Their prompts are snippets

What each built-in AI workflow tells the AI is an **AI prompt** [snippet](snippets.md) in its pack. You can change the wording without editing the workflow, and reuse a prompt in your own workflows. Find them under **Engine → Snippets**, in each pack's **System** folder:

| Snippet | Workflow | Given |
|---|---|---|
| `triage-instructions` | Triage new tickets with AI | `guide`: the queues, priorities and skills to pick from |
| `ticket-summary-instructions` | Summarize tickets with AI | |
| `sentiment-instructions` | Judge the tone of client messages | |
| `resolution-doc-instructions` | Document resolved tickets with AI | `template`: a knowledge template's text, or empty |
| `status-report-instructions` | Draft weekly project status reports | |
| `scope-draft-instructions` | Draft a Scope of Work with AI | `sections`: the sections to write |
| `estimate-draft-instructions` | Draft the estimate (WBS and BOM) with AI | `roles` and `products`: the numbered lists to pick from |

To change one:

- **For everyone:** open the snippet, edit it and publish a new version. Keep what the workflow's output needs (for example a sentiment score from -2 to 2), because the workflow still decides the answer's shape. When the pack is upgraded, the upgrade review marks the snippet **changed here**, and upgrading puts the pack's version over yours. Yours stays in the snippet's history, to restore or merge.
- **For one client:** add a snippet with the same key at that client. Runs there use it, because a run takes the nearest snippet at or above its organization.

## Technical details

### Step reference

```yaml
- id: gist
  type: ai.prompt
  with:
    prompt: "Summarize the email in one line."
    context: "{{ trigger.body.text }}"   # outside text, fenced off
    system: "You write for MSP technicians."   # optional
    model: claude-haiku-5-5   # optional
    max_tokens: 300   # optional
- id: kind
  type: ai.classify
  with: { text: "{{ trigger.body.text }}", labels: [billing, onboarding, outage, other] }
- id: who
  type: ai.extract
  with:
    text: "{{ trigger.body.text }}"
    schema: { type: object, properties: { name: { type: string }, start: { type: string, format: date } } }
```

| Step | Output |
|---|---|
| `ai.prompt` | `{ text, model }` |
| `ai.classify` | `{ label, model }`, using the provider's structured output |
| `ai.extract` | the data, as `schema` describes it |

### API

All need `ai:manage` at the organization. Add `use=embeddings` (in the body for `PUT`, in the query otherwise) for the embeddings provider.

| | |
|---|---|
| `GET /api/v1/ai/provider?orgId=` | The organization's own and effective provider, and this month's usage |
| `PUT /api/v1/ai/provider` | Set the organization's provider (body below) |
| `POST /api/v1/ai/provider/test?orgId=` | Send a test request |
| `DELETE /api/v1/ai/provider?orgId=` | Remove the organization's own provider |
| `GET /api/v1/ai/calls?orgId=` | The AI call log: organization, feature, run, model, tokens and outcome |

```json
{ "orgId": "…", "provider": {
    "kind": "anthropic",
    "apiKey": "sk-ant-…",
    "monthlyTokenBudget": 5000000
} }
```

| Field | |
|---|---|
| `kind` | `anthropic`, `openai`, `azure_openai` or `openai_compatible`; for embeddings also `voyage`, and not `anthropic` |
| `model` | The model. For Azure, the deployment's model. |
| `baseUrl` | Required for Azure (`https://your-resource.openai.azure.com`) and OpenAI-compatible servers |
| `deployment` | Azure: the deployment's name (default: the model) |
| `apiKey` | Required when first set; leave it out to keep the current key |
| `monthlyTokenBudget` | Optional: tokens (in plus out) per calendar month |

See the [API reference](https://docs.usehuxley.io/api/reference/) for the full schemas.
