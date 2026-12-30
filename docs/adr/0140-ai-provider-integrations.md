# ADR-140: AI providers are integrations; models are chosen per step, by variable, or in Settings

- **Status:** Accepted
- **Date:** 2026-12-23
- **Supersedes:** the provider storage of [ADR-031](0031-ai-providers-bring-your-own-key.md) (one provider row per organization and use). Its wire formats, refusal fallback, budgets, call log and egress rules stay.

## Context

Today each organization can set one **AI provider** and one **embeddings provider** in **Settings → AI** (`ai_providers`, ADR-031): a vendor, a model, an API key sealed with the organization's data key, and a monthly token budget. Everything that uses AI takes the nearest provider at or above its organization: the `ai.prompt`, `ai.classify` and `ai.extract` steps (and `core.expense.read_receipt`), the assistant, Explain with AI on runs, the advisory dashboard's summaries, and the embeddings jobs and searches for tickets and knowledge articles. A step can only change the model, and only within that one provider.

The product owner asked (sc-241) for:

1. AI providers added as **integrations**, so an MSP can have several (Anthropic for chat, OpenAI for embeddings, a self-hosted model for a sensitive client) side by side.
2. Workflow AI steps that **choose the integration and the model**.
3. The **default integration and model held in a variable**, so changing models as they change is one edit, not an edit of every workflow.
4. **Settings → AI** keeps the choice for AI the platform uses without a workflow (assistant, embeddings, …), but as a pick of a configured integration and model, with separate chat and embedding choices.

The MCP servers work (ADR-137) set the pattern for a "special" integration: a small document instead of an OpenAPI spec, a distinct `source_format`, no actions, and everything else (connections, sealing, OAuth, sharing down the tree, versions, packs, Git sync, the Integrations page) unchanged.

The design doc (§10.1) already says keys are stored as encrypted connections and the model is set per feature; this ADR makes that true.

## Decision

### 1. An AI provider is an integration (`source_format: ai`)

An AI provider is an **integration** whose source document is an AI provider document. Its versions carry `source_format: ai`, and its `Definition` gains one optional field, `ai` (the provider's kind and models, below). It has one server (the API's base URL), one auth scheme chosen by its kind, and **no actions**: `integration.action` can't call it and the action picker doesn't list it. Its **connections** hold the API key, sealed with the organization's data key like every connection, never shown again, shareable with the organizations below or set per client.

```yaml
ai:
  provider: anthropic            # see the table below
  title: Anthropic
  url: https://api.anthropic.com # optional where the provider has a default
  models:                        # optional: models to offer besides those listed by the API
    - { id: claude-haiku-5-5, use: chat, label: Haiku (fast) }
  default_model: claude-opus-5-5           # optional
  default_embedding_model: null            # optional
```

**Providers that ship**, all on the wire code `huxley-ai` already has:

| `provider` | Chat | Embeddings | Auth (the connection's secret) | Default base URL | Model list |
|---|---|---|---|---|---|
| `anthropic` | yes | no | API key, `x-api-key` header | `https://api.anthropic.com` | `GET /v1/models` |
| `openai` | yes | yes | API key, `Authorization: Bearer` | `https://api.openai.com` | `GET /v1/models` |
| `azure_openai` | yes | yes | API key, `api-key` header | none (the resource's URL) | the document's `models` (deployment names) |
| `gemini` | yes | yes | API key, `Authorization: Bearer` | `https://generativelanguage.googleapis.com/v1beta/openai` | `GET /models` |
| `voyage` | no | yes | API key, `Authorization: Bearer` | `https://api.voyageai.com` | the document's `models` |
| `bedrock` | yes | yes | AWS access key, requests signed (SigV4); a Bedrock API key (bearer); or the server's AWS role, optionally assuming a role | `https://bedrock-runtime.<region>.amazonaws.com` | `GET /foundation-models` and `GET /inference-profiles` on `bedrock.<region>.amazonaws.com` |
| `openai_compatible` | yes | yes | Bearer token, or none | none (required) | `GET /models` |

- **OpenAI-compatible** covers self-hosted and third-party servers that speak Chat Completions: Ollama (`http://host:11434/v1`), vLLM, LM Studio, LiteLLM, OpenRouter, Mistral, Groq and the like. The key is optional, since a local Ollama has none.
- **Google Gemini** ships because Google serves an OpenAI-compatible endpoint (chat, JSON-schema output, tools and embeddings), so it costs a preset, not new wire code. It's its own kind so the form needs only a key and Settings can name it.
- **Azure OpenAI**: the model *is* the deployment's name (Azure routes by deployment). The `deployment` field of ADR-031 goes away; the migration uses the old deployment name as the model.
- **Amazon Bedrock** (amended, sc-286): calls go to the **Converse API** (`POST /model/{modelId}/converse`), which takes one message format for every model Bedrock hosts. The document names the AWS **region** (`ai.region`, or a runtime URL that names it, such as a FIPS or VPC endpoint); the URL defaults to `https://bedrock-runtime.<region>.amazonaws.com`.
  - **Credentials** are an IAM access key, held in the connection like any key: its auth scheme is HTTP basic, with the **access key ID** as the `username` setting and the **secret access key** as the `password` secret (the UI labels them so). Huxley never sends them: each request is signed with AWS Signature Version 4 for the region and the `bedrock` service, by the `aws-sigv4` crate (Apache-2.0, already in the tree through the KMS client). Calls still go through the engine's egress client.
  - **More credentials** (amended, sc-298). Bedrock integrations have a second auth scheme, `api_key` (HTTP bearer), for **Bedrock API keys**. They're sent as `Authorization: Bearer` and not signed. A Bedrock connection with **no auth scheme** means **the server's own AWS role**. Either a Bedrock connection with an access key or one with the server's role may name a **role to assume**: plain settings `role_arn` and `external_id`. Those are the AI provider's own connection settings (`Provider::connection_settings`), allowed beside any scheme or none, with the ARN's shape checked. Huxley then calls STS `AssumeRole` (`sts.<region>.amazonaws.com`, signed for `sts`, through the egress client, session name `huxley-<connection id>`, one hour). It signs Bedrock calls with the temporary key and its session token. Temporary credentials are cached in memory per process (`huxley-ai/src/aws.rs`): keyed by a hash of the connection, its source credentials and the role, and renewed five minutes before they expire. They're never logged (`Debug` leaves secrets out). Stored temporary keys still aren't offered, because they'd expire.
  - **The server's own role** is off unless the operator sets `engine.ai.aws.server_role`. With it on, any administrator who can add a connection could spend from the server's AWS account, so only connections **owned by an MSP (provider) organization** may use it. Clients reach it through shared connections. Credentials come in the AWS SDKs' order: EKS IRSA (`AWS_WEB_IDENTITY_TOKEN_FILE` and `AWS_ROLE_ARN`, STS `AssumeRoleWithWebIdentity`), an ECS task role (`AWS_CONTAINER_CREDENTIALS_RELATIVE_URI` on `169.254.170.2`) or EKS Pod Identity (`AWS_CONTAINER_CREDENTIALS_FULL_URI`, only the ECS or Pod Identity addresses or loopback, with `AWS_CONTAINER_AUTHORIZATION_TOKEN[_FILE]`), then the EC2 instance profile through **IMDSv2** (a `PUT` for a session token first). The metadata addresses are link-local, and the egress policy keeps blocking them for workflows. They're reached by a separate client that has no proxy, follows no redirects, has 3-second timeouts and is only given those fixed addresses. That's a deliberate allow for this one use, not a hole in the policy. Static `AWS_ACCESS_KEY_ID` environment credentials aren't used, so the server's own keys, such as the KMS client's, aren't handed to connections. The code is small and hand-written, not `aws-config`, for the same reasons as the event stream decoder: the egress client for STS, and no general credential chain.
  - **Structured output** is a forced tool call (one tool, `answer`, whose input schema is the schema asked for, with `toolChoice` set to it), which every Bedrock model with tool use supports. Tools and multi-turn chat use Converse's `toolConfig`, `toolUse` and `toolResult` blocks; the assistant's message is sent back as it came.
  - **Models**: the control plane's foundation models that answer on demand, and its inference profiles (newer models, such as Claude's, are called only through a cross-region profile like `us.anthropic.…`). Model ids and ARNs go in the path percent-encoded.
  - **Embeddings** (amended, sc-298) go through `InvokeModel` (`POST /model/{modelId}/invoke`), whose body is each model family's own. Huxley knows two families, told apart by the model id (so inference profiles and ARNs work too): **Amazon Titan** embeddings (`amazon.titan-embed-…`: one text per call, `{"inputText"}`, cut to 50,000 characters; tokens from `inputTextTokenCount`) and **Cohere Embed** (`cohere.embed-…`: every text in one call, `{"texts", "input_type": "search_document" | "search_query", "truncate": "END", "embedding_types": ["float"]}`, v3 texts cut to its 2,048 characters; tokens from the `x-amzn-bedrock-input-token-count` header). The default is `amazon.titan-embed-text-v2:0`. Other families (Nova multimodal, TwelveLabs) are refused with a message naming the two, and the model list offers only embeddings models of known families.
  - **Streaming** (amended, sc-298): a streamed turn calls `ConverseStream` (`POST /model/{modelId}/converse-stream`, same body). Its response is AWS's binary event stream (`application/vnd.amazon.eventstream`): length-prefixed messages with typed headers and a CRC-32 over the prelude and over the whole message. Huxley reads it with a small decoder (`huxley-ai/src/eventstream.rs`, `crc32fast`; tested with the event stream suite's `empty_message` and `payload_no_headers` vectors and corrupted copies) rather than the AWS SDK. As for the other providers, the events (`contentBlockStart`/`Delta`/`Stop` with text, tool input JSON in pieces and reasoning text and signatures, `messageStop`, `metadata` with usage) are folded back into the body `Converse` returns and read by the same code. An `exception` message ends the turn with the provider error it names (throttling is retryable). Streaming needs `bedrock:InvokeModelWithResponseStream`.
- OAuth sign-in (for example Azure OpenAI with Entra ID) isn't offered for AI providers yet; keys only.

**Add AI Provider** on the Integrations page asks for the provider, a name, the base URL where needed, and optionally the API key; it writes the document, creates the integration (`POST /api/v1/integrations/ai`, `integration:manage`) and, when a key is given, its first connection (shared with the organizations below by default, `connection:manage`). People who prefer files can import the document like a spec, and packs and Git sync carry it like any integration (the key never travels; it stays in the connection).

The Integrations page lists them with kind **AI provider**. An AI provider's page shows its **Models** where an API's shows actions.

**Models.** Model ids are free text everywhere, because providers add models faster than Huxley ships. To make picking easy:

- The models a connection can use are fetched from the provider's list endpoint (where it has one) and **cached per connection** in `ai_model_lists`, with when they were fetched. Each is marked `chat` or `embeddings` (by the provider's metadata, or by name for OpenAI-style lists: `embed` in the id means embeddings). The cache is for people: runs never read it, so a stale list can't break a run.
- The document's `models` are offered too (and are the only list for Azure and Voyage).
- `GET /api/v1/integrations/ai/providers?orgId=&use=` lists the AI providers an organization can use (the nearest integration with each key, as for actions and MCP servers) with their capabilities and usable connections. `GET /api/v1/integrations/ai/models?orgId=&integration=&connection=&refresh=` returns the cached models for the connection a step would use; `refresh` fetches them, which calls the provider with the connection's key and needs `workflow:write` or `ai:manage` there.

### 2. AI model choices, and the `ai_model` variable

An **AI model choice** says which integration, which connection and which model:

```json
{ "integration": "anthropic", "connection": "msp-key", "model": "claude-opus-5-5" }
```

`integration` is an integration key (the nearest with that key, at or above the organization using it, as for `integration.action`). `connection` is optional: without it, the nearest connection to that integration the organization may use (its own, then shared ones above), so a client with its own connection automatically uses its own key. `model` is optional: without it, the integration's `default_model` (or `default_embedding_model`).

**Variables get a new type, `AI model`** (`ai_model`), whose value is a choice as above, checked when it's set (an object with `integration` and optionally `connection` and `model`, all strings; `integration` must be an AI provider at or above the variable's organization). Variables keep everything they have: inherited down the organization tree, overridden per client, lockable, shown as `vars.<key>` to expressions (the object), listed under **Used by**.

**`ai_model` is the well-known default.** A workflow AI step that doesn't say which integration or model to use takes the `ai_model` variable in effect at the run's organization. So the MSP sets `ai_model` once at its root; a client that must use its own provider gets an override; and when a better model comes out, one edit of the variable moves every workflow (including the built-in AI packs, which never name a model). Any other `ai_model`-typed variable is a named choice workflows can share, for example `ai_fast` for cheap classification.

### 3. Steps choose the integration and model

`ai.prompt`, `ai.classify`, `ai.extract` and `core.expense.read_receipt` gain two optional fields beside `model`:

```yaml
- id: kind
  type: ai.classify
  with:
    text: "{{ trigger.body.text }}"
    labels: [billing, outage, other]
    integration: openai        # optional, fixed: an AI provider's key
    connection: acme-openai    # optional, fixed: a connection key
    model: gpt-5-mini          # optional; may be an expression
```

What a step uses, in order:

1. **`model` is an AI model choice** (it renders to an object, typically `model: "{{ vars.ai_fast }}"`): that choice, whole.
2. **`integration` is given**: that integration, the given `connection` (or the nearest usable), and `model` (or the integration's default model).
3. **Otherwise** the `ai_model` variable at the run's organization, with the step's `model` and `connection` (if given) replacing the variable's.
4. None of these: the step fails with `kind: ai` and says to set the `ai_model` variable or pick an integration.

`integration` and `connection` are fixed (not expressions), as for `integration.action`, so publishing can check the integration exists, is an AI provider and can chat; `model` stays an expression so a variable can supply it. A step's output still reports the `model` that answered, and now the `integration` too. Test runs mock AI steps as before.

In the editor, the AI steps' panel has an **AI Model** section: **Use** (**Default model (ai_model variable)**, **A model variable** with a picker of `ai_model`-typed variables, or **Choose an integration**), then the integration, connection and model pickers (model: a combo box of listed models with **Refresh**, free text allowed). The Variables page edits an `AI model` variable with the same pickers.

### 4. Settings → AI: what the platform uses without a workflow

AI that runs without a workflow takes its choice from **Settings → AI**, per organization, inherited down the tree like before (`ai_settings`, one row per organization and use):

| Use | Used by | When none is set at the organization or above |
|---|---|---|
| **Chat** | the assistant, Explain with AI on runs, the advisory dashboard's summaries, and any other platform feature that asks AI without a workflow | the `ai_model` variable in effect there |
| **Embeddings** | search by meaning, similar tickets, the ticket and knowledge embedding jobs | none: search by meaning is off |

Each is an AI model choice (integration, optional connection, model) picked from configured AI providers that have the capability. The chat fallback to `ai_model` means a new install sets up AI with one choice; an MSP that wants, say, the assistant on a stronger model than its workflows sets Chat explicitly. Settings → AI also shows (and can edit) the **Workflow Default** (`ai_model` at the organization), so the three choices sit together, with links to the variable and the integrations.

Changing the embeddings choice's model re-embeds what it serves, as today (the jobs compare the model they embedded with against the choice in effect).

### 5. Budgets, usage and permissions

- **Budgets move to connections.** A connection to an AI provider can have a **monthly token budget** (`ai_budgets`, set in Settings → AI, `ai:manage`), counted across every organization and feature that calls through it, as ADR-031's per-provider budget was across the organizations using the provider. A call once it's spent fails without being sent (`over_budget`).
  - **Alerts** (amended, sc-312). A budget alerts at percentages of itself (`alert_percents`, default 50, 80 and 100) and, with `alert_exceeded`, when use goes over it. Alerts are notifications (kind `ai.budget_alert`) to the people holding `ai:manage` at the connection's organization, and an outbox event `ai.budget_alert` for workflows. They're checked after each call that used tokens, in the transaction that logs it; `ai_budget_alerts` (primary key: connection, month, level) makes each level alert once a month, and a call that passes several levels sends one alert, for the highest. Changing the budget's size clears the month's alerts for other sizes. **Stopping is now a choice** (`stop_at_budget`): a budget that doesn't stop only alerts, so calls go on past it. New budgets don't stop unless asked; budgets from before kept stopping. The period stays the UTC calendar month.
  - **Periods** (amended, sc-328). A budget is per `day`, `week` or calendar `month` (`ai_budgets.period`, default `month`; the column is now `token_budget`), in the time zone of the connection's organization (`general.timezone`, else UTC). Weeks start on Monday: Huxley has no week-start setting. A period starts at local midnight (jiff's start of day, so a time-zone change that skips midnight starts it at the first moment there is). Alerts are once per level per period (`ai_budget_alerts` key: connection, period, its first local day, level); changing the size or the period clears them.
- **The call log** (`ai_calls`) records the integration and connection with each call, besides the organization, feature, run, model, tokens and outcome. Settings → AI's **Recent AI Calls** shows the provider and connection.
- **Permissions:** no new ones. Adding an AI provider is `integration:manage`; its connections (keys) are `connection:manage`; Settings → AI choices and budgets are `ai:manage`; `ai_model` variables are `variable:manage`; a workflow's AI steps are published like any step (`workflow:publish`), and a run can only use connections its organization may use. The assistant still needs `ai:use`. Secrets and values derived from them are still never sent to a provider, and the trust-AI rules (ADR-095) are unchanged.
- **Egress:** AI calls and model listing go through the engine's egress client and policy, as before.

### 6. Moving existing settings

No settings are lost when an instance upgrades. On startup after migration 356, the API converts every `ai_providers` row (once; each row is deleted as it's converted, in the same transaction):

1. **The integration**: an AI provider integration at the row's organization, key and name from its kind (`anthropic` "Anthropic", `openai` "OpenAI", `azure-openai`, `openai-compatible`, `voyage`), with its base URL. When the organization or one above already has a converted integration with the same key and the same document, that one is used; when the key is taken by something else, a suffix is added (`anthropic-2`).
2. **The connection**: at the row's organization, holding its key (decrypted and sealed again as connection secrets), **shared** with the organizations below, since a provider served everything below it. Its budget becomes the connection's budget.
3. **The choices**: for a chat provider, the `ai_model` variable at that organization (integration, connection, model) and Settings → AI's Chat; for an embeddings provider, Settings → AI's Embeddings.
4. **The call log**: past calls are pointed at the new connection, so this month's usage still counts against the budget.

Then `/api/v1/ai/provider` goes away (no shims before 1.0) in favour of `/api/v1/ai/settings`, `/api/v1/ai/budgets` and `/api/v1/ai/test`; the empty `ai_providers` table is dropped in a later migration.

**Amended (sc-286):** migration 388 drops `ai_providers` and `ai_calls.provider_id`, and the startup conversion is removed. An instance upgrading from before migration 356 must start a build between 356 and 387 once first, or set its AI providers up again.

## Consequences

- An MSP can run several AI providers at once and choose per workflow, per step or per client, and moves every default workflow to a new model with one variable edit.
- AI keys get everything connections have: sharing down the tree, per-client keys, versions, packs and Git sync of the provider (not the key), the Integrations page's health and "used by".
- Platform features and workflows can use different models, but don't have to: Chat falls back to `ai_model`.
- Budgets are per key (connection) rather than per settings row; an organization that wants a separate budget gets its own connection.
- `huxley-ai` depends on `huxley-integrations` to resolve connections.
- Follow-ups: OAuth (Entra ID) for Azure OpenAI; per-feature choices in Settings (for example a cheaper model for Explain with AI); an `ai.embed` step if workflows need embeddings.

## Implementation

Stacked PRs: this ADR; provider integrations and the runtime (documents, Add AI Provider, model lists, `ai_budgets`, calls through connections); steps, the `ai_model` variable type and the editor; Settings → AI, the conversion of existing settings, and the docs.
