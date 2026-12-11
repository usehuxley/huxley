# Git sync

Git sync commits what an organization publishes (workflows, forms, scripts, snippets, integrations and knowledge templates) to a Git repository on GitHub, GitLab, Gitea, Forgejo, Bitbucket or Azure DevOps. Every publish becomes a commit, so the repository is a reviewed, versioned record of what runs, with each change in its history.

It works alongside [`huxley sync`](#files-on-your-machine-huxley-sync): Git sync takes what's published in Huxley to the repository, and `huxley sync push`, run by hand or by CI, takes changes made in the repository back to Huxley. Use either one, or both.

## Connecting a repository

**Settings → Git Sync** connects the organization you choose. People need `git_sync:manage` there. Owners and administrators have it.

| Setting | What it's for |
|---|---|
| **Provider** | The Git host (see the table below) |
| **API address** | Where the host's API is. Leave it empty for the public service; set it for one you run yourself. |
| **Repository** | Which repository, written as the host names it (see below) |
| **Branch** | The branch to commit to, or to open pull requests into. It must already exist, so an empty repository needs a first commit. |
| **Folder** | Where in the repository the files go, such as `huxley`. Leave it empty for the top. |
| **Changes** | Commit to the branch, or open a pull request into it (see below) |
| **Access token** | A token that can read and write the repository's contents, and open pull requests if Huxley opens them. It's stored encrypted and never shown again. |

| Host | API address | Repository | Token |
|---|---|---|---|
| **GitHub** | Empty for GitHub.com. Enterprise Server: `https://github.example.com/api/v3` | `owner/name` | A fine-grained personal access token (or a machine user's) for just this repository: **Contents: read and write**, plus **Pull requests: read and write** for pull request mode |
| **GitLab** | Empty for GitLab.com, or your GitLab, such as `https://gitlab.example.com` | The project's path, such as `group/project` | A project access token with the `api` scope and the Developer role or above. If the branch is protected, the role must be allowed to push to it. |
| **Gitea** | Your Gitea, such as `https://gitea.example.com` (empty: gitea.com). Gitea 1.22 or later. | `owner/name` | An access token with **repository: read and write** |
| **Forgejo** | Your Forgejo, such as `https://forgejo.example.com` (empty: Codeberg). Forgejo 7 or later. | `owner/name` | An access token with **repository: read and write** |
| **Bitbucket** | Empty: Bitbucket Cloud | `workspace/repository` | A repository access token with **Repositories: write** and **Pull requests: write**. An app password works too, entered as `username:app-password`. |
| **Azure DevOps** | Empty for Azure DevOps Services. Azure DevOps Server: its address, such as `https://devops.example.com/tfs` | `organization/project/repository` (on Server, `collection/project/repository`) | A personal access token with **Code: read and write** |

Bitbucket Data Center (the self-hosted Bitbucket) has a different API and isn't supported.

**Check the Connection** confirms the token can see the repository and the branch.

A self-managed host on a private network has to be allowed by the egress policy: add it to `HUXLEY_ENGINE__EGRESS__PRIVATE_HOSTS` (see [Configuration](configuration.md#workflows)).

## What's written

Files go under the connection's folder, one folder per kind, as packs lay them out. Folders in Huxley become directories.

| Kind | Files | Written when |
|---|---|---|
| Workflows | `workflows/<folder>/<key>.yaml`, as `huxley workflows pull` writes them, with its tags as `metadata.tags` | A version is published, or its tags change |
| Forms | `forms/<folder>/<key>.yaml`: name, description, tags, schema and field hints | The form is saved, or its tags change |
| Scripts | `scripts/<folder>/<key>.yaml` (name, description, tags, language, parameters) and the source, `<key>.ps1`, `.py` or `.js` | A version is saved, or its tags change |
| Snippets | `snippets/<folder>/<key>.yaml`: name, description, tags, format and text | A version is saved, or its tags change |
| Integrations | `integrations/<key>.yaml`, the imported spec, and `<key>.overlay.yaml` for changes made to it here | A spec is imported or the overlay changes |
| Knowledge templates | `kb-templates/<key>.yaml`: name, description, title, visibility, tags and text | The template is saved |

- For kinds with versions, only the newest published version is written, never a workflow's draft.
- Text with line breaks, such as a snippet's text or a template's, is written as a YAML block, so changes diff line by line.
- When an item moves to another folder, its files move. When it's archived, they're removed.
- Built-in items are left out unless **Include built-in items** is on. These are the ones in a System folder, and integrations installed by a built-in pack.
- Only an organization's own items are written, not those of organizations below it. A client organization can have its own connection.

Huxley only changes files it wrote itself. READMEs, tests, CI files and anything else in the repository stay as they are.

Connection credentials, variables and secrets never go to the repository: files only refer to them by name. A knowledge template's category isn't written either, since categories belong to one instance.

## Commits

Huxley checks every few seconds. Everything published since the last check goes into a single commit:

- One change: `Publish workflow onboard-user v4`, with the version's notes and who published it. Forms and knowledge templates, which keep no versions, say `Update form new-starter`.
- Several: `Sync 3 items from Huxley`, with a line for each.

A file that's already in the repository exactly as it should be isn't committed again.

**Recent commits** on the settings page links to each commit. If a commit fails, for example because the token expired or the branch is protected, the problem is shown there and Huxley retries with growing pauses. Saving the settings retries straight away.

**Sync Everything** writes every item again. Use it after the repository's files were changed or removed outside Huxley.

### Pull request mode

With **Open a pull request into the branch**, commits go to the branch `huxley/sync`, and Huxley opens one pull request (a merge request on GitLab) into your branch. Later changes are added to the same pull request while it's open. Once it's merged or closed, the next change starts `huxley/sync` again from your branch and opens a new one. The settings page links to the open pull request.

## Files on your machine: `huxley sync`

`huxley sync` works with the same files from the command line, or from CI, without a connection:

```sh
export HUXLEY_SERVER=https://huxley.example.com
export HUXLEY_TOKEN=hxp_…          # an API token: Profile → API tokens
export HUXLEY_ORG="Contoso MSP"    # the organization's name or id

huxley sync pull --dir .           # write everything published, as Git sync does
huxley sync diff .                 # what differs from what's published (exits 1 if anything does)
huxley sync push . --publish       # save what changed here back to Huxley
```

- **pull** writes byte for byte what Git sync commits. If an item has moved, for example to another folder, `pull` removes its old files.
- **diff** compares YAML as values, so formatting doesn't count as a difference. It lists files that changed, files only on the server, and files only here.
- **push** saves only what changed, and never deletes anything:
  - New items are created.
  - A changed script, snippet or integration spec gets a new version.
  - A changed form or knowledge template is saved.
  - A file moved to another folder moves its item there.
  - [Tags](folders.md#tags) are set to the file's `tags` (a workflow's `metadata.tags`), by name: a file with none takes them all off. A name no tag has yet becomes a new tag if the token has `tag:manage`, and is reported otherwise. Tags aren't versioned, so changing only them saves no new version.
  - Workflows are saved as drafts, and published with `--publish` as `huxley workflows push` does. Other kinds take effect when they're saved.
  - `--notes` labels the new versions.
  - A script's name, description and language can only be changed in Huxley.
- **Permissions:** what the token can read decides which kinds `pull` and `diff` see. `push` needs each kind's permission: `workflow:write` (and `workflow:publish`), `form:manage`, `script:manage`, `snippet:manage`, `integration:manage` and `kb:write`.

Run these in the connection's folder if it has one, for example `huxley sync diff huxley/`.

## Using it with CI

The pipelines in [`examples/git-sync`](https://github.com/usehuxley/huxley/tree/main/examples/git-sync) check pull requests with `huxley sync diff` and publish merges with `huxley sync push --publish`, for GitHub Actions, GitLab CI and Azure Pipelines. With Git sync on as well, the two don't loop:

- **Direct commits** carry `[skip ci]`, which GitHub Actions, GitLab CI, Gitea and Forgejo Actions, Bitbucket Pipelines and Azure Pipelines all honour, so they don't run the pipeline.
- **Merged pull requests** do run it. `push` skips everything whose file matches what's published, so nothing is saved or published twice.

## Disconnecting

**Disconnect** stops syncing. The repository keeps its files. Connecting again later, or pointing the connection at another repository, branch or folder, writes everything there again.
