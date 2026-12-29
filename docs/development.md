# Development

The Development module tracks software work, for your own products or for clients, in the way tools like Shortcut or Jira do. Work is broken into **stories** (features, bugs and chores) that move across a **board**, grouped into **epics** and planned in **iterations** (sprints). Time logged on a client's story can be billed like ticket time.

**Who this is for:** developers, and the leads and project managers who plan their work. Administrators set up the board's states, labels and Git links.

**Before you start:**

- The **Development** module must be on (**Settings → Modules**). It needs **Clients and contacts**.
- To see stories you need permission to view development work (`dev:read`).
- To create and work stories and epics, comment, log time and plan iterations you need permission to work development stories (`dev:write`).
- To set up workflow states, labels and Git sources you need permission to set up development (`dev:configure`).

Development is in the **Desk** space, in the **Development** group: **Stories**, **Board**, **Epics** and **Iterations**.

## Key ideas

- **Story:** one piece of work. Each has a reference like `DEV-42`, a **Type** (feature, bug or chore), a **State** on the board, and an **Estimate** in points.
- **Internal or for a client:** a story is **For** your own organization (internal work) or for a client. A client's story is billable by default.
- **Epic:** a bigger piece of work made of stories, with its own progress.
- **Iteration:** a period of work, such as a two-week sprint, with start and end dates.

## Create a story

1. Go to **Desk → Stories** (or **Board**) and click **New Story**.
2. Fill in:
   - **Title** and **Type**.
   - **For**: your own organization, or a client.
   - **Description**, in Markdown (`**bold**`, lists, `` `code` ``, links).
   - **State**, **Estimate** (points), **Epic** and **Iteration**.
   - **Owners**, the **Requester** (you, by default) and a **Deadline**.
   - **Labels**.
   - **Billable: time logged on it is billed to the client** (client stories only).
3. Click **Create Story**.

## Find stories

**Desk → Stories** lists stories in board order. Search by title or by number (`42` or `DEV-42`), and filter by **Type**, **State**, **Epic** and **Iteration**. **Mine** shows only stories you own, and **Archived** shows archived ones.

You can also find a story from anywhere with **Search or jump…** (`Ctrl+K`). See [Search and shortcuts](search.md).

## Work on a story

Open a story to see and change it. **Edit** changes its fields; the **State** picker moves it on the board.

Below the description:

- **Tasks:** a checklist of up to 100 steps. **Add a task**, then tick them off as you go.
- **Linked Stories:** link another story by its reference (`DEV-12`) as **Blocks**, **Relates to** or **Duplicates**. The other story shows the link from its side (blocked by, duplicated by). Links to finished stories are struck through.
- **Files:** attachments, scanned for malware like other uploads.
- **Comments,** in Markdown, with one level of replies. **Mention someone** adds `@Name` and notifies them. You can delete your own comments (their replies go with them).
- **Git:** the branches, pull requests and commits that mention the story (see [Link Git branches and pull requests](#git-linking)).

**Branch** shows the branch name to use for the story, `dev-<n>/<title>`, with a copy button.

**Archive** hides a story without losing it, and **Restore** brings it back. **Delete Story** removes it for good, and isn't possible once time is logged on it: archive it instead.

<Screenshot alt="A story page: DEV-42 with its State picker, the Branch button showing dev-42/sign-in, the description, a task checklist with two of four ticked, a Blocks link to DEV-40, and the Git section listing an open pull request" />

## Use the board

**Desk → Board** shows a column for each workflow state, with the number of stories and points in each.

- It shows the **current iteration** (the one whose dates include today). Pick another **Iteration**, or **All iterations**.
- Narrow it to an **Epic**, to who it's **For**, or to your own stories with **Mine**.
- Drag a story to another column to change its state, or up and down to reorder it. The order is shared: everyone sees the same board.

<Screenshot alt="The development Board for the current iteration: columns Backlog, Ready, In Progress, In Review and Done, each with its story count and points, and story cards showing reference, title, owner and estimate" />

## Plan epics and iterations

**Desk → Epics** lists epics with their progress. **New Epic** creates one. An epic belongs to an organization, like its stories, and a story can only be in an epic of its own organization. An epic has a state (to do, in progress, done), an owner and a deadline, and shows how many of its stories and points are done. Deleting an epic keeps its stories, in no epic.

**Desk → Iterations** lists iterations as current, upcoming or finished, with their progress. **New Iteration** creates one with a **Name**, **Starts**, **Ends** and **Description**. Click an iteration's name to open the board for it. Iterations are shared by the whole instance.

## Time and billing

To log time on a story, use its **Time** section:

1. Enter **How long** (`45m`, `1h30m`), the **Work type**, the **Day**, and optionally what was done.
2. Click **Log Time**.

Work types are the same ones used on tickets. Time on stories counts on [timesheets](workforce.md) like ticket time, and you can delete your own entries.

**Billing:** time on a billable story (a client's, unless it's marked not billable) is billable unless its work type says otherwise. A billing run for the client bills it like ticket time: the client's [agreements](agreements.md) decide the rate and what's covered, and each story gets its own invoice line, `DEV-<n> <title>`, in hours. Time on internal stories is never billed. Changing a story's billable setting affects time logged afterwards, not time already logged. See [Invoicing](billing.md).

## Git linking

Huxley links branches, pull requests (merge requests in GitLab) and commits to the stories they mention. A story is mentioned by `dev-<n>`, in any case, anywhere in:

- a branch name, such as `dev-42/sign-in`;
- a pull request's title, description or branch;
- a commit message, such as `Fix the loop [DEV-42]`.

The story's **Git** section lists them, with each pull request's state (open, merged or closed). When a pull request that mentions a story is merged, the built-in **Development Git** pack's workflow, *Finish stories when their pull request merges*, moves the story to the first done state. Huxley installs the pack when the module is turned on. To stop it, switch that workflow's trigger off; to use another state, change its step. Its other workflow, *Start stories when a pull request opens*, is off until you switch it on. See [Packs](packs.md#built-in-packs).

### Connect a Git host

You need `dev:configure`.

1. Go to **Settings → Development** and find **Git Sources**.
2. Give the source a name (for example "Acme on GitHub"), choose **GitHub** or **GitLab**, leave **Merging moves the story to done** ticked if you want that, and click **Add Source**.
3. Copy the **Webhook URL** and the secret. The secret is shown only once; **New Secret** makes another and retires the old one.
4. Add the webhook at your Git host:
   - **GitHub:** the organization's or repository's **Settings → Webhooks → Add webhook**. Payload URL: the webhook URL. Content type: `application/json`. Secret: the secret. Events: pushes, branch or tag creation, and pull requests.
   - **GitLab:** the group's or project's **Settings → Webhooks**. URL: the webhook URL. Secret token: the secret. Triggers: push events and merge request events.

If a delivery's secret doesn't match, Huxley refuses it and notes it on the source, so a mistyped secret shows up in the settings.

## Set up the board

**Settings → Development** (you need `dev:configure`) holds:

- **Workflow States:** the board's columns, in order. **Add State** adds one; each has a name and a category: *not started*, *started* or *done*. Move states left and right to reorder them. There must always be at least one not-started and one done state, and a state can only be deleted when no story is in it. New instances start with Backlog, Ready, In Progress, In Review and Done.
- **Labels:** tags for stories, each with a colour, such as a part of the product. **Add Label** adds one. Deleting a label takes it off every story.
- **Git Sources:** see [Connect a Git host](#connect-a-git-host).

<Video title="A story from board to done" summary="45–60s: create a story for a client, drag it to In Progress on the board, copy its branch name, push a commit and open a pull request mentioning DEV-n, see it appear under Git, log time, then merge and watch the story move to Done" />

## Technical details

### Permissions

| Permission | Allows | Built-in roles |
|---|---|---|
| `dev:read` | See stories and epics where it's held, and the states, labels and iterations | Technician, Read-only |
| `dev:write` | Create, change, move, archive and delete stories and epics where it's held. Held anywhere: plan iterations | Technician |
| `dev:configure` | Workflow states, labels and Git sources (instance-wide) | Owner, Admin |

### Events

Stories raise events that workflows can start on, as tickets do:

| Event | When |
|---|---|
| `story.created` | A story is created |
| `story.updated` | A story is changed or moved |
| `story.state_changed` | A story moves to another state; `change.from` has the old state |
| `story.git_linked` | A branch, pull request or commit is first linked; the payload has `kind`, `repository`, `ref` and `url` |
| `story.git_link_changed` | A branch, pull request or commit is linked, or a linked pull request's state changes; the payload has `kind`, `repository`, `ref`, `url`, `linkTitle`, `author`, `new` (first linked), `from` and `state` (`open`, `merged` or `closed`), and the story's `stateId`, `stateName` and `stateCategory` |
| `story.commented` | Someone comments; the payload has `commentId`, `body` and `mentions` |

The payload has `reference`, `title`, `storyType`, `stateId`, `state`, `category`, `epicId`, `iterationId`, `ownerIds`, `estimate`, `billable`, `actorId` and `change`. A mention also sends the `dev.mentioned` notification, in Huxley and by email unless the person has turned it off.

Epics raise `epic.created` and `epic.updated` (`epicId`, `name`, `state`, `ownerUserId`, `deadline`, `stories`, `storiesDone`, `link`), and iterations `iteration.created` and `iteration.updated` (`iterationId`, `name`, `startsOn`, `endsOn`).
Workflow steps: **Create a story** (`core.story.create`), **Get a story** (`core.story.get`), **Find stories** (`core.story.find`), **Comment on a story** (`core.story.comment`), **Move a story** (`core.story.move`) and **Update a story** (`core.story.update`). With them, a workflow on a ticket can make it a story. See [Workflows](workflows.md).

Changes are audited (`dev.story.created`, `dev.story.updated`, `dev.story.moved`, `dev.story.deleted`, and the same for epics, iterations, states and labels).

### Webhook security

Each source's webhook URL is `https://<your Huxley>/hooks/dev/<token>`. Huxley checks every delivery: GitHub's `X-Hub-Signature-256` (an HMAC-SHA256 of the body with the secret) or GitLab's `X-Gitlab-Token`, compared in constant time. Deliveries that don't match get `401`. Deliveries are rate-limited per source, and events Huxley doesn't use (such as GitHub's `ping`) are acknowledged and ignored.

### API

| | |
|---|---|
| `GET /api/v1/dev/stories` | Stories, in board order. Filters: `orgId`, `stateId`, `epicId`, `iterationId`, `ownerId` (or `me`), `labelId`, `storyType`, `search`, `archived`, `limit` |
| `POST /api/v1/dev/stories` | `{ orgId, story: { title, storyType?, description?, stateId?, epicId?, iterationId?, ownerIds?, labelIds?, requesterUserId?, estimate?, deadline?, billable? } }` |
| `GET /api/v1/dev/stories/{id}` | One story, with `descriptionHtml` |
| `PUT /api/v1/dev/stories/{id}` | Replaces its fields; send `version` (`409` if it changed). `archived` archives or restores it |
| `POST /api/v1/dev/stories/{id}/move` | `{ stateId, afterId?, beforeId? }`: to a state, between two of its stories |
| `DELETE /api/v1/dev/stories/{id}` | Deletes it |
| `GET, POST /api/v1/dev/epics`, `GET, PUT, DELETE /api/v1/dev/epics/{id}` | Epics, with `stories`, `storiesDone`, `points` and `pointsDone` |
| `GET, POST /api/v1/dev/iterations`, `PUT, DELETE /api/v1/dev/iterations/{id}` | Iterations |
| `GET, POST /api/v1/dev/states`, `PUT, DELETE /api/v1/dev/states/{id}`, `POST /api/v1/dev/states/order` | Workflow states |
| `GET, POST /api/v1/dev/labels`, `PUT, DELETE /api/v1/dev/labels/{id}` | Labels |
| `GET, POST /api/v1/dev/stories/{id}/comments`, `DELETE …/comments/{commentId}` | Comments: `{ body, parentId?, mentions? }` |
| `GET, POST /api/v1/dev/stories/{id}/tasks`, `PUT, DELETE …/tasks/{taskId}` | Tasks: `{ text, done? }` |
| `GET, POST /api/v1/dev/stories/{id}/links`, `DELETE …/links/{linkId}` | Links: `{ verb: blocks \| relates_to \| duplicates, story }`, `story` being an id or a reference |
| `GET, POST /api/v1/dev/stories/{id}/time`, `DELETE …/time/{entryId}` | Time: `{ workTypeId, minutes, workedOn?, notes?, billable? }` |
| `GET /api/v1/dev/stories/{id}/git` | The story's branches, pull requests and commits |
| `GET, POST /api/v1/dev/git-sources`, `PUT, DELETE …/{id}`, `POST …/{id}/secret` | Git sources (`dev:configure`): `{ name, provider: github \| gitlab }`. Creating one, or `…/secret`, returns its `secret` |
| `POST /hooks/dev/{token}` | Where the Git host delivers (no session: the secret is the credential) |
| `GET /api/v1/dev/work-types` | The work types time on stories can have |
| `/api/v1/entities/dev_story/{id}/attachments` | Files, as for other records |
| `GET /api/v1/dev/people` | The people stories can be owned or requested by |

See the [API reference](https://docs.usehuxley.io/api/reference/) for every field.
