# ADR-113: Snippets are versioned library text read with `snippet()`, recorded per run like lookups

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-30

## Context

Workflows repeat the same blocks of text: email HTML, Teams card JSON, Markdown messages, AI prompts, default settings. Pasting them into each workflow means every copy drifts. They need one place to live, with history, folders and permissions like the rest of the engine's library (scripts, forms, datasets), and packs need to be able to ship them.

## Decision

- **A library like scripts.** `snippets` and `snippet_versions` (immutable content, optional notes), keyed per organization (`^[a-z][a-z0-9-]{0,63}$`), RLS by organization scope. A snippet at an organization is shared with the organizations below it: a run uses its own organization's snippet with that key, else the nearest above.
- **Formats:** `text`, `markdown`, `html`, `json`, `yaml`, `xml`, `prompt`. The format picks the editor's highlighting and the check on save (JSON and YAML must parse unless they hold Jinja). JSON snippets come out of `snippet()` as parsed values; the rest as text.
- **`snippet(key, render=false, **names)`** in expressions. Raw by default, so HTML or prompts that mention `{{ }}` literally aren't surprised. `render=true`, or any other keyword argument, renders the text with the calling expression's full context (inputs, steps, vars, secrets, loop variables) plus those arguments. Nested rendering is capped at 8 levels. Secret taint carries through, because the rendered snippet reads the same `secrets` object.
- **Recorded per run, through the lookup mechanism.** Expressions are replayed on every resume, so `snippet()` mustn't read the database while evaluating. A snippet is a `LookupRequest::Snippet` alongside dataset rows: an unknown one stops evaluation, the engine fetches it and stores `{ key, version, format, content }` in `run_lookups`, then walks again. A run keeps the version it first read; failures (unknown key) are forgotten on resume, like failed lookups. Outside runs, `snippet` is a global that says it needs a run, so workflow checks know the name.
- **Folders:** a fifth folder kind, `snippet`, with `snippet:read` / `snippet:manage`, System folders for built-in packs as for the other kinds.
- **Packs:** `snippets/<key>.yaml` (`name`, `description`, `format`, `content`), YAML so authors can write HTML and prompts as block scalars. Install adds snippets, or saves a new version (and updates details) of the pack's own. Export writes the same file. Installing needs `snippet:manage`.

## Consequences

- Changing a snippet changes new runs, never a run in flight, and run history shows which version each run used (`run_lookups`).
- A recorded snippet counts towards the 50 distinct lookups one evaluation round may ask for.
- Snippets aren't templates of whole workflows (those are workflow templates) and don't run code. Rendering happens only inside the expression sandbox, with its fuel and size limits.
