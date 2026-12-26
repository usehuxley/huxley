# ADR-131: Development: stories, epics and iterations for software teams

- **Status:** Accepted
- **Date:** 2026-12-15

## Context

MSPs that build software (their own tools, or custom work for clients) track it in a separate tool such as Shortcut or Jira. Tickets don't fit: they're for requests and incidents, with SLAs, queues and a contact. The product owner asked for a software development module under Desk, built on what tools like Shortcut do (sc-114), and decided:

- it's called **Development**;
- work can be internal or for a client, and **client work can be billed** like ticket time;
- **Git linking** (branches, pull requests, commits) is in the first version.

## Decision

**A module, `development`**, requiring `crm` (stories for clients belong to client organizations). Its pages are a **Development** group in the Desk space: Stories, Board, Epics and Iterations; its settings are **Settings → Development** (moved from the Desk space in sc-119). Permissions: **`dev:read`** (see stories, epics and iterations), **`dev:write`** (create and change them, comment, log time), **`dev:configure`** (workflow states, labels, Git sources). Technicians get read and write; Read-only gets read.

**Stories** (`dev_stories`) belong to an organization: the provider's own for internal work, a client's for work done for them. A story has a type (feature, bug, chore), a title, a Markdown description (rendered on the server like knowledge articles), a workflow state, owners, a requester, an estimate in points, labels, an epic, an iteration, a deadline, a checklist of tasks, custom fields and attachments (through the entity registry), and a board position. Numbers come from one global sequence (like tickets) and show as **`DEV-<n>`**. That's also the key Git linking looks for.

**Workflow states** are instance-wide and ordered, each with a category: `unstarted`, `started` or `done` (seeded Backlog, Ready, In Progress, In Review, Done). A story's `completed_at` is set when it enters a done state. **Labels** and **iterations** (name, start and end dates) are instance-wide too, like teams: they organize the development team, not a client. **Epics** belong to an organization like stories; each has a state (to do, in progress, done), an owner and a deadline, and shows progress from its stories' points.

**Comments** (`dev_story_comments`) follow the quote and invoice comments: threads, `mentions`, a `dev.mentioned` notification. **Story links** relate two stories: blocks, relates to, duplicates.

**Events**: `story.created`, `story.updated`, `story.state_changed`, `story.commented`, `story.git_linked` and `story.git_link_changed` go through the outbox, so workflows can react with an `event` trigger as they do for tickets.

**Time and billing.** `sd_time_entries` gets a `story_id` beside `ticket_id` (an entry is on at most one). A story has `billable` (default: true for a client's story, false for internal work). Billing picks up billable time on a client's stories in the period the same way as ticket time: the client's agreement decides rate and coverage, and each line names the story (`DEV-123 Title`). Time on internal stories is never billed.

**Git linking.** Admins add **Git sources** (`dev_git_sources`): a GitHub or GitLab repository or organization, each with its own webhook URL, `/hooks/dev/<token>`, and a generated secret. GitHub deliveries are verified with `X-Hub-Signature-256` (HMAC-SHA256 of the body), GitLab ones by comparing `X-Gitlab-Token` in constant time. Huxley reads:

- branches created and pushed, and commits (`push`);
- pull and merge requests opened, edited, closed, merged or reopened (`pull_request`, `Merge Request Hook`).

Any branch name, title, body or commit message that mentions `dev-<n>` (any case, e.g. `dev-42/fix-login`, `[DEV-42]`) links it to that story (`dev_git_links`: kind, repository, name or number, title, URL, state, author). A story shows its branches, pull requests and commits. Each story suggests its branch name, `dev-<n>/<slug of title>`. When a linked pull request is merged, the built-in Development Git pack's workflow moves the story to the first done state (unless it's already done), from the `story.git_link_changed` event (amended by sc-333: it was a per-source **move on merge** setting). Deliveries are rate-limited per source and kept briefly for troubleshooting; unknown events are acknowledged and ignored.

## Consequences

- Stories aren't tickets: no SLAs, queues, contacts or portal (a portal view may come later). Project tasks stay tickets.
- One global set of states, labels and iterations suits one development team per instance; per-team workflows can come later without changing stories.
- The time entry check changes from "ticket and org together" to "at most one of ticket and story, and an org exactly when there is one".
- Not yet: objectives, velocity and burndown reports, a portal view, GitHub App installation (sources are plain webhooks).
