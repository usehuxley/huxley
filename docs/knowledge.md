# Knowledge base

The knowledge base holds your how-tos, fixes and client documentation. Articles are reviewed before they're published, so readers see only checked content, and the ones you mark for clients appear as help articles in the [client portal](portal.md).

**Who this is for:** technicians who read and write articles, reviewers who publish them, and service managers who keep categories and templates.

**Before you start**

- The **Knowledge base** module (`knowledge`) must be on (**Settings → Modules**). It's part of the *Service desk* preset.
- To read published articles you need `kb:read`. To write articles and submit them for review you need `kb:write`. Technicians have both.
- To approve, publish, archive and restore articles, and keep categories and templates, you need `kb:publish`. Owners and administrators have it; give it to your reviewers with a custom role.

## How articles are organized

An article belongs to an organization:

- **Your MSP's** for shared know-how. Everyone who may read the knowledge base at your MSP and below sees it.
- **A client's** for that client's own documentation. Only people who can read the knowledge base at that client see it.

Each article has a **Title**, its text, a **Category**, **Tags**, and **Who can see it**:

| Who can see it | Means |
|---|---|
| **Internal: technicians only** | Your staff only (the default) |
| **Clients: also the organization's portal contacts** | Also shown in the portal's **Help Articles** |

In the portal, a contact sees published Clients articles of their own company and of the organizations above it. An article at your MSP marked Clients is shown to every client below it.

## Find an article

1. Go to **Clients → Knowledge**.
2. Type in **Search titles, tags and text**. The best matches come first, with where each one matched.
3. Narrow by **Category**. If you write articles, you can also filter by **Status**.

**By Meaning** finds articles about the same thing even when they use other words: see [Search by meaning](#search-by-meaning).

<Screenshot alt="Clients → Knowledge: the search box, the Category and Status filters, the Categories, Templates and New Article buttons, and a list of articles with their status badges and matched text" />

## Write an article

1. Go to **Clients → Knowledge** and click **New Article**.
2. Optionally pick a template in **Start from** (see [Templates](#templates)). Choosing one replaces what's in the form; **Blank article** starts again.
3. Choose the **Organization**: your MSP for shared know-how, or a client for its own documentation.
4. Fill in the **Title**, the text, **Category**, **Who can see it** and **Tags** (separated by commas).
5. Click **Save Draft**. It starts as a **Draft**, which only writers see.

The text is written in Markdown: headings, **bold**, `code`, lists, tables, task lists and links. Switch from **Write** to **Preview** to see it as readers will.

## Get an article reviewed and published

Articles move through these stages:

**Draft** → **In review** → **Published**, or back to **Draft** if a reviewer sends it back.

1. On a draft, click **Submit for Review**.
2. A reviewer (someone with `kb:publish`) opens it and either:
   - clicks **Approve and Publish**, or
   - clicks **Reject**, writes **What needs changing**, and clicks **Send Back**. The note shows in the article's **History** for the writer.
3. Once published, readers see it.

A reviewer can also **Publish** a draft directly, without a review.

<Screenshot alt="An article in review: the status line 'In review, submitted by …', the Approve and Publish, Reject and Archive buttons, and the History card listing the article's changes" />

## Change a published article

1. Open the article and click **Edit**.
2. Make your changes and click **Save**.

Your changes become a new draft beside the published version. Readers keep seeing the published version until the draft is published in turn. The article page shows both: **Published** and **Draft (Revision …)**.

Every saved change is kept as a revision: click **Revisions** to see them all.

## Archive or restore an article

- **Archive** hides an article from readers.
- **Restore** brings it back: published again if nothing changed since, otherwise as a draft.

Both need `kb:publish`.

## Articles on tickets

With the service desk on, a ticket has a **Knowledge** card:

- **Linked articles:** what the ticket was solved with, or what to follow. Writers also see drafts linked here.
- **Suggested:** published articles about the same thing as the ticket. When [search by meaning](#search-by-meaning) is set up, the closest in meaning come first with a percentage; then articles whose words match the ticket's title and description. Click **Link** to keep one with the ticket.
- **Find an article to link:** search the knowledge base from the ticket.

Linking needs permission to work the ticket (`ticket:write`). Archived articles can't be linked. An article's page lists its **Linked Tickets**, so you can see where it's used.

<Screenshot alt="A ticket's Knowledge card: two linked articles, a Suggested list with 'About the same thing (84%)' on the first, and the Find an article to link box" />

## Client documentation

A client's articles are its documentation: how its network, backups and line-of-business apps are set up and run.

1. Open the client and go to the **Documentation** tab.
2. Click **New Document**. The article starts at that client.

Client documentation follows the same review and permissions as any article, and only people with access to that client see it. Keep the client's passwords beside it in the [credential vault](vault.md).

## Search by meaning

**Clients → Knowledge → By Meaning** finds published articles about the same thing as your words, even when they use other words: "a user can't sign in after changing their phone" finds *Reset MFA*. Type what you're looking for under **Describe what you're looking for** and click **Search**.

Each search is an AI call: it's logged, counts toward your AI budget, and needs permission to use AI (`ai:use`) as well as `kb:read`. Only published articles you may read are found. An administrator sets it up (see below).

## Templates

A template is a starting point for new articles: a title to finish (such as `How to: `), headings and prompts for the text, and a category, visibility and tags.

- **Use a template:** go to **Clients → Knowledge → Templates** and click **Use** on one, or pick it in **Start from** on **New Article**. The article doesn't remember its template, so changing a template later changes no articles.
- **Save an article as a template:** click **Save as Template** on an article. Take out what's specific to that article before saving.

Writers can use templates; people with `kb:publish` add, change and delete them.

<Video title="Writing and publishing a knowledge article" summary="45–60s: click New Article, start from the Troubleshooting template, choose a client, fill in the text, preview it, submit for review, then (as a reviewer) Approve and Publish" />

## For administrators

### Categories

1. Go to **Clients → Knowledge** and click **Categories** (needs `kb:publish`).
2. Give a category its **Name**, **Organization**, **Description** and **Position** (lower comes first), and click **Save**.

A category at an organization can be used by articles there and below. Deleting one leaves its articles uncategorized.

### Keep templates

1. Go to **Clients → Knowledge → Templates**.
2. Click **New Template**. Give it a **Name**, **When to use it**, an **Organization**, an optional **Key**, the **Title** articles start with, the text under **New articles start with**, and a **Category**, **Who can see it** and **Tags**.
3. Click **Save Template**.

**Add Starter Templates** adds Huxley's own at an organization you choose in **Add them at**: *How-to*, *Troubleshooting*, *Runbook* and *Client overview*. Change them as you like. Adding them again skips any whose name is already there.

Each template has a **Key**, such as `known-issue`, unique at its organization. It's made from the name if you leave it out, and can't change later, because packs and workflows name the template by it. A workflow uses the nearest template with that key: at its organization, otherwise the closest above.

### Set up search by meaning

1. **pgvector** in the database (see [Service desk: search by meaning](servicedesk.md#search-by-meaning)).
2. **An embeddings provider** under **Settings → AI** (see [AI providers](ai.md#embeddings-provider)).
3. Install the **Knowledge search by meaning** pack (`huxley/knowledge-search`) and publish its *Embed articles* workflow. Every 5 minutes it embeds newly published and republished articles, up to 200 a run. Drafts are never embedded.

### AI drafts from resolved tickets

The built-in **AI auto-documentation** pack drafts articles from resolved tickets, tags them `ai-draft`, links them to the ticket and submits them for review. They go through the same review as any article. To have them follow one of your templates, set the organization [variable](workflows.md#variables-and-secrets) `kb_draft_template` to its key. See [Auto-documentation](servicedesk.md#auto-documentation).

## Technical details

### Permissions

| Permission | Allows |
|---|---|
| `kb:read` | Reading published articles at the organization and below |
| `kb:write` | Writing articles (from templates too), seeing drafts and revisions, and submitting them for review |
| `kb:publish` | Approving, rejecting, publishing, archiving and restoring articles; changing who can see a published article; keeping categories and templates |

Technicians have `kb:read` and `kb:write`; the Read-only role has `kb:read`; owners and administrators have everything.

### Markdown safety

Raw HTML in an article is shown as text rather than run, and links may only go to `http(s)`, `mailto`, `tel` or relative addresses.

### Templates in packs

[Packs](packs.md) carry knowledge templates as `kb-templates/<key>.yaml`:

```yaml
name: Known issue
description: A problem many clients hit, and its fix.
title: "Known issue: "
visibility: internal
tags: [known-issue]
body: |
  ## Symptoms

  ## Fix
```

Installing adds them at the organization. An upgrade updates the pack's own, keeping the category chosen here, and the review says when one was changed here since. **Settings → Packs** exports include them. Templates from a pack show where they came from ("From Widgets 1.3.0").

### In workflows

- **`core.kb.template`** reads a template by key (`template`). Its output is the template's `title`, `body`, `visibility`, `tags` and so on, with `found: false` when there's none.
- **`core.kb.draft`** writes a draft and takes a `template` key too: the draft takes the template's category, visibility and tags (as well as `ai-draft`), and its title when the step's `title` is empty.

### Events

| Event | When |
|---|---|
| `kb.article_created` | An article is written |
| `kb.article_updated` | It's changed, or restored |
| `kb.review_requested` | It's submitted for review |
| `kb.review_rejected` | A review sends it back (`change.comment` says why) |
| `kb.article_published` | It's published (`change.reviewed` says whether it was reviewed) |
| `kb.article_archived` | It's archived |
| `kb.article_linked`, `kb.article_unlinked` | It's linked to or unlinked from a ticket (`ticketId`, `reference`) |

Each carries the article's `title`, `status`, `visibility`, `revision`, `link`, the `actorId`, and `requestedById` (who submitted it for review, while it's in review or was just sent back).

With the built-in **Knowledge base reviews** pack (installed for you when the module is turned on), everyone who can publish articles there (`kb:publish`) is told when one is submitted for review (not its author), and whoever submitted it is told when it's sent back, with the comment. See [Packs](packs.md#built-in-packs).

### API

| Endpoint | |
|---|---|
| `GET /api/v1/kb/articles?q=…&categoryId=…&status=…` | Articles you can see, with `total` |
| `POST /api/v1/kb/articles` | Write one (`orgId`, `title`, `body`, `categoryId`, `visibility`, `tags`) |
| `GET`, `PATCH /api/v1/kb/articles/{id}` | Read one; change it (send the `version` you read) |
| `POST /api/v1/kb/articles/{id}/submit`, `/publish`, `/reject`, `/archive`, `/restore` | Move it through review (`publish` and `reject` take a `comment`) |
| `GET /api/v1/kb/articles/{id}/revisions`, `/revisions/{number}` | Its revisions |
| `GET`, `POST /api/v1/kb/categories`, `PUT`, `DELETE /api/v1/kb/categories/{id}` | Categories |
| `GET`, `POST /api/v1/kb/templates`, `GET`, `PUT`, `DELETE /api/v1/kb/templates/{id}` | Templates |
| `POST /api/v1/kb/templates/starters` | Add the starter templates at `orgId` |
| `POST /api/v1/kb/preview` | Markdown rendered as an article shows it |
| `GET /api/v1/kb/tickets/{ticketId}/articles` | A ticket's linked and suggested articles |
| `POST /api/v1/kb/tickets/{ticketId}/articles`, `DELETE …/articles/{articleId}` | Link or unlink an article |
| `GET /api/v1/kb/articles/{id}/tickets` | The tickets an article is linked to |
| `GET /api/v1/kb/meaning?q=…&orgId=…` | Published articles by meaning |

An article read through the API has `bodyHtml` (rendered and made safe), `published` (what readers see), and `canWrite` and `canPublish` for you. See the [API reference](https://docs.usehuxley.io/api/reference/).
