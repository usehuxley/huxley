# Development

The **development** module tracks software work the way tools like Shortcut do: **stories** (features, bugs and chores) on a board of workflow states, grouped into **epics** and planned in **iterations** (ADR-131). It's in the Desk space under **Development**. It needs the clients module (`crm`).

Work can be **internal** (your own organization) or **for a client**. A client's story is billable by default, so time logged on it can be billed like ticket time.

## Stories

Search (**⌘K**) finds stories by title or reference.

**Development → Stories** lists stories in board order, with filters for type, state, epic, iteration, your own (**Mine**) and archived ones. Search finds words in the title, or a number (`42` or `DEV-42`).

A story has:

- a **reference**, `DEV-<n>`: numbers are instance-wide, like tickets'. The same key links Git branches and pull requests to the story;
- a **type** (feature, bug, chore), a **title** and a **description** in Markdown;
- a **state**, an **estimate** in points, an **epic**, an **iteration**, **owners**, a **requester** (you, by default) and a **deadline**;
- **labels**;
- **billable** (client stories only): whether time logged on it is billed to the client.

On a story's page, the **State** picker moves it, and **Branch** shows the branch name to use for it, `dev-<n>/<title>`, with a copy button. **Archive** hides a story without losing it (tick **Archived** on the list to see archived stories). **Delete** removes it for good.

## Working a story

Below a story's description:

- **Tasks:** a checklist (up to 100). Tick them off as you go; the heading shows how many are done.
- **Linked stories:** *blocks*, *relates to* or *duplicates* another story, picked by its reference (`DEV-12`). The other story shows the link from its side (*blocked by*, *duplicated by*). Links to done stories are struck through.
- **Files:** attachments, scanned like other uploads.
- **Comments** in Markdown, with one level of replies. **Mention someone** adds `@Name` to the comment and notifies them (`dev.mentioned`, in the app and by email unless they've turned it off). You can delete your own comments (their replies go with them).

Commenting, tasks, links and files need `dev:write`; anyone with `dev:read` sees them.

## Git linking

Huxley links branches, pull requests (GitLab: merge requests) and commits to the stories they mention. A story is mentioned by `dev-<n>`, in any case, anywhere in a branch name (`dev-42/sign-in`), a pull request's title, description or branch, or a commit message (`Fix the loop [DEV-42]`). A story's page shows them under **Git**, with each pull request's state (open, merged, closed), and suggests a branch name (**Branch**, with a copy button).

**Set it up** in **Development Settings → Git Sources** (`dev:configure`): add a source for each GitHub organization or repository, or GitLab group or project. Each has its own **webhook URL** (`https://<your Huxley>/hooks/dev/<token>`) and a **secret**, shown once when it's made (**New Secret** makes another and retires the old one). Then add the webhook at the Git host:

- **GitHub:** Settings → Webhooks → Add webhook. Payload URL: the URL; content type `application/json`; secret: the secret. Events: pushes, branch or tag creation, and pull requests.
- **GitLab:** Settings → Webhooks. URL: the URL; secret token: the secret. Triggers: push events and merge request events.

Huxley checks every delivery: GitHub's `X-Hub-Signature-256` (an HMAC-SHA256 of the body with the secret) or GitLab's `X-Gitlab-Token`, compared in constant time. Deliveries that don't match are refused (`401`) and noted on the source, so a mistyped secret shows in the settings. Deliveries are rate-limited per source; events Huxley doesn't use (e.g. GitHub's `ping`) are acknowledged and ignored.

With **Merging moves the story to done** on (the default), a merged pull request that mentions a story moves it to the first done state, unless it's done already. Each new link raises `story.git_linked` for workflows.

## Time and billing

**Time** on a story logs your work on it: how long (`45m`, `1h30m`), the kind of work (the service desk's work types offered on tickets), the day and notes. Time on stories counts on timesheets like ticket time. You can delete your own entries.

Time on a **billable** story (a client's, unless it's marked not billable) is billable unless its work type says otherwise. A billing run for the client bills it like ticket time: the client's agreements decide the rate and what's covered, and each story gets its own invoice line, `DEV-<n> <title>`, in hours. Time on internal stories is never billed. Changing a story's **billable** setting affects time logged afterwards, not time already logged.

A story with time logged can't be deleted (archive it instead).

## The board

**Development → Board** shows a column per workflow state, with each column's story count and points. It shows the **current iteration** (the one whose dates include today) unless you pick another or **All iterations**, and can be narrowed to an epic, an organization, or your own stories.

Drag a story to another column to move it to that state, or up and down to reorder it (people with `dev:write`). The order is shared: everyone sees the same board.

## Epics and iterations

**Development → Epics** lists epics with their progress; an epic's page shows its description and its stories. **Development → Iterations** lists iterations as current, upcoming or finished, with their progress; an iteration's name opens the board for it.


An **epic** belongs to an organization, like its stories (a story can only be in an epic of its own organization). It has a state (to do, in progress, done), an owner and a deadline, and shows how many of its stories and points are done.

An **iteration** is a period of work (a sprint), with start and end dates. Iterations are instance-wide.

## Setup

**Development → Development Settings** (needs `dev:configure`) sets up:

- **Workflow states:** the board's columns, in order. Each is *not started*, *started* or *done*. A story that enters a done state is finished (`completedAt`); one that leaves it isn't any more. There must always be at least one not-started and one done state, and a state can only be deleted when no story is in it. New instances start with Backlog, Ready, In Progress, In Review and Done.
- **Labels**, each with a colour. Deleting a label takes it off every story.

## Who can do what

| Permission | Allows | Who has it |
|---|---|---|
| `dev:read` | See stories and epics where it's held, and the states, labels and iterations | Technicians, Read-only |
| `dev:write` | Create, change, move, archive and delete stories and epics where it's held. Held anywhere: plan iterations | Technicians |
| `dev:configure` | Workflow states and labels (instance-wide) | Owners and admins |

## Workflows

Stories raise events that an `event` trigger can start workflows on, as tickets do:

| Event | When |
|---|---|
| `story.created` | a story is created |
| `story.updated` | a story is changed or moved |
| `story.state_changed` | a story moves to another state; `change.from` has the old state |
| `story.git_linked` | a branch, pull request or commit is first linked; the payload has `kind`, `repository`, `ref` and `url` |
| `story.commented` | someone comments; the payload has `commentId`, `body` and `mentions` |

The payload has `reference`, `title`, `storyType`, `stateId`, `state`, `category`, `epicId`, `iterationId`, `ownerIds`, `estimate`, `billable`, `actorId` and `change`.

## The API

| | |
|---|---|
| `GET /api/v1/dev/stories` | stories, in board order. Filters: `orgId`, `stateId`, `epicId`, `iterationId`, `ownerId` (or `me`), `labelId`, `storyType`, `search`, `archived`, `limit` |
| `POST /api/v1/dev/stories` | `{ orgId, story: { title, storyType?, description?, stateId?, epicId?, iterationId?, ownerIds?, labelIds?, requesterUserId?, estimate?, deadline?, billable? } }` |
| `GET /api/v1/dev/stories/{id}` | one story, with `descriptionHtml` |
| `PUT /api/v1/dev/stories/{id}` | replaces its fields; send `version` (`409` if it changed). `archived` archives or restores it |
| `POST /api/v1/dev/stories/{id}/move` | `{ stateId, afterId?, beforeId? }`: to a state, between two of its stories |
| `DELETE /api/v1/dev/stories/{id}` | deletes it |
| `GET, POST /api/v1/dev/epics`, `GET, PUT, DELETE /api/v1/dev/epics/{id}` | epics, with `stories`, `storiesDone`, `points` and `pointsDone` |
| `GET, POST /api/v1/dev/iterations`, `PUT, DELETE /api/v1/dev/iterations/{id}` | iterations |
| `GET, POST /api/v1/dev/states`, `PUT, DELETE /api/v1/dev/states/{id}`, `POST /api/v1/dev/states/order` | workflow states |
| `GET, POST /api/v1/dev/labels`, `PUT, DELETE /api/v1/dev/labels/{id}` | labels |
| `GET, POST /api/v1/dev/stories/{id}/comments`, `DELETE …/comments/{commentId}` | comments: `{ body, parentId?, mentions? }` |
| `GET, POST /api/v1/dev/stories/{id}/tasks`, `PUT, DELETE …/tasks/{taskId}` | tasks: `{ text, done? }` |
| `GET, POST /api/v1/dev/stories/{id}/links`, `DELETE …/links/{linkId}` | links: `{ verb: blocks \| relates_to \| duplicates, story }`, `story` being an id or a reference |
| `GET, POST /api/v1/dev/stories/{id}/time`, `DELETE …/time/{entryId}` | time: `{ workTypeId, minutes, workedOn?, notes?, billable? }` |
| `GET /api/v1/dev/stories/{id}/git` | the story's branches, pull requests and commits |
| `GET, POST /api/v1/dev/git-sources`, `PUT, DELETE …/{id}`, `POST …/{id}/secret` | Git sources (`dev:configure`): `{ name, provider: github \| gitlab, moveOnMerge? }`. Creating one or `…/secret` returns its `secret` |
| `POST /hooks/dev/{token}` | where the Git host delivers (no session: the secret is the credential) |
| `GET /api/v1/dev/work-types` | the work types time on stories can have |
| `/api/v1/entities/dev_story/{id}/attachments` | files, as for other records |
| `GET /api/v1/dev/people` | the people stories can be owned or requested by |

Changes are audited (`dev.story.created`, `dev.story.updated`, `dev.story.moved`, `dev.story.deleted`, and the same for epics, iterations, states and labels).
