# Huxley workflows in TypeScript

A starting point for a repository of workflows written with `@usehuxley/sdk`. It holds the built-in timesheet reminders pack, rewritten with the SDK; a test checks they compile to exactly the pack's YAML.

**Install the SDK.** Inside the Huxley repository, `pnpm install` links it (`workspace:*`). In a copy of this folder elsewhere, first delete the `@usehuxley/sdk` line from `package.json` (npm doesn't understand `workspace:*`), then pack the SDK from a checkout of the Huxley repository and install the file:

```sh
pnpm --filter @usehuxley/sdk pack --pack-destination ~/huxley-sdk    # in the Huxley repository
npm install --save-dev ~/huxley-sdk/usehuxley-sdk-0.1.0.tgz          # in your copy
```

> **Not on npm yet.** `@usehuxley/sdk` hasn't been published. Once it is, `npm install --save-dev @usehuxley/sdk` replaces the two commands above.

Then:

```sh
npm install
huxley workflows codegen --out integrations.ts   # types for your integrations (commit it)
npm run check                                    # type-check
npx huxley-sdk build . --out dist                # TypeScript → HWF JSON
huxley workflows validate dist
huxley workflows push dist --publish
```

- **Layout:** one workflow per `*.workflow.ts` (its default export), forms in `*.form.ts`. Folders become workflow folders in Huxley.
- **CI:** copy `github-actions.yml` to `.github/workflows/huxley.yml`. Pull requests build, validate, test and diff; pushes to `main` publish.
- **Docs:** [TypeScript SDK](../../docs/sdk.md).
