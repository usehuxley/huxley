# ADR-115: Knowledge templates are keyed starting points, shipped in packs and followed by AI drafts

- **Status:** Accepted (implementer's design)
- **Date:** 2026-12-01

## Context

Writers kept starting knowledge articles from nothing, and similar articles came out shaped differently. MSPs want house formats (how-to, known issue, runbook, client overview) that they can share between instances, and the articles AI drafts from resolved tickets should follow the same format.

## Decision

- **A template is a starting point, not a link.** It holds a title to finish, the text's headings and prompts, and a category, visibility and tags. Using one fills in the New article form. The article doesn't remember its template, so changing or deleting a template changes no articles. Keeping that link would mean deciding what a template change does to hundreds of written articles; nothing needs it yet.
- **Organization-scoped, like categories.** A template belongs to an organization and is for articles there and below. Publishers (`kb:publish`) keep them, and writers (`kb:write`) read them.
- **Keys.** Each template has a key, unique at its organization. It's made from the name unless given, and it can't change. Packs and workflows name templates by key, and a workflow uses the nearest one at or above its organization, as subworkflows and snippets do.
- **Packs** carry `kb-templates/<key>.yaml` without a category, since categories are particular to an instance. An upgrade updates the pack's own templates and keeps the category chosen here. A template records the pack and its own version when installed, so the upgrade review can say it was changed here since.
- **AI drafts:** `core.kb.template` reads a template by key and returns `found: false` rather than failing, so a workflow can carry on without one. `core.kb.draft` takes a `template` key and applies its category, visibility and tags, plus its title when the AI gave none. The built-in auto-documentation workflow (1.1.0) uses both when the organization variable `kb_draft_template` is set. A variable, rather than a setting, because that's how built-in workflows are already configured per organization.
- **Starter templates** (how-to, troubleshooting, runbook, client overview) ship in the binary and are added on request at an organization, skipping names and keys already there. They aren't seeded automatically, because migrations don't know which organization should own them.

## Consequences

- Templates fit the existing pack, review and export flows. Their review notes say that local changes are replaced, not versioned, because templates keep no version history.
- An article drafted to a template is still reviewed like any other.
- Linking articles to their template, for "update every article from this template", is possible later. It would need a revision of each article.
