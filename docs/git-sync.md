# Git sync

Git sync commits what an organization publishes (workflows, forms, scripts, snippets, integrations and knowledge templates) to a GitHub or GitLab repository. Every publish becomes a commit, so the repository is a reviewed, versioned record of what runs, with each change in its history.

It works alongside [Publishing from Git](workflows.md#publishing-from-git): Git sync takes what's published in Huxley to the repository, and the CI pipelines take merged workflow changes from the repository to Huxley. Use either one, or both.

## Connecting a repository

**Settings → Git sync** connects the organization you choose. People need `git_sync:manage` there. Owners and administrators have it.

| Setting | What it's for |
|---|---|
| **Provider** | GitHub (including GitHub Enterprise Server) or GitLab (GitLab.com or self-managed) |
| **API address** | Leave it empty for GitHub.com or GitLab.com. For GitHub Enterprise Server, use `https://github.example.com/api/v3`. For a self-managed GitLab, use its address, such as `https://gitlab.example.com`. |
| **Repository** | `owner/name` on GitHub, or the project's path on GitLab, such as `group/project` |
| **Branch** | The branch to commit to, or to open pull requests into. It must already exist, so an empty repository needs a first commit. |
| **Folder** | Where in the repository the files go, such as `huxley`. Leave it empty for the top. |
| **Changes** | Commit to the branch, or open a pull request into it (see below) |
| **Access token** | A token that can read and write the repository's contents, and open pull requests if Huxley opens them. It's stored encrypted and never shown again. |

For the token:

- **GitHub:** a fine-grained personal access token, or one for a machine user, limited to the one repository, with **Contents: read and write**, plus **Pull requests: read and write** for pull request mode.
- **GitLab:** a project access token with the `api` scope and the Developer role or above. If the branch is protected, the role must be allowed to push to it.

**Check the connection** confirms the token can see the repository and the branch.

A self-managed host on a private network has to be allowed by the egress policy: add it to `HUXLEY_ENGINE__EGRESS__PRIVATE_HOSTS` (see [Configuration](configuration.md#workflows)).

## What's written

Files go under the connection's folder, one folder per kind, as packs lay them out. Folders in Huxley become directories.

| Kind | Files | Written when |
|---|---|---|
| Workflows | `workflows/<folder>/<key>.yaml`, as `huxley workflows pull` writes them | A version is published |
| Forms | `forms/<folder>/<key>.yaml`: name, description, schema and field hints | The form is saved |
| Scripts | `scripts/<folder>/<key>.yaml` (name, description, language, parameters) and the source, `<key>.ps1`, `.py` or `.js` | A version is saved |
| Snippets | `snippets/<folder>/<key>.yaml`: name, description, format and text | A version is saved |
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

**Sync everything** writes every item again. Use it after the repository's files were changed or removed outside Huxley.

### Pull request mode

With **Open a pull request into the branch**, commits go to the branch `huxley/sync`, and Huxley opens one pull request (a merge request on GitLab) into your branch. Later changes are added to the same pull request while it's open. Once it's merged or closed, the next change starts `huxley/sync` again from your branch and opens a new one. The settings page links to the open pull request.

## Using it with CI

If the repository also publishes to Huxley through the [CI pipelines](workflows.md#publishing-from-git), the two don't loop:

- **Direct commits** carry `[skip ci]`, which GitHub Actions and GitLab CI honour, so they don't run the pipeline.
- **Merged pull requests** do run it. `huxley workflows push --publish` skips any workflow whose file matches its published version, so nothing is published twice.

## Disconnecting

**Disconnect** stops syncing. The repository keeps its files. Connecting again later, or pointing the connection at another repository, branch or folder, writes everything there again.
