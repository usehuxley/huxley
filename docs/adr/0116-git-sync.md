# ADR-116: Git sync commits what's published to a repository; Git stays the way in through CI

- **Status:** Accepted (implementer's design)
- **Date:** 2026-12-02

## Context

The design (§6.7) plans per-organization Git sync with GitHub, GitLab and Azure DevOps. Pushes to a branch publish versions, and changes made in the UI can open pull requests. The first half shipped in Phase 4. `huxley workflows` pulls, diffs, tests and pushes HWF files, and `examples/git-sync` has CI pipelines that publish on merge. Nothing goes the other way. A workflow published in the UI only reaches the repository when someone runs `pull` and commits, so the repository drifts from what actually runs. MSPs want a reviewed, versioned copy of their automations in their own Git host, for change review, backup and audit, without making every change through a pull request.

## Decision

- **A Git connection belongs to an organization** and covers the items owned there, not those of organizations below it. A sub-organization that wants its own repository gets its own connection. An organization has at most one. It's kept under **Settings → Git sync** by people with `git_sync:manage` at that organization.
- **Providers:** GitHub (including Enterprise Server, by its API URL), GitLab (gitlab.com or self-managed), Gitea (1.22+) and Forgejo (7+, Codeberg included), which share an API, Bitbucket Cloud and Azure DevOps (Services or Server). Each is reached through its REST API with a token the organization supplies, in a module of its own. Every host can commit several files at once. Bitbucket doesn't list blob hashes, so the files about to be written are read and hashed to compare them. Bitbucket Data Center's API is different and isn't supported. The token is sealed with the instance's key-encryption key, bound to the connection, and never shown again. Requests go through the egress policy, so a self-managed host on a private network needs `private_hosts`.
- **Outbound is what's published.** The newest published version of each item is written, never drafts. Archived and deleted items have their files removed. Built-in items (those in System folders, and integrations installed by built-in packs) are left out unless the connection asks for them.
- **Layout:** files go under an optional folder in the repository, one folder per kind. Workflows are `workflows/<folder path>/<key>.yaml`, the same layout and format `huxley workflows pull` writes, so the existing CI pipelines can push the same files back. Forms, scripts, snippets, integrations and knowledge templates use packs' folders and file contents (a script is its details plus its source; an integration is its spec plus any overlay), written as YAML with multi-line text in blocks. Kinds without published versions (forms, knowledge templates) are written when they change, and an integration's overlay counts as a change. `huxley sync pull|diff|push` works with the same layout for every kind. The server renders the files (`GET /git-sync/files`, limited to the kinds the caller can read), so pulled files match committed ones byte for byte. Push compares parsed values, saves only what changed, and never deletes.
- **Only files Huxley wrote are touched.** Each connection records the paths and the version (or change marker) it last wrote for each item. A file is deleted or moved only if Huxley wrote it. Anything else in the repository, such as READMEs, tests and CI files, stays as it is.
- **Two modes:**
  - **Direct:** commits go straight to the branch.
  - **Pull request:** commits go to the branch `huxley/sync`, and a pull or merge request into the branch is opened once and kept up to date while it's open. After it's merged or closed, the next change starts `huxley/sync` again from the branch.
- **Change detection compares, rather than hooking every publish.** A background shipper on the scheduler role checks each enabled connection every few seconds. It compares every item's newest version and path with what it last wrote. Only when something differs does it read the repository's tree and commit. It compares Git blob hashes, so a file whose content is already there isn't committed again. All of a pass's changes go in one commit. Its message names the items and versions and who published them. A connection that fails backs off, as audit streams do, and shows its last error. **Sync everything** rewrites every item, which is useful after the repository has been reset.
- **No loop with CI.** Direct commits carry `[skip ci]`, which every supported host's CI honours. `huxley workflows push --publish` now skips a workflow whose file matches its published version, so a merged sync pull request republishes nothing.
- **Kept out of Git:** connection credentials, variables and secrets. Files refer to them by name, as they already do.

## Consequences

- The repository becomes a faithful, reviewed record of what runs. Its history shows each publish, and the version's notes are in the commit message.
- Inbound stays CI-driven. A webhook receiver that publishes on push would need its own trust model, for who may publish, and is left until it's asked for.
- Git hosts' rate limits apply. One commit per pass, and a tree read only when something changed, keep the calls low. A repository too large for a single tree listing on GitHub reports an error rather than syncing partly.
- Moving an item to a new folder in the UI moves its file in the same commit.
