# Releasing @usehuxley/sdk

The SDK is published to npm only by the **Publish SDK** workflow ([`.github/workflows/sdk-publish.yml`](../../.github/workflows/sdk-publish.yml)), which runs only when started by hand. `npm publish` or `pnpm publish` anywhere else stops at the `prepublishOnly` guard (`scripts/publish-guard.ts`).

## How the package is built

- `pnpm --filter @usehuxley/sdk pack` runs `build` (`tsc -p tsconfig.build.json`: JavaScript, `.d.ts` and source maps in `dist/`), then packs the tarball. pnpm rewrites any `workspace:` ranges and drops the lifecycle scripts in the packed `package.json`.
- In the repository, `exports` and `bin` point at `src/` so the workspace (tests, `examples/sdk`) runs the TypeScript directly with no build. `publishConfig` swaps them for `dist/` in the packed `package.json`; Node won't strip types from files under `node_modules`, so the published package must be JavaScript.
- `files` ships `dist/` and `src/` (for the source maps), plus the README and LICENSE; `yaml` is the only runtime dependency. The tarball is about 110 kB.
- The **SDK package** workflow ([`sdk-package.yml`](../../.github/workflows/sdk-package.yml)) runs on pull requests that touch `packages/sdk`, `schemas/hwf` (the types are generated from it), `examples/sdk`, the lockfile or the SDK workflows. It packs the tarball and:
  - `scripts/lint-package.sh`: [publint](https://publint.dev), [arethetypeswrong](https://arethetypeswrong.github.io) (ESM-only profile), no tests, fixtures, configs or env files, every source map's sources packed, under 1 MB;
  - checks the packed `package.json` isn't private and has no `workspace:` ranges;
  - `scripts/smoke-test.sh`: installs the tarball into a project outside the repository, type-checks a workflow against the published types, builds it with `huxley-sdk` and imports the package from JavaScript;
  - `npm publish --dry-run` on the tarball and `pnpm publish --dry-run`.

## Versions

Independent semver, starting at 0.1.0 (see [Versions](../../docs/sdk.md#versions) in the SDK guide). Bump `version` in `package.json` in a pull request, with an entry in [`CHANGELOG.md`](CHANGELOG.md) that says which commit of `main` the release's types come from. A prerelease version (`0.2.0-rc.1`) is published with the `next` dist-tag, anything else with `latest`. The workflow refuses a version that's already on npm.

## Publishing a version

1. Merge the version bump to `main`.
2. Dry run: **Actions → Publish SDK → Run workflow**, branch `main`, **version** set to the version in `package.json`, **dry run** left ticked. It builds, tests, lints and packs the package and shows the tarball listing and the `publish --dry-run` output. Nothing is published. (Dry runs also work from other branches.)
3. Publish: run it again with **dry run** unticked. The `publish` job runs only on `main`, waits for a reviewer on the `npm` environment, then publishes the tarball the first job tested, with provenance.

## One-time setup

### GitHub

- **Settings → Environments → New environment** `npm`:
  - **Required reviewers:** the maintainers who approve releases. Tick **Prevent self-review** if more than one person can approve.
  - **Deployment branches and tags:** **Selected branches and tags**, then add the branch rule `main`.

### npm: the first publish

npm configures trusted publishing per package, and only for a package that already exists, so the first publish uses a short-lived token:

1. On npmjs.com, check you're an owner of the `usehuxley` organization (or in a team with write access to new packages), with two-factor authentication on.
2. **Avatar → Access Tokens → Generate New Token → Granular Access Token:**
   - **Expiration:** 7 days.
   - **Packages and scopes:** Read and write, scoped to `@usehuxley` (the organization).
   - **Organizations:** no access.
   - **Bypass two-factor authentication:** on (CI can't answer an OTP prompt).
3. On GitHub, **Settings → Environments → npm → Environment secrets → Add secret** `NPM_TOKEN` (on the environment, not the repository).
4. Run the workflow with **dry run** unticked and approve it.

### npm: switch to trusted publishing

1. **npmjs.com → @usehuxley/sdk → Settings → Trusted publishing → GitHub Actions** (the fields are case-sensitive):
   - **Organization or user:** `usehuxley`
   - **Repository:** `huxley`
   - **Workflow filename:** `sdk-publish.yml`
   - **Environment name:** `npm`
   - **Allowed actions:** `npm publish`
2. Publish the next version within 2 days: npm drops a new trusted publisher configuration that hasn't published in that time (delete it and add it again if that happens).
3. Delete the `NPM_TOKEN` environment secret and revoke the token on npmjs.com.
4. **npmjs.com → @usehuxley/sdk → Settings → Publishing access:** "Require two-factor authentication and disallow tokens". Trusted publishing keeps working.

With the secret gone the workflow uses trusted publishing only; with it present, npm still tries trusted publishing first. Provenance needs the repository to be public; npm adds it automatically under trusted publishing.
