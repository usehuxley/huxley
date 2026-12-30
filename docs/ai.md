# AI providers and steps

Huxley's AI features run on **your own AI provider and key**: you choose the vendor, Huxley sends the requests, and the vendor bills you. Each AI provider is an **integration**, with its keys as connections. This page covers adding a provider, choosing which provider and model each feature uses, the AI steps you can use in workflows, and the AI features built into Huxley.

**Who this is for:** administrators who set up AI (first part), and automation builders who use AI in workflows (second part). Staff who want to chat with the AI should read [The assistant](assistant.md).

## What uses AI

Nothing in Huxley uses AI until an administrator adds a provider and chooses a model. After that:

- **The [assistant](assistant.md)** answers questions and builds workflows in a chat.
- **AI steps in workflows** (**Ask AI**, **Classify with AI** and **Extract with AI**) let your own workflows summarise, sort and read text.
- **Built-In Packs** use those steps for triage, ticket summaries, sentiment, documentation, receipts, scoping and status reports. See [Built-in AI features](#built-in-ai-features).
- **Search by meaning** for tickets and knowledge articles needs an **embeddings** model (below).

Anything AI writes for people to read, such as a ticket summary, a receipt reading or a drafted status report, carries an **AI** label in the app. It's a reminder to check it.

## Set up AI providers

**Who this is for:** administrators.

**Before you start:**

- To add a provider you need permission to manage integrations (`integration:manage`) and connections (`connection:manage`). To choose models in **Settings → AI** you need `ai:manage`. Owners and Administrators have all three.
- An account and API key with one of the supported vendors: **Anthropic**, **OpenAI**, **Azure OpenAI**, **Google Gemini**, **Voyage AI** (embeddings only), **Amazon Bedrock** (an IAM access key, a Bedrock API key or the server's own AWS role, allowed to call `bedrock:InvokeModel` and `bedrock:InvokeModelWithResponseStream`, and to list models), or any **OpenAI-compatible** server (for example Ollama, vLLM or LiteLLM that you host yourself).

### How it fits together

- **An AI provider** is an integration: which vendor, and its address. Add it once, usually on your MSP's organization.
- **Its connections** hold the API keys. A connection marked **Shared** serves the organizations below it too. Give a client its own connection when it should use its own key (and pay its own bill).
- **A choice** says which provider, optionally which connection, and which model to use. Choices are made in three places:
  - **Settings → AI → Workflow Default**: the `ai_model` variable, used by every AI step that doesn't choose its own.
  - **On an AI step**, to use another provider or model for that step.
  - **Settings → AI → Chat** and **Embeddings**: what features without a workflow use (the assistant, Explain with AI, search by meaning).

Change the workflow default when a new model comes out, and every workflow that uses it moves at once.

### Add an AI provider

1. Go to **Engine → Integrations** and click **Add Integration**.
2. Under **Add an AI Provider**, click **Add**.
3. Fill in:
   - **Provider**: **Anthropic**, **OpenAI**, **Azure OpenAI**, **Google Gemini**, **Voyage AI**, **Amazon Bedrock** or **OpenAI-compatible**.
   - **Name** (optional): how it shows in pickers, for example "Anthropic (Contoso's key)".
   - **Base URL**: required for Azure OpenAI (`https://your-resource.openai.azure.com`) and OpenAI-compatible servers; for the others, leave it empty for the vendor's own.
   - **API key**: your key from the vendor. It's stored encrypted in the provider's first connection, shared with the organizations below, and never shown again. An OpenAI-compatible server without a key can leave it empty.
   - For **Amazon Bedrock**, instead: the **Region** (for example `us-east-1`), and the **Credentials**:
     - **Access Key**: an IAM user's **Access Key ID** and **Secret Access Key**. Huxley signs each request with the key (AWS Signature Version 4) and never sends the secret.
     - **Bedrock API Key**: an API key made in the Bedrock console. It's sent as a bearer token. It can't assume a role.
     - **This Server's AWS Role**: no key. Huxley uses the role of the machine or container it runs on (an EC2 instance profile, an ECS task role, or EKS IRSA or Pod Identity). This works only if whoever runs Huxley has turned it on (`HUXLEY_ENGINE__AI__AWS__SERVER_ROLE`, see [Configuration](configuration.md)), and only for connections owned by an MSP organization. Client organizations can still use such a connection when it's shared with them.
     - With an access key or the server's role, you can also give a **Role ARN** to assume, and the **External ID** if the role's trust policy asks for one. Huxley calls STS `AssumeRole` for temporary credentials, keeps them in memory, and gets new ones shortly before they expire. Use it to keep the stored key's own permissions small, or to use a role in a client's AWS account.

     Leave **Base URL** empty unless you use a VPC or FIPS endpoint.
4. Click **Add AI Provider**. The provider's page opens, with its connection.

<Screenshot alt="The Add an AI Provider dialog: Provider set to Anthropic, Name, Base URL empty with the hint 'Default: https://api.anthropic.com', API key, and the Add AI Provider button" />

On the provider's page, **Models** lists the models you can choose. Click **Refresh Models** to ask the vendor for its current list (Azure OpenAI and Voyage AI don't list theirs: type the model or deployment name when you choose it). Amazon Bedrock lists its on-demand models (chat, and the embeddings models Huxley can call) and its inference profiles; newer models, such as Claude's, are used through a profile like `us.anthropic.…`. To add another key, add a connection as for any [integration](integrations.md#connect-an-integration).

### Choose the models

1. Click the **Settings** gear at the bottom of the rail and choose **AI** (in the **Platform** group).
2. If you look after more than one organization, pick it in **Organization** at the top right. Leave it on your MSP to choose for everyone.
3. On each card, pick an **AI Provider**, optionally a **Connection** (default: the nearest one this organization can use), and a **Model**. The model's hint shows the provider's default; the list offers the models the vendor listed.
4. Click **Save**, then **Test**. Huxley sends a tiny request and shows **Working:** with the model's reply, or the error the vendor returned.

The cards:

- **Workflow Default**: the `ai_model` variable. AI steps that don't choose a model use it, including those in the built-in AI packs.
- **Chat**: the assistant, Explain with AI and other features without a workflow. With nothing chosen here, they use the workflow default.
- **Embeddings**: search by meaning. See [Embeddings](#embeddings).

<Screenshot alt="Settings → AI with three cards: Workflow Default set to Anthropic · claude-opus-5-5, Chat showing 'from the workflow default', and Embeddings set to Voyage AI · voyage-3.5, each with AI Provider, Connection and Model pickers and Save and Test buttons" />

The top of each card shows the choice in effect and where it's set (for example "set at Contoso MSP" when it's inherited).

- **Give one client its own model:** pick the client in **Organization** and choose there.
- **Stop using a client's own choice:** pick the client and click **Remove**. It uses the one above it again.

### Embeddings

Search by meaning finds tickets and knowledge articles about the same thing even when they use different words. It works by turning text into *embeddings*: lists of numbers that are close together for texts with similar meaning. Anthropic doesn't offer embeddings, so this is often a different provider from the one that answers prompts: **OpenAI** (default model `text-embedding-3-small`), **Voyage AI** (default `voyage-3.5`), **Google Gemini** (default `gemini-embedding-001`), **Amazon Bedrock** (default `amazon.titan-embed-text-v2:0`; Amazon Titan Text Embeddings and Cohere Embed models work, including through an inference profile such as `us.cohere.embed-v4:0`), **Azure OpenAI** or an **OpenAI-compatible** server.

Choose it on the **Embeddings** card in **Settings → AI**. **Test** embeds one word and shows how many dimensions the model returns. It's shared down the organization tree like the other choices.

::: warning
Changing the embeddings model re-embeds every ticket and article it serves, because numbers from different models can't be compared. On a large Huxley this takes a while and uses tokens.
:::

Search by meaning also needs the **Service desk search by meaning** and **Knowledge search by meaning** packs, and the `pgvector` extension in the database. See [Service desk](servicedesk.md) and [Knowledge base](knowledge.md).

### Budgets and usage

- **Budgets**, in **Settings → AI**, lists the AI provider connections the organization owns, the tokens each used this period (by every organization calling through it), and its budget: **Tokens** **Per** **Day**, **Week (From Monday)** or **Calendar Month** (the default). Leave the budget empty for no budget.
  - Periods follow the time zone of the connection's organization (its **Time zone** setting, else UTC): a daily budget starts over at that organization's midnight, a weekly one at midnight going into Monday, a monthly one at midnight on the 1st. Huxley has no week-start setting yet, so weeks always start on Monday.
  - On the day clocks change, a day is 23 or 25 hours long.
- **Alerts.** Each budget tells the people who hold `ai:manage` at the connection's organization (owners included) when its use reaches each level in **Alert At (%)** (50, 80 and 100 unless you change them; up to ten levels from 1 to 100), and, with **Alert When Exceeded**, when it goes over the budget. Alerts arrive as notifications of the kind **AI budget alert** (in the app and by email; each person can turn them off in their notification settings).
  - Each level alerts **once a period** (day, week or month) per connection. If one call jumps past several levels, you get one alert, for the highest.
  - Changing the budget's size or period starts its alerts over: levels the new budget has already reached alert again with the next call.
  - The budget's row shows the percentage used and the levels alerted this period.
  - Each alert also emits the event `ai.budget_alert` (on the connection, in its organization), so a workflow with an `event` trigger can post it to Teams or Slack or open a ticket. Its payload has `connectionId`, `integration`, `connection`, `level` (the highest level reached, such as `80` or `exceeded`), `levels` (every level newly reached), `used`, `budget`, `percentUsed`, `stopAtBudget`, `period` (`day`, `week` or `month`) and `periodStart` (the period's first day, in the organization's time zone).
- **Stop at Budget.** With it on, once a connection's budget is used up, further calls through it fail straight away, without reaching the vendor, until the period ends or you raise the budget: workflow AI steps fail, and the assistant can't answer. With it off (the default for new budgets), the budget only alerts and calls go on. Budgets set before alerts existed have it on, as they always stopped calls.
- **Recent AI Calls**, at the bottom of **Settings → AI**, lists the latest calls: whether each worked (**ok**, **refused** or an error), the feature that made it (such as `assistant` or a workflow step), the provider, the model, the tokens and when. A call made by a workflow run has a **View Run** link to that run.

### Good to know

- **Providers set up before AI provider integrations** were converted when Huxley was upgraded: each became an integration with a shared connection holding its key, its budget moved to the connection, and its model became the organization's **Chat** or **Embeddings** choice (and, for chat, the workflow default).
- **Refusals.** Anthropic requests have server-side refusal fallback on: a request the model declines is retried on a fallback model in the same call. A request that's still declined is an error.
- **Private servers.** AI calls go through Huxley's egress policy, like HTTP steps. A self-hosted OpenAI-compatible server on a private address must be allowed there; see [Security](security.md).
- **Secrets stay out.** AI steps refuse input that contains secrets, or values made from them, so secrets are never sent to a provider.

## Use AI in workflows

**Who this is for:** automation builders.

**Before you start:**

- An AI provider added at the workflow's organization or above, and a workflow default chosen in **Settings → AI** (or a model chosen on each step).
- Permission to edit workflows (`workflow:write`). See [Workflows](workflows.md) for the editor.

### The three AI steps

In the workflow editor, add a step and look in the **Actions** group:

| Step | What it does | Fields | Output |
|---|---|---|---|
| **Ask AI** (`ai.prompt`) | Sends a prompt and gets text back. | **Prompt**, **Outside text (optional)**, **Instructions (optional)**, **AI Model**, **Longest answer in tokens (optional)** | `text`, `model` and `integration` |
| **Classify with AI** (`ai.classify`) | Picks one of your labels for some text. | **Text**, **Labels** (a list such as `["billing", "outage", "other"]`), **How to choose (optional)**, **AI Model** | `label` (always one of your labels), `model` and `integration` |
| **Extract with AI** (`ai.extract`) | Pulls structured data out of text. | **Text**, **What to extract (JSON Schema)**, **Instructions (optional)**, **AI Model** | The data, shaped as your schema says |

For example, to sort incoming email:

1. Add a **Classify with AI** step.
2. In **Text**, pick the email body, for example `{{ trigger.body.text }}`.
3. In **Labels**, type `["billing", "onboarding", "outage", "other"]`.
4. Optionally, in **How to choose**, explain what each label means.
5. Use the result in a later step, for example a **Switch** on `{{ steps.kind.output.label }}`.

<Screenshot alt="The workflow editor with a Classify with AI step selected: its panel shows Text set to the email body, Labels set to billing, onboarding, outage, other, How to choose filled in, and AI Model on Workflow Default" />

### Choose the AI model for a step

Every AI step has an **AI Model** section with three choices:

- **Workflow Default** (the usual choice): the `ai_model` variable from **Settings → AI**. Optionally type **Another model** of the same provider for this step.
- **Choose Here**: pick an **AI Provider**, optionally a **Connection**, and a **Model**. Click the refresh button by **Model** to ask the vendor for its current list.
- **From a Variable**: an **AI Model** variable, for example `{{ vars.ai_fast }}`. Add one in **Variables** (or an organization's **Workflow Variables** in **Settings → Organizations**) with the type **AI Model** (say, a fast, cheap model for simple sorting) and point steps at it; change the variable to move them all.

How the steps behave:

- **Which key:** the connection the choice names, or the nearest one the run's organization can use: its own, or a shared one above it.
- **Logged:** every call is in **Recent AI Calls**, and the log records which run made it.
- **Failures:** no model chosen, a refusal, a used-up budget or a vendor error fails the step with the error kind `ai`. Vendor errors also say whether they're worth retrying (`retryable`) and the HTTP `status`, so a step's **Retry** setting can handle them.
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

These come as built-in [packs](packs.md), which use the AI steps above. An administrator installs them from the **Built-In Packs** list under **Settings → Packs** (the setup wizard can install them too).

| Pack | What it does | Read more |
|---|---|---|
| **AI Triage** | Suggests a queue, priority and needed skills for each ticket a client raises, and applies them until someone works the ticket (or only suggests them, per organization). | [Service desk](servicedesk.md) |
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
    max_tokens: 300   # optional
    # No model: the ai_model variable's provider and model.
- id: kind
  type: ai.classify
  with:
    text: "{{ trigger.body.text }}"
    labels: [billing, onboarding, outage, other]
    integration: openai     # an AI provider integration's key
    connection: contoso     # optional: one of its connections
    model: gpt-5-mini       # optional: the provider's default
- id: who
  type: ai.extract
  with:
    text: "{{ trigger.body.text }}"
    schema: { type: object, properties: { name: { type: string }, start: { type: string, format: date } } }
    model: "{{ vars.ai_fast }}"   # an AI Model variable: provider, connection and model
```

Which provider and model a step uses, first match wins:

1. `model` that works out to an object (an **AI Model** variable): its `integration`, `connection` and `model`.
2. `integration`: that provider, with `connection` (default: the nearest one the run's organization can use) and `model` (default: the provider's).
3. Otherwise the `ai_model` variable, with the step's `connection` or `model`, if set, in its place.

`integration` and `connection` are keys, not expressions. Publishing checks that the integration is an AI provider that can chat and that the organization can use the connection.

An **AI Model** variable (type `ai_model`) holds `{ "integration": "anthropic", "connection": null, "model": "claude-opus-5-5" }`; `connection` and `model` are optional. Saving one checks that the integration is an AI provider that can chat.

| Step | Output |
|---|---|
| `ai.prompt` | `{ text, model, integration }` |
| `ai.classify` | `{ label, model, integration }`, using the provider's structured output |
| `ai.extract` | the data, as `schema` describes it |

### AI provider integrations

An AI provider is an integration made from a short document (ADR-140), not an OpenAPI spec. Huxley turns it into an integration with the vendor's server, an API key scheme and no actions; its connections hold the key.

```yaml
ai:
  provider: anthropic            # anthropic, openai, azure_openai, gemini, voyage or openai_compatible
  title: Anthropic               # optional
  url: https://api.anthropic.com # optional where the provider has a default
  models:                        # optional: offered besides those the vendor lists
    - { id: claude-haiku-5-5, use: chat, label: Haiku (fast) }
  default_model: claude-opus-5-5 # optional
  default_embedding_model: null  # optional
```

| `provider` | Chat | Embeddings | Default base URL | Lists its models |
|---|---|---|---|---|
| `anthropic` | Yes | No | `https://api.anthropic.com` | Yes |
| `openai` | Yes | Yes | `https://api.openai.com` | Yes |
| `azure_openai` | Yes | Yes | None: your resource's URL; the model is the deployment's name | No |
| `gemini` | Yes | Yes | `https://generativelanguage.googleapis.com/v1beta/openai` | Yes |
| `voyage` | No | Yes | `https://api.voyageai.com` | No |
| `openai_compatible` | Yes | Yes | None: your server's URL, with `/v1` if it uses it | Yes |

Paste one under **Import an API** to make the same thing as **Add an AI Provider**. Such integrations travel in packs and Git sync like others; their keys never do.

### API

| | |
|---|---|
| `POST /api/v1/integrations/ai` | Add an AI provider: `{ orgId, provider, title?, url?, key?, apiKey?, connection? }`. Needs `integration:manage` (and `connection:manage` with a key) |
| `GET /api/v1/integrations/ai/providers?orgId=&use=` | The AI providers an organization can use, with their connections. `workflow:read` or `ai:manage` |
| `GET /api/v1/integrations/ai/models?orgId=&integration=&connection=&refresh=` | A provider's models; `refresh=true` asks the vendor now (`workflow:write` or `ai:manage`) |
| `GET /api/v1/ai/settings?orgId=` | Settings → AI: own and effective chat and embeddings choices, and the workflow default |
| `PUT /api/v1/ai/settings` | Choose for chat or embeddings: `{ orgId, use, choice: { integration, connection?, model? } }` |
| `DELETE /api/v1/ai/settings?orgId=&use=` | Remove the organization's own choice |
| `POST /api/v1/ai/test` | Send a test request through a choice: `{ orgId, use?, choice }` |
| `GET /api/v1/ai/budgets?orgId=` | The organization's AI provider connections, budgets and use this period (`tokenBudget`, `period`, `periodStart`, `periodEndsAt`, `usedThisPeriod`, `alertedThisPeriod`, …) |
| `PUT /api/v1/ai/budgets` | Set a connection's budget: `{ connectionId, tokenBudget, period, alertPercents, alertExceeded, stopAtBudget }` (budget none: no budget; `period` is `day`, `week` or `month`; defaults: a month, alerts at 50, 80 and 100, alert when exceeded, don't stop) |
| `GET /api/v1/ai/calls?orgId=` | The AI call log: organization, feature, run, provider, connection, model, tokens and outcome |

`/api/v1/ai/*` needs `ai:manage` at the organization. The workflow default is the `ai_model` variable: set it like any other variable (see [Workflows](workflows.md#use-variables-and-secrets)).

See the [API reference](https://docs.usehuxley.io/api/reference/) for the full schemas.
