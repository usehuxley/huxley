# Git sync

Git sync keeps a copy of your automation in a Git repository, such as one on GitHub or GitLab. Every time someone publishes a workflow, form, script or other item, Huxley commits it, so the repository becomes a reviewed, versioned history of what runs, and a backup you can restore from or review in pull requests.

**Who this is for:** administrators and automation builders who keep their automation in Git. The [`huxley sync`](#work-with-the-files-huxley-sync) section is for people who also edit the files outside Huxley or publish from CI.

**Before you start:**

- You need to **connect organizations to Git** (`git_sync:manage`) in the organization you connect. Owners and administrators have it.
- You need a repository with at least one commit on the branch you'll use, and an access token for it (see [Access tokens by host](#access-tokens-by-host)).

## How it works

Git sync works one way: from Huxley to the repository. Whenever something is published, Huxley writes its files to the repository within a few seconds.

To go the other way, from the repository back to Huxley, use [`huxley sync push`](#work-with-the-files-huxley-sync), by hand or from a CI pipeline. You can use either one, or both together.

Git sync writes what an organization publishes: workflows, forms, scripts, snippets, reports, report blocks, widgets, dashboards, integrations and knowledge templates, plus [engine projects](engine-projects.md) and their knowledge pages. It never writes connections, credentials, variables or secrets: files only refer to them by name. A script's secrets are written without the vault items they're [limited to](agents.md#give-a-script-secrets-from-the-vault), since those IDs only mean something in this Huxley.

## Connect a repository

1. Go to **Settings → Git Sync**. If you look after several organizations, choose the **Organization**.
2. Fill in:
   - **Provider:** GitHub, GitLab, Gitea, Forgejo, Bitbucket or Azure DevOps.
   - **API address:** leave it empty for the public service (GitHub.com, GitLab.com and so on). Set it for a server you run yourself; the hint under the field shows the format.
   - **Repository:** as the host names it, such as `owner/name` on GitHub.
   - **Branch:** the branch to commit to, or to open pull requests into. It must already exist.
   - **Folder:** where in the repository the files go, such as `huxley`. Leave it empty for the top.
   - **Changes:** **Commit to the branch**, or **Open a pull request into the branch** so someone reviews each change before it's merged.
   - **Access token:** stored encrypted and never shown again.
3. Optionally tick **Include built-in items (from System folders and built-in packs)**.
4. Click **Connect**.
5. Under **Status**, click **Check the Connection** to confirm the token can see the repository and branch.

<Screenshot alt="Settings → Git Sync with the Status card (Repository linked, State: Up to date, the Check the Connection and Sync Everything buttons) and the connection form below: Provider GitHub, Repository contoso/automation, Branch main, Folder huxley, Changes 'Open a pull request into the branch', Access token, the Include built-in items and Syncing tickboxes, and the Save button" />

A self-hosted Git server on a private network must be allowed by your server's outbound rules: your server administrator adds it to `HUXLEY_ENGINE__EGRESS__PRIVATE_HOSTS` (see [Configuration](configuration.md)).

## Check that it's working

The **Status** card on **Settings → Git Sync** shows the **State**:

- **Up to date:** everything published is in the repository.
- **Syncing:** changes are on their way.
- **Failing:** the last commit failed. **Problem** says why, for example an expired token or a protected branch. Huxley keeps retrying with growing pauses; saving the settings retries straight away. Each new error raises `git_sync.failed` (`connectionId`, `error`, `link`), for a workflow to tell someone.
- **Paused:** **Syncing** is unticked.

**Recent Commits** links to each commit Huxley made. In pull request mode, **Pull request** links to the open one.

## Common tasks

- **Pause syncing:** untick **Syncing** and click **Save**. Tick it again to resume.
- **Write everything again:** click **Sync Everything**, for example after files were changed or deleted in the repository outside Huxley.
- **Use a new token:** type it in **Access token** and click **Save**.
- **Stop syncing for good:** click **Disconnect**. The repository keeps its files. Connecting again later, or pointing at another repository, branch or folder, writes everything again.

## What Huxley commits

Huxley checks every few seconds, and everything published since the last check goes into one commit:

- One change: `Publish workflow onboard-user v4`, with the version's notes and who published it.
- Several: `Sync 3 items from Huxley`, with a line for each.

A file that's already exactly right isn't committed again. Direct commits carry `[skip ci]`, so they don't start your CI pipelines.

**Pull request mode.** Commits go to the branch `huxley/sync`, and Huxley keeps one pull request (a merge request on GitLab) open into your branch, adding later changes to it. Once it's merged or closed, the next change starts a fresh `huxley/sync` and a new pull request.

Huxley only changes files it wrote. READMEs, tests, CI files and anything else in the repository are left alone.

### Files and folders

Files go under the connection's **Folder**, one folder per kind of item, laid out the same way as [packs](packs.md#the-format). Huxley's [folders](folders.md) become directories, and moving an item to another folder moves its files.

| Kind | Files | Written when |
|---|---|---|
| Workflows | `workflows/<folder>/<key>.yaml`, with tags as `metadata.tags` | A version is published, or its tags change |
| Forms | `forms/<folder>/<key>.yaml`, a `kind: Form` document | A version is published, or its tags change |
| Scripts | `scripts/<folder>/<key>.yaml`, a `kind: Script` document, and the source, `<key>.ps1`, `.py` or `.js` | A version is saved, or its tags change |
| Snippets | `snippets/<folder>/<key>.yaml`, a `kind: Snippet` document | A version is saved, or its tags change |
| Reports | `reports/<folder>/<key>.yaml`, a `kind: Report` document | A version is published, or its tags change |
| Report blocks | `report-blocks/<folder>/<key>.yaml`, a `kind: ReportBlock` document | A version is published, or its tags change |
| Widgets | `widgets/<folder>/<key>.yaml`, a `kind: Widget` document | A version is published, or its tags change |
| Dashboards | `dashboards/<folder>/<key>.yaml`, a `kind: Dashboard` document (its range and grid; not its audience) | A version is published, or its tags change |
| Integrations | `integrations/<key>.yaml`, the imported spec, and `<key>.overlay.yaml` for your changes to its actions | A spec is imported or the overlay changes |
| Knowledge templates | `kb-templates/<key>.yaml` | The template is saved |
| Engine projects | `engine-projects/<key>/project.yaml` and `engine-projects/<key>/knowledge/<NN>-<slug>.md` | The project or a page changes, or pages are reordered |

- Only the newest **published** version is written, never a workflow's unpublished draft.
- When an item is archived or deleted, its files are removed.
- Built-in items (those in a System folder, and integrations from built-in packs) are left out unless **Include built-in items** is ticked.
- Only the organization's own items are written, not those of organizations below it. A client organization can have its own connection.
- An item in an engine project says so by the project's key (`project: new-starters`, or a workflow's `metadata.project`).
- Text with line breaks is written as a YAML block, so changes diff line by line.
- A knowledge template's category isn't written, since categories belong to one server.

**Engine projects** are folders:

```text
engine-projects/new-starters/project.yaml
engine-projects/new-starters/knowledge/01-overview.md
engine-projects/new-starters/knowledge/02-conventions.md
```

`project.yaml` holds the name, description, tags and whether it's archived. Each knowledge page is a markdown file: `NN` keeps the project's order, the rest of the name is the page's slug, and the file starts with YAML frontmatter giving its `title` (and `slug`, if the file name can't give it):

```markdown
---
title: Conventions
---
- Keys are kebab-case.
```

## Work with the files: `huxley sync`

`huxley sync` is part of the `huxley` command-line tool. It reads and writes the same files as Git sync, from your computer or a CI pipeline, without needing a Git sync connection.

```sh
export HUXLEY_SERVER=https://huxley.example.com
export HUXLEY_TOKEN=hxp_…          # an API token: your profile → API tokens
export HUXLEY_ORG="Contoso MSP"    # the organization's name or id

huxley sync pull --dir .           # write everything published, as Git sync does
huxley sync diff .                 # what differs from what's published (exits 1 if anything does)
huxley sync push . --publish       # save what changed here back to Huxley
```

Instead of the environment variables you can pass `--server`, `--token` and `--org`. Run the commands in the connection's **Folder** if it has one, for example `huxley sync diff huxley/`.

- **`pull`** writes exactly what Git sync commits. If an item has moved, its old files are removed. `--include-system` adds built-in items.
- **`diff`** compares YAML as values, so formatting doesn't count. It lists files that changed, files only on the server, and files only here. `--include-system` works here too.
- **`push`** saves only what changed and **never deletes anything**:
  - New items are created; a changed script, snippet or integration spec gets a new version; a changed form or knowledge template is saved; a file in another folder moves its item there.
  - Workflows are saved as drafts, and published only with `--publish`. Other kinds take effect when they're saved. `--notes` labels the new versions.
  - [Tags](folders.md#tags) are set to the file's tags by name. A name with no tag yet becomes a new tag if the token has `tag:manage`, and is reported otherwise.
  - **Engine projects** go first: a new project folder makes the project, and a changed `project.yaml` renames it, changes its description and tags, or restores it. Archiving waits until the end, after its items have joined it.
  - **Knowledge pages** are made, saved over (their revision goes up, for example `revision 3 → 4`) and put in the files' order. A page whose file is gone is deleted, but only in a project that has its folder here.
  - An item's `project` puts it in that project; a file with none takes it out.
  - A script's name, description and language can only be changed in Huxley.

**Permissions.** What the token can read decides what `pull` and `diff` see: without `engine_project:read` there are no project folders. `push` needs each kind's own permission: `workflow:write` (and `workflow:publish` for `--publish`), `form:manage`, `script:manage`, `snippet:manage`, `report:manage`, `dashboard:manage`, `integration:manage`, `kb:write`, and `engine_project:manage` for projects and their pages.

## Publish from CI

The pipelines in [`examples/git-sync`](https://github.com/usehuxley/huxley/tree/main/examples/git-sync) check pull requests with `huxley sync diff` and publish merges with `huxley sync push --publish`, for GitHub Actions, GitLab CI and Azure Pipelines. With Git sync on as well, the two don't loop:

- **Huxley's direct commits** carry `[skip ci]`, which GitHub Actions, GitLab CI, Gitea and Forgejo Actions, Bitbucket Pipelines and Azure Pipelines all honour.
- **Merged pull requests** do run the pipeline, but `push` skips every file that matches what's published, so nothing is saved or published twice.

## Access tokens by host

| Host | API address | Repository | Token |
|---|---|---|---|
| **GitHub** | Empty for GitHub.com. Enterprise Server: `https://github.example.com/api/v3` | `owner/name` | A fine-grained personal access token (or a machine user's) for just this repository: **Contents: read and write**, plus **Pull requests: read and write** for pull request mode |
| **GitLab** | Empty for GitLab.com, or your GitLab, such as `https://gitlab.example.com` | The project's path, such as `group/project` | A project access token with the `api` scope and the Developer role or above, allowed to push to the branch if it's protected |
| **Gitea** | Your Gitea, such as `https://gitea.example.com` (empty: gitea.com). Gitea 1.22 or later | `owner/name` | An access token with **repository: read and write** |
| **Forgejo** | Your Forgejo, such as `https://forgejo.example.com` (empty: Codeberg). Forgejo 7 or later | `owner/name` | An access token with **repository: read and write** |
| **Bitbucket** | Empty: Bitbucket Cloud | `workspace/repository` | A repository access token with **Repositories: write** and **Pull requests: write**, or an app password entered as `username:app-password` |
| **Azure DevOps** | Empty for Azure DevOps Services. Azure DevOps Server: its address, such as `https://devops.example.com/tfs` | `organization/project/repository` (on Server, `collection/project/repository`) | A personal access token with **Code: read and write** |

Bitbucket Data Center (self-hosted Bitbucket) has a different API and isn't supported.
