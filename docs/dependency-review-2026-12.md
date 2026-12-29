# Dependency Review, December 2026

An internal record of the sc-313 review (2026-12-24): which dependencies were upgraded, which were held back, and why. The docs site leaves this page out.

**Policy used.** A release had to be at least 7 days old, which matches Renovate's `minimumReleaseAge` (now also set in pnpm as `minimumReleaseAge: 10080`). Releases inside a major line were taken. A major was taken only when it needed a small, mechanical change. Licences had to pass `cargo deny check`: MPL-2.0 only for webauthn-rs, CC0 only for tiny-keccak.

## Upgraded

| Area | From | To | PR | Notes |
| --- | --- | --- | --- | --- |
| Rust toolchain | 1.99.1 | 1.100.1 | #634 | `rust-toolchain.toml`, CI, `rust:` images. |
| Workspace MSRV (`rust-version`) | 1.91.1 | 1.100 | #634 | No crate is published. The lockfile already needed 1.94 (sqlx 0.9.1), and the MSRV-aware resolver was holding back the crates below. |
| Semver-compatible crates | — | — | #634 | 134 updates via `cargo update`, including aws-config 1.8 → 1.15, aws-sdk-kms 1.111 → 1.139, kube 5.3, tokio 1.55, rustls 0.23.49, hyper 1.13, tonic 0.14.11, mail-parser 1.0.6, object_store 0.14.3, webauthn-rs 0.6.3 and zip 9.10. |
| public-suffix | 0.1 | 0.2 | #634 | Has to match passkey-client 0.6.1 (test passkey client). |
| jsonschema | 0.63 | 0.67 | #637 | Breaks only the `Containment`/`Satisfiability` reason types, which Huxley doesn't use. |
| quick-xml | 0.41 | 0.43 | #637 | Names, text and attribute values are now `&str`/`Cow<str>`. `Error`'s message is now only its category, so report markup, widget SVG and the `storage.*` XML parser add its source to keep the detail (for example "expected `</b>`, but `</p>` was found"). |
| JS packages inside their major | — | — | #638 | SvelteKit 3.5.3, Svelte 5.61.1, Vite 8.4.4, vite-plugin-svelte 7.3.3, bits-ui 2.24.1, ESLint 10.17, typescript-eslint 8.76, Playwright 1.66.0, Vitest 5.1.2, Prettier 3.10.3, Lucide 1.94, Scalar 1.88.2, CodeMirror patches, pnpm 12.30.1, and others. typescript-eslint 8.76 flagged three unneeded `as never` casts in `apps/web`; they were removed. |
| vite under vitepress (docs site) | 5.4 | 6.4.x (override) | #638 | vitepress 1.6.4, the latest stable release, still asks for vite 5. vite 5 has open dev-server advisories, including a critical RCE when the server is exposed. The docs build and `vitepress dev` both work on vite 6.4. `pnpm audit` now reports nothing (it found 15 before: vite/esbuild under vitepress, plus cross-spawn, minimatch and yaml under ESLint and Vitest). |
| GitHub Actions | — | — | this PR | setup-node 7.2.0, sbom-action 0.24.4, scan-action 7.4.3, cosign-installer 4.1.4, install-action 2.91.3, kubeconform 0.8.0. Everything else was already current. |

`cargo deny check` (advisories, bans, licences, sources) passed before and after. The `RUSTSEC` database had no open advisories for the lockfile.

## Deferred

| Item | Available | Why it waits | Effort |
| --- | --- | --- | --- |
| Rust 1.101 | 1.101.0 (2026-12-22) | Less than 7 days old, and the `rust:1.101` images weren't published yet. Bump after 2026-12-29, the same way as #634, and fix any new clippy lints. | Small |
| serde-saphyr | 3.1 (on 2.2) | 3.0 changes how YAML is read, not only the API. Quoted scalars are always strings (`"16"` no longer fills an integer), `!int`-style tags become local tags, and `null`/`~` handling changes. Every workflow, pack, form, script and snippet document goes through it, so exported documents and packs in the wild could stop loading. It needs a compatibility pass over the HWF/pack corpus and docs, and probably the unreleased `coerce_quoted_scalars` option. | Medium to Large |
| reqwest 0.13 (transitive) | 0.13.5 | Huxley's own crates are on 0.13. 0.12 is only pulled in by oauth2 5 / openidconnect 4 (huxley-sso). Wait for those crates to move. | n/a (upstream) |
| windows-sys | 0.101 (on 0.61, huxley-agent-tpm-win) | windows-rs regenerated the bindings, and there are no per-item release notes. It is only compiled on Windows, so it needs a Windows build to verify. Most transitive users are still on 0.61. | Small to Medium |
| TypeScript 7 | 7.1.2 (on 6.0) | The new native compiler. svelte-check, typescript-eslint and openapi-typescript peer ranges don't cover 7 yet (openapi-typescript still asks for ^5). | Medium, once the tools support it |
| @xyflow/svelte 2 | 2.1.0 (on 1.7) | New major of the library behind the workflow canvas, run graphs and the asset dependency map, with API changes in nodes, edges and events. The canvas is the most interaction-heavy UI in the product and needs an e2e pass. | Medium |
| @noble/post-quantum 0.8 | 0.8.1 (on 0.7) | 0.x minor, so semver-breaking. Used in the browser for hybrid pack signature checks. It should be bumped together with the Rust side's ML-DSA crates and checked against registry signatures. | Small |
| vitepress 2 | 2.0.0-alpha | Still alpha. The vite 6 override covers the advisories until then. | Medium (theme API changes) |
| Script runner images | node 26.15, python 3.14 (on node 26.13.1, python 3.13, pwsh 7.5 / Alpine 3.20) | These are the default runtimes for customers' scripts (`huxley-runners`, `huxley-server` runner flags), so changing them is a product decision. Python 3.14 changes behaviour for user code. The node patch bump is low risk. | Small (needs a decision) |
| Node for building | 24 LTS (CI, `node:24-slim`, distroless nodejs24) | Already the current LTS. No change. | — |
| Helm chart | no chart dependencies | Nothing to update. | — |

## Follow-up (sc-322, 2026-12-29)

The deferred items, checked again once Rust 1.101 was 7 days old. Each upgrade has its own PR.

| Area | From | To | PR | Notes |
| --- | --- | --- | --- | --- |
| Rust toolchain and MSRV | 1.100 | 1.101.0 | #748 | `rust-toolchain.toml`, CI, `rust:1.101` images (on Docker Hub since 2026-12-29), README. `rust-version` follows the toolchain, as in #634. Two new clippy lints were fixed in code: `unnecessary_lazy_evaluations` (engine insights) and `items_after_test_module` (analytics export). The Fuzz job keeps its dated nightly. |
| Workspace manifest cleanup | — | — | #748 | Removed the unused `homepage`/`authors` fields from `workspace.package`. The `huxley-agent` workspace dependency no longer warns: `huxley-engine` has used it as a dev-dependency since ADR-151. |
| windows-sys | 0.61 | 0.101 | #750 | `huxley-agent-tpm-win` and `huxley-agent-netwin`. No code changes. Cross-clippy for `x86_64-pc-windows-msvc` is clean, and the Windows jobs in agent-platforms.yml and agent-packages.yml verify it. 0.101 was already in the lockfile, so there is no new crate. |
| @xyflow/svelte | 1.7.1 | 2.1.0 | #751 | One change: `fitViewOptions.padding` numbers are now pixels, so the run graph's `0.1` became `'5%'`. Colour mode now follows the app's `data-theme`. Canvas, maps and access-map e2e specs pass in both presets. @xyflow/system 1.0.2 is MIT. |

Still waiting:

| Item | Status on 2026-12-29 |
| --- | --- |
| @noble/post-quantum 0.8 | 0.8.1 (2026-12-22). The Rust side's ML-DSA is aws-lc-rs, already on its latest release (1.20.0), so there is no matching Rust release to bump with. 0.8 also needs TypeScript 5.7+ (we're on 6.0), and `verify()` now throws on signatures of the wrong length instead of returning `false`. `huxley-agent-crypto/tests/noble_interop.rs` checks the fixtures made with noble, so a JS-only bump would need new fixtures and that test. |
| serde-saphyr 3 | 3.2.0 (2026-12-25) adds `Options::coerce_quoted_scalars`, the opt-in that reads `"16"` into an integer field. It is 7 days old on 2027-01-01. It still needs the compatibility pass over the HWF/pack corpus and docs. |
| reqwest 0.13 (transitive) | oauth2 5.1.0 and openidconnect 4.1.1 came out today, but both still depend on reqwest ^0.12, so we keep waiting. |
| TypeScript 7 | svelte-check 4.8.2 now accepts `^7.1.0`. typescript-eslint 8.79.0 still asks for `<6.1.0`, and openapi-typescript 7.13.0 for `^5.x`, so it still waits on typescript-eslint. |
| vitepress 2 | Still `2.0.0-alpha.21`. 1.6.4 is the latest stable release. |

## Notes

- `renovate.json` is in the repository, but no Renovate PRs have ever been opened, so the Renovate app looks uninstalled. Installing it (a GitHub org setting) would make this review mostly automatic.
- Cargo 1.100 warned about an unused `huxley-agent` workspace dependency and the unused `homepage`/`authors` fields in `workspace.package`. Fixed in #748 (see above).
