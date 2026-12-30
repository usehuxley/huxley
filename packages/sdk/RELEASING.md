# Releasing @usehuxley/sdk

The SDK is staged on npm only by the **Publish SDK** workflow, and goes live when a maintainer approves it on npm with 2FA. The workflow is ([`.github/workflows/sdk-publish.yml`](../../.github/workflows/sdk-publish.yml)), which runs only when started by hand. `npm publish` or `pnpm publish` anywhere else stops at the `prepublishOnly` guard (`scripts/publish-guard.ts`).

## How the package is built

- `pnpm --filter @usehuxley/sdk pack` runs `build` (`tsc -p tsconfig.build.json`: JavaScript, `.d.ts` and source maps in `dist/`), then packs the tarball. pnpm rewrites any `workspace:` ranges and drops the lifecycle scripts in the packed `package.json`.
- In the repository, `exports` and `bin` point at `src/` so the workspace (tests, `examples/sdk`) runs the TypeScript directly with no build. `publishConfig` swaps them for `dist/` in the packed `package.json`; Node won't strip types from files under `node_modules`, so the published package must be JavaScript.
- `files` ships `dist/` and `src/` (for the source maps), plus the README and LICENSE; `yaml` is the only runtime dependency. The tarball is about 110 kB.
- The **SDK package** workflow ([`sdk-package.yml`](../../.github/workflows/sdk-package.yml)) runs on pull requests that touch `packages/sdk`, `schemas/hwf` (the types are generated from it), `examples/sdk`, the lockfile or the SDK workflows. It packs the tarball and:
  - `scripts/lint-package.sh`: [publint](https://publint.dev), [arethetypeswrong](https://arethetypeswrong.github.io) (ESM-only profile), no tests, fixtures, configs or env files, every source map's sources packed, under 1 MB;
  - checks the packed `package.json` isn't private and has no `workspace:` ranges;
  - `scripts/smoke-test.sh`: installs the tarball into a project outside the repository, type-checks a workflow against the published types, builds it with `huxley-sdk` and imports the package from JavaScript;
  - `npm stage publish --dry-run` on the tarball (skipped while the version is already on npm, which npm's dry run refuses) and `pnpm publish --dry-run`.

## Versions

Independent semver, starting at 0.1.0 (see [Versions](../../docs/sdk.md#versions) in the SDK guide). Bump `version` in `package.json` in a pull request, with an entry in [`CHANGELOG.md`](CHANGELOG.md) that says which commit of `main` the release's types come from. A prerelease version (`0.2.0-rc.1`) is published with the `next` dist-tag, anything else with `latest`. The workflow refuses a version that's already on npm, and npm refuses one that's already staged.

## Publishing a version

1. Merge the version bump to `main`.
2. Dry run: **Actions → Publish SDK → Run workflow**, branch `main`, **version** set to the version in `package.json`, **dry run** left ticked. It builds, tests, lints and packs the package and shows the tarball listing and the `stage publish --dry-run` output. Nothing is staged. (Dry runs also work from other branches.)
3. Stage: run it again with **dry run** unticked. The `publish` job runs only on `main`, waits for a reviewer on the `npm` environment, then stages the tarball the first job tested with `npm stage publish`, with provenance. A staged version isn't public, and its version number is taken.
4. Approve: on npmjs.com, **@usehuxley/sdk → Staged Packages → Approve**, or `npm stage list @usehuxley/sdk` and `npm stage approve <stage-id>`. Both ask for 2FA. The version goes live with the dist-tag it was staged with. To drop a staged version instead, use **Reject** or `npm stage reject <stage-id>`. The tag can't be changed on a staged version: reject it and stage it again.

## One-time setup

### GitHub

- **Settings → Environments → New environment** `npm`:
  - **Required reviewers:** the maintainers who approve releases. Tick **Prevent self-review** if more than one person can approve.
  - **Deployment branches and tags:** **Selected branches and tags**, then add the branch rule `main`.

### npm

The package exists (0.1.0 was published with a short-lived token, before trusted publishing could be set up).

1. **npmjs.com → @usehuxley/sdk → Settings → Trusted publishing → GitHub Actions** (the fields are case-sensitive):
   - **Organization or user:** `usehuxley`
   - **Repository:** `huxley`
   - **Workflow filename:** `sdk-publish.yml`
   - **Environment name:** `npm`
   - **Allowed actions:** leave `npm publish` and `npm dist-tag` unticked. `npm stage publish` is always allowed, and it's all the workflow does.
2. A new trusted publisher must be used within 2 days, or npm drops it (delete it and add it again if that happens).
3. **npmjs.com → @usehuxley/sdk → Settings → Publishing access:** "Require two-factor authentication and disallow tokens". Trusted publishing keeps working.

Existing trusted publishers can't be edited: delete one and add it again to change it. Staging needs npm 11.15.0 or later (the workflow checks). The OIDC token CI gets can only stage, never approve. Provenance needs the repository to be public.
