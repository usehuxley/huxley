# ADR-130: Forms, scripts and snippets as documents like workflows

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

Forms are JSON Schema plus UI hints, stored as JSON. In files they had three shapes (sc-108):

- **Git sync** wrote flat YAML (`name, description, tags, project, schema, ui`), and `huxley sync` read it back.
- **Packs** used flat JSON (`forms/<key>.json`, `scripts/<key>.json`) and flat YAML for snippets.
- **The form editor** showed two JSON boxes.

Workflows are YAML with an envelope: `apiVersion`, `kind`, `metadata`, `spec`. The product owner asked whether forms should be YAML like workflows, and chose option (b):

- keep JSON Schema as the model;
- write YAML wherever people read or write the file;
- give forms, scripts and snippets the workflow's envelope.

## Decision

**One document shape.** Forms, scripts and snippets are YAML documents:

```yaml
apiVersion: usehuxley.io/v1
kind: Form            # Script, Snippet
metadata:
  key: new-starter    # must match the file's name
  name: New starter
  description: …
  tags: [Onboarding]
  project: onboarding # Git sync only
spec:
  schema: { … }       # Form: schema, ui, action_for, portal, portal_category
  ui: { … }           # Script: language, parameters (source stays <key>.ps1/.py/.js)
                      # Snippet: format, content
```

`huxley_hwf::item` builds and reads these documents:

- `document` builds one from the flat fields;
- `flatten` reads one back into the flat fields (`name`, `tags`, …, then the spec's), checking the envelope, unknown keys and that `metadata.key` matches the file's name;
- `to_file` writes one as YAML in the conventional key order (`huxley_hwf::yaml`).

Packs, Git sync, the `huxley sync` CLI and the SDK's `form()` all go through this one module (the SDK in TypeScript), so the code that uses the fields didn't change.

**Where it applies:**

- **Packs:** `forms/<key>.yaml`, `scripts/<key>.yaml` (beside the source) and `snippets/<key>.yaml`. Packs carry no `metadata.project`; the pack is the project.
- **Git sync and `huxley sync`:** the same files, under folders, with `metadata.project`.
- **The form editor's code view:** one YAML document of `schema` and `ui` (the form's `spec`), replacing the two JSON boxes. Pasted JSON still works, since JSON is YAML.
- **Built-in packs and the SDK:** rewritten in the new shape. `huxley-sdk build` writes forms as `<key>.yaml`.

**Unchanged:**

- The database keeps JSON (`jsonb`).
- The API and MCP tools keep taking and returning JSON.
- Schema validation stays JSON Schema.
- Datasets, frameworks and standards stay JSON files.
- Knowledge templates and integrations keep their own shapes.

**No compatibility.** There are no releases yet, so the flat shapes are simply gone (pre-1.0 policy). Published registry packs with `scripts/*.json` or `forms/*.json` are rebuilt.

## Consequences

- Every engine item file reads the same way, and a file names its own kind.
- Spec keys are snake_case, like HWF's (`action_for`, `portal_category`); the API's JSON keeps camelCase.
- Adding another kind to this shape means an `ItemKind` and its spec keys.
