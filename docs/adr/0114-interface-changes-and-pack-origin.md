# ADR-114: Versions stay numbered; each workflow version records what changed in its interface, and versions record their pack

- **Status:** Accepted (implementer's design)
- **Date:** 2026-11-30

## Context

Workflows, scripts, snippets and integrations are versioned with a number that goes up on every publish or save. Semantic versions were considered. Semver earns its keep when something resolves version *ranges* (`^1.4`), but nothing in Huxley does: subworkflows, integration calls and `snippet()` use the current version, and runs record the exact version they used. People publishing edits also wouldn't pick major, minor and patch reliably, so the labels would mean little. What semver would tell you, though, is useful: will this change break what uses it? And packs, which are distributed and upgraded, already have semver versions that their items should show.

## Decision

- **Numbers stay** the identity of a version: immutable, ordered, simple.
- **A workflow's interface** is its inputs (the top-level properties of `spec.inputs`: required without a default, types, `enum`) and its outputs (the keys of `spec.outputs` and of every `return` step).
- **On publish**, the new version is compared with the one before, and the result is stored on the version: `changes` (kind, name, message, breaking) and `breaking`. Breaking: a new required input, an input made required, an input removed, a type that doesn't widen (`integer` → `number` widens), fewer allowed values, an output removed. Additions and widenings are listed but don't break.
- **Before publishing**, `GET /api/v1/workflows/{id}/impact` compares the saved draft with the published version and lists published workflows that call it as a subworkflow: active, with a `subworkflow` step naming its key, in its organization or one above or below, visible to the caller. With a breaking change, each caller's steps are checked statically: required inputs it doesn't pass, removed inputs it passes, inputs passed as one expression, removed outputs it reads (`steps.<id>.output.<name>`). The workflow page shows this, and asks for confirmation before publishing a change that breaks a caller. Publishing isn't blocked by the API: the people publishing decide.
- **Pack origin:** `script_versions`, `snippet_versions`, `integration_versions` and `workflow_versions` have a nullable `pack` (`{ key, name, version }`). A pack install stamps the version it saved; an upgrade that changed nothing saves no version and stamps nothing. Workflows arrive as drafts, so `workflows.draft_pack` holds it until publish, and a draft save that changes the document sets `edited`.
- **Pack upgrade reviews** mark items changed here since the pack installed them (`changedHere`): for versioned items, some version came from the pack but the current one didn't; for workflows, the pack's draft was edited. Items installed before this was recorded aren't marked.

## Consequences

- The version history shows breaking versions and what changed, and where each version came from ("From Widgets 1.3.0, edited here").
- Callers are found by key, not by resolution: a caller in an organization below could resolve the key to a nearer workflow, and still be listed. Runs in organizations below a caller's aren't considered either.
- Only top-level input properties are compared; nested schema changes and `additionalProperties` aren't.
- Pinning a call to a version, or to a range, is a separate decision, if it's ever needed; that's where semver would come in.
