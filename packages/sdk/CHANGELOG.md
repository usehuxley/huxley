# Changelog

Each release says which Huxley code its types come from. The step types, fields and checks come from that commit's HWF schema (`schemas/hwf/v1.json`), so an SDK release can write things a Huxley server from before that commit doesn't know yet. Use an SDK release no newer than your server (see [Versions](https://github.com/usehuxley/huxley/blob/main/docs/sdk.md#versions) in the SDK guide).

Huxley has no tagged releases yet, so each entry names the commit of `main` its types come from.

## 0.1.1

Types: the same HWF schema as 0.1.0, from Huxley `main` at [`2ac4d65`](https://github.com/usehuxley/huxley/commit/2ac4d6532826458c6458fa0619e6a0a973b967d2). No step types or fields changed.

- The README installs the SDK from npm. It no longer says to pack it from a checkout of the repository.

## 0.1.0

Types from Huxley `main` at [`2ac4d65`](https://github.com/usehuxley/huxley/commit/2ac4d6532826458c6458fa0619e6a0a973b967d2).

- First release on npm: `workflow()`, `step()`, inputs, triggers, `ref()` and `when()` for writing HWF workflows in TypeScript, the generated HWF types, and the `huxley-sdk` command that builds `.workflow.ts` and `.form.ts` files into HWF JSON.
