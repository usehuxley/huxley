# @usehuxley/sdk

Write [Huxley](https://usehuxley.io) workflows in TypeScript, with autocomplete and type checking. They compile to HWF (`usehuxley.io/v1`), the same format the visual editor saves, so they run the same way and open on the canvas.

## Install

Node.js 24 or later runs your `*.workflow.ts` files directly, so there's no bundler.

```sh
npm install --save-dev @usehuxley/sdk typescript
```

> Not on npm yet? Until the first release, pack it from a checkout of the [Huxley repository](https://github.com/usehuxley/huxley): `pnpm install && pnpm --filter @usehuxley/sdk pack`, then `npm install --save-dev /path/to/usehuxley-sdk-0.1.0.tgz`.

## Write a workflow

```ts
// greet.workflow.ts
import { defineInputs, input, ref, step, text, trigger, workflow } from '@usehuxley/sdk';

const inputs = defineInputs({ name: input.string({ title: 'Who to greet' }) });

export default workflow({
	key: 'greet',
	name: 'Greet someone',
	triggers: [trigger.manual()],
	inputs: inputs.schema,
	steps: [step('say', 'transform', { output: text`Hello, ${inputs.refs.name}` })],
	outputs: { line: ref.steps.say.output }
});
```

## Build and publish

```sh
npx huxley-sdk build . --out dist      # TypeScript → HWF JSON (dist/greet.json)
huxley workflows validate dist         # check them, without a server
huxley workflows push dist --publish   # save and publish them to Huxley
```

`huxley` is Huxley's command-line tool. Forms go in `*.form.ts`; build them with `--forms <dir>`.

## Versions

The SDK has its own version number, separate from Huxley's. Every version writes HWF `usehuxley.io/v1`, which only ever gains fields, so workflows built with an older SDK keep running on newer Huxley servers. A newer SDK can offer step types or fields that an older server doesn't have yet, so use one released no later than your server.

## Docs

- [TypeScript SDK](https://docs.usehuxley.io/sdk): the full guide (steps, references, integrations, forms, CI).
- [Workflows](https://docs.usehuxley.io/workflows): what workflows can do.

MIT licensed.
