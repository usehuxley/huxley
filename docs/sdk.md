# TypeScript SDK

The TypeScript SDK lets developers write Huxley workflows as code, with an editor's autocomplete and type checking, instead of in the visual editor. What you write compiles to the same workflow format the visual editor saves, so the result runs the same way, opens on the canvas, and can be edited there too.

**Who this is for:** developers and automation builders comfortable with TypeScript, Git and the command line. If you build workflows in the browser, you don't need this page: see [Workflows](workflows.md).

**Before you start:**

- Node.js 24 or later. It runs your TypeScript directly, so there's no compile step or bundler.
- The `huxley` command-line tool, for validating, testing and publishing.
- An API token (your profile → **API Tokens**) with **view workflows** (`workflow:read`), **edit workflows** (`workflow:write`) and, to publish, **publish workflows** (`workflow:publish`).
- The SDK package, `@usehuxley/sdk` (see [Install the SDK](#install-the-sdk)).

## How it fits together

Huxley runs workflows written in **HWF**, the Huxley Workflow Format (`usehuxley.io/v1`), a YAML or JSON document. The SDK is a set of TypeScript functions that produce HWF. You write `*.workflow.ts` files, build them to HWF, and publish the result with `huxley workflows push`, just like hand-written HWF files (see [Workflows as code](workflows.md#workflows-as-code)).

HWF `usehuxley.io/v1` is frozen: later changes only add to it (ADR-042). The SDK's types are generated from the published schema, so a workflow that compiles today keeps compiling and running.

## Install the SDK

Once the SDK is published to npm, add it to your project:

```sh
npm install --save-dev @usehuxley/sdk typescript
```

**Until then, use it from the repository.** The package lives in the Huxley repository under [`packages/sdk`](https://github.com/usehuxley/huxley/tree/main/packages/sdk). Pack it from a checkout and install the file:

```sh
git clone https://github.com/usehuxley/huxley && cd huxley
pnpm install
pnpm --filter @usehuxley/sdk pack --pack-destination ~/huxley-sdk   # builds, then writes usehuxley-sdk-<version>.tgz
cd ~/my-workflows
npm install --save-dev ~/huxley-sdk/usehuxley-sdk-0.1.0.tgz typescript
```

That installs exactly what npm will serve, `huxley-sdk` command included. Inside the Huxley repository itself (as in [`examples/sdk`](#example-project)), depend on it as `"@usehuxley/sdk": "workspace:*"` instead.

### Versions

The SDK has its own [semantic version](https://semver.org), starting at 0.1.0. It doesn't follow Huxley's version or the HWF version:

- **HWF stays `usehuxley.io/v1`.** Every SDK version writes it, and v1 only ever gains fields (ADR-042), so a workflow built with an older SDK keeps running on newer servers. A new HWF version would come with a new major SDK version.
- **Before 1.0,** a minor release (0.2.0) can change the SDK's functions in ways that need edits to your code; a patch release (0.1.1) only adds (new step types and fields from the schema) or fixes.
- **From 1.0,** the usual rules: major for breaking changes, minor for additions, patch for fixes.
- **Match your server.** An SDK newer than your Huxley server can offer step types or fields the server doesn't have yet, so use one released no later than your server.

Releases are published by the repository's **Publish SDK** workflow (`.github/workflows/sdk-publish.yml`), with npm provenance, after a maintainer approves. Prereleases (`0.2.0-rc.1`) use the `next` dist-tag: `npm install @usehuxley/sdk@next`.

## Write a workflow

```ts
// greet.workflow.ts
import { defineInputs, input, ref, step, text, trigger, when, workflow } from '@usehuxley/sdk';

const inputs = defineInputs({
	name: input.string({ title: 'Who to greet' }),
	loud: input.boolean({ default: false }).optional()
});

export default workflow({
	key: 'greet',
	name: 'Greet someone',
	triggers: [trigger.manual(), trigger.schedule({ cron: '0 9 * * 1-5', inputs: { name: 'team' } })],
	inputs: inputs.schema,
	steps: [
		step('say', 'transform', { output: text`Hello, ${inputs.refs.name}` }),
		when('shout', inputs.refs.loud, [
			step('tell', 'core.notify', {
				with: { to: 'role:technician', title: ref.steps.say.output, message: 'From the SDK' }
			})
		])
	],
	outputs: { line: ref.steps.say.output }
});
```

## Build and publish

Name files `*.workflow.ts` (one workflow, or a list of them, as the default export) and `*.form.ts`. Then:

```sh
huxley-sdk build src --out dist --forms dist-forms   # TypeScript → HWF JSON
huxley workflows validate dist                       # check them, without a server
huxley workflows test dist                           # fixture tests (*.test.yaml next to them)
huxley workflows push dist --publish                 # save and publish them
```

`huxley workflows build [src] --out dist [--forms dir]` runs the project's `huxley-sdk build` for you, for pipelines that already use the `huxley` command.

- **The output is deterministic:** the same sources always give the same bytes, so builds diff cleanly in Git.
- **Folders:** workflows keep their source folders, so `push` files them into the same [folders](folders.md). Each file is named by its workflow's key, and the same key twice is an error.
- **CI:** [`examples/sdk/github-actions.yml`](https://github.com/usehuxley/huxley/tree/main/examples/sdk) builds, validates, tests and diffs pull requests, and publishes pushes to `main`.

## Example project

[`examples/sdk`](https://github.com/usehuxley/huxley/tree/main/examples/sdk) has the built-in timesheet reminders pack rewritten with the SDK. A test checks that they compile to exactly the pack's YAML. Copy the folder to start a repository of your own, and change its `@usehuxley/sdk` dependency from `workspace:*` to the SDK's version (or, until it's on npm, to the packed file: see [Install the SDK](#install-the-sdk)).

## Reference

### Steps and control flow

- **`step(id, type, fields)`** makes any step. `type` is one of HWF's step types (see the [step reference](workflows.md)), and `fields` is typed for it, so your editor completes and checks them.
- **`graphql(id, target, query, options?)`** makes a `graphql.request` step. `target` is `{ api, connection? }` for a [GraphQL API added under Integrations](integrations.md#add-a-graphql-api) (the URL and credentials come from it) or `{ url }` for any endpoint; the types refuse both at once. `options` takes `variables`, `operation_name`, `headers`, `allow_errors`, `paginate`, `max_pages`, `each_page` and the usual step fields:

  ```ts
  graphql('issue', { api: 'github' }, 'query($n: Int!) { repository(owner: "acme", name: "app") { issue(number: $n) { title } } }', {
    variables: { n: ref.inputs.number }
  });
  ```
- **Control flow:** `when(id, condition, then, otherwise?)` (if), `choose` (switch), `forEach`, `parallel` and `attempt` (try, with `catch` and `finally`).
- **Triggers:** `trigger.manual()`, `trigger.schedule({ cron | interval, inputs? })`, or `trigger.of(type, fields)` for any trigger type, such as `trigger.of('event', { … })`.
- **Inputs:** `defineInputs({ … })` with `input.string | integer | number | boolean | array | object`. Inputs are required unless `.optional()`. It returns the JSON Schema (`.schema`) and a reference to each input (`.refs`).
- **`workflow({ key, name, description?, tags?, triggers?, inputs?, steps, outputs?, onError?, onSuccess?, onCancel?, finally?, settings? })`** returns the HWF document. `onError`, `onSuccess`, `onCancel` and `finally` are the completion handlers (shown on the canvas as **On failure**, **Always** and so on).

### Expressions

Steps read each other's results through `{{ … }}` [expressions](expressions.md). The SDK writes them for you:

| Write | Becomes |
|---|---|
| `ref.steps.fetch.output.body.items[0]` | `{{ steps.fetch.output.body.items[0] }}` |
| `ref.at('person').email` (a loop variable) | `{{ person.email }}` |
| ``text`Hello ${ref.inputs.name}` `` | `Hello {{ inputs.name }}` |
| ``expr`${ref.steps.find.output.people} \| length` `` | `{{ steps.find.output.people \| length }}` |

A reference used as a whole value becomes `{{ path }}`. Inside `expr`, references are bare paths in one expression, and other values are inlined as JSON. Raw `{{ … }}` text works anywhere too.

### Forms

`form({ key, name, description?, fields, actionFor?, portal?, portalCategory? })` makes a [form](forms.md) document (`kind: Form`), written to the `--forms` folder. Fields are `field.text | email | date | choice | choices | number | yesNo`, each with `label`, `help`, `placeholder` and `required`, and `showIf: { field, equals: [...] }` to show a field only for certain answers. `actionFor` offers it as an Action on a `client`, `contact` or `ticket`; `portal` offers it in the client portal.

### Typed integration actions

`huxley workflows codegen` writes TypeScript for the organization's [integration](integrations.md) actions: each action's input and output types, and a builder that makes its `integration.action` step.

```sh
huxley workflows codegen --out integrations.ts   # uses HUXLEY_SERVER, HUXLEY_TOKEN, HUXLEY_ORG
```

```ts
import { msgraph } from './integrations.ts';
import { ref, workflow } from '@usehuxley/sdk';

export default workflow({
	key: 'disable-user',
	name: 'Disable a user',
	steps: [
		msgraph.updateUser(
			'disable',
			{ id: ref.inputs.user, body: { accountEnabled: false } },
			{ connection: 'tenant', retry: { max_attempts: 3 } }
		)
	]
});
```

- **Types:** inputs are checked against the action's parameters and body. Values may also be expressions (a reference, or `{{ … }}`). The output types (`MsgraphListUsersOutput`, …) describe what the action returns.
- **Step options** such as `retry`, `timeout`, `if`, `connection` and `all_pages` go in the third argument.
- **Commit the file**, and run codegen again when integrations change. The types follow the integration versions the organization uses (its own, or the nearest above it).
