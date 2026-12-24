# Releasing @usehuxley/sdk

The SDK is published to npm only by the **Publish SDK** workflow ([`.github/workflows/sdk-publish.yml`](../../.github/workflows/sdk-publish.yml)). `npm publish` or `pnpm publish` anywhere else stops at the `prepublishOnly` guard (`scripts/publish-guard.ts`).

## How the package is built

- `pnpm --filter @usehuxley/sdk pack` runs `build` (`tsc -p tsconfig.build.json`: JavaScript, `.d.ts` and source maps in `dist/`), then packs the tarball.
- In the repository, `exports` and `bin` point at `src/` so the workspace (tests, `examples/sdk`) runs the TypeScript directly with no build. `publishConfig` swaps them for `dist/` in the packed `package.json`; Node won't strip types from files under `node_modules`, so the published package must be JavaScript.
- `files` ships `dist/` and `src/` (for the source maps); `yaml` is the only runtime dependency.
- CI (`sdk-package` in `ci.yml`) packs it and runs `scripts/smoke-test.sh`, which installs the tarball into a project outside the repository, type-checks a workflow against the published types, builds it with `huxley-sdk` and imports the package from JavaScript.

## Versions

Independent semver, starting at 0.1.0 (see [Versions](../../docs/sdk.md#versions) in the SDK guide). Bump `version` in `package.json` in a pull request; the workflow publishes whatever version is on the branch or tag it runs from, and refuses a version that's already on npm.

## Publishing a version

1. Merge the version bump to `main`.
2. Dry run: **Actions → Publish SDK → Run workflow** on `main`, leaving **publish** off. Check the tarball listing and the `npm publish --dry-run` output.
3. Publish: run it again with **publish** on, or push the tag `sdk-v<version>` (for example `sdk-v0.1.0`). The `publish` job waits for a reviewer on the `npm` environment, then publishes the tarball the first job tested, with provenance.

## One-time setup

### GitHub

- **Settings → Environments → New environment** `npm`:
  - **Required reviewers:** the maintainers who approve releases. Tick **Prevent self-review** if more than one person can approve.
  - **Deployment branches and tags:** selected branches and tags; add the branch `main` and the tag pattern `sdk-v*`.
- Optionally, **Settings → Rules → Rulesets**: a tag ruleset on `sdk-v*` so only maintainers can create those tags.

### npm: the first publish

npm configures trusted publishing per package, so it can't be set up until `@usehuxley/sdk` exists. The first publish uses a token:

1. On npmjs.com, in the `usehuxley` organization, check you're an owner (or a member of a team with write access to new packages).
2. **Avatar → Access Tokens → Generate New Token → Granular Access Token:**
   - **Expiration:** 7 days.
   - **Packages and scopes:** Read and write, scoped to `@usehuxley` (the organization).
   - **Organizations:** no access.
   - **Bypass two-factor authentication:** on (CI can't answer an OTP prompt).
3. On GitHub, add it to the `npm` environment (not the repository) as the secret `NPM_TOKEN`.
4. Run the workflow with **publish** on and approve it.

### npm: switch to trusted publishing

1. **npmjs.com → @usehuxley/sdk → Settings → Trusted publishing → GitHub Actions:**
   - **Organization or user:** `usehuxley`
   - **Repository:** `huxley`
   - **Workflow filename:** `sdk-publish.yml`
   - **Environment name:** `npm`
   - **Allowed actions:** `npm publish`
2. Publish the next version within 2 days (npm drops a trusted publisher configuration that's never used in that time).
3. Delete the `NPM_TOKEN` secret and revoke the token on npmjs.com.
4. **Settings → Publishing access:** "Require two-factor authentication and disallow tokens". Trusted publishing keeps working.

With the secret gone the workflow uses trusted publishing only; with it present, npm still tries trusted publishing first.
