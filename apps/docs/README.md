# Huxley docs site

The documentation at **docs.usehuxley.io**, built with [VitePress](https://vitepress.dev) from the pages in the repository's [`docs/`](../../docs) folder. There's one copy of each page: it's readable on GitHub and published here. Internal documents (the design doc, the plan, ADRs) aren't published; links to them, and to files outside `docs/`, point to GitHub.

```sh
pnpm --filter @usehuxley/docs dev      # http://localhost:5173
pnpm --filter @usehuxley/docs build    # → apps/docs/.vitepress/dist
```

How the build works:

- **Pages:** the build copies the public pages into `src/` (`scripts/sync-pages.mjs`; not committed). Add a new page to the `sidebar` in `.vitepress/config.mts`.
- **Schema:** the build also publishes the HWF JSON Schema at `/schemas/hwf/v1.json` (`scripts/copy-schemas.mjs`). [`docs/public/_headers`](../../docs/public/_headers) serves it with an open CORS header, so editors can fetch it.
- **API reference:** the build publishes the API's OpenAPI document at `/api/v1/openapi.json` (from `packages/api-client/openapi.json`, which CI keeps current) and renders it at `/api/reference/` with [Scalar](https://github.com/scalar/scalar)'s standalone bundle, copied from `node_modules` so the site loads nothing from a CDN (`scripts/copy-openapi.mjs`, page in `api-reference/`). Its settings turn off Scalar's telemetry, AI agent, MCP, request proxy, hosted fonts and its "Try it" client (the API refuses cross-origin calls); `_headers` gives the page a strict CSP. The page and `docs/api.md` say the API is pre-release.
- **Expressions:** `{{ … }}` is shown as written in page text and inline code, never read as Vue.
- **Sidebar:** grouped by who reads each page (everyone, service desk, business, automation, AI, administrators, server operators, reference). Put a new page in the group of the people who'll use it.

## Screenshots and videos

Pages mark where a screenshot or a short video would help with two components from the site's theme (`.vitepress/theme`), usable in any page without an import:

```md
<Screenshot alt="Ticket page with the Escalate button in the top bar" />
<Video title="Escalating a ticket" summary="30–60s: open a ticket, click Escalate, give a reason, see the tier change" />
```

Put each on its own line with a blank line before and after. Without a `src`, they show a dashed **Screenshot needed** / **Video needed** box on the site with the description, so the gaps are easy to see. (GitHub doesn't show them.)

**Find them:**

```sh
grep -rn "<Screenshot\|<Video" docs/
```

**Fill one in:**

1. Capture what `alt` (or the video's `summary`) describes. Use a demo organization, never a real client's data.
2. Save it under [`docs/public/`](../../docs/public), which the build copies to the site's root: images in `docs/public/img/<page>/`, videos in `docs/public/video/<page>/` (for example `docs/public/img/servicedesk/escalate.png`). Prefer PNG or WebP for screenshots and MP4 for videos, and keep files small.
3. Add `src` with the path from the site's root, and an optional `caption`:

```md
<Screenshot src="/img/servicedesk/escalate.png" alt="Ticket page with the Escalate button in the top bar" caption="Escalate sends the ticket to the next tier." />
<Video src="/video/servicedesk/escalate.mp4" title="Escalating a ticket" />
```

Keep the `alt` text: it's what screen readers read.

## Deploying (Cloudflare Pages)

[`.github/workflows/docs.yml`](../../.github/workflows/docs.yml) builds the site on pull requests, and builds and deploys it on every push to `main`. It uses Cloudflare's Direct Upload: CI builds the site with the repository's own toolchain, then wrangler uploads `dist`. That avoids depending on the Pages build image supporting this repo's pnpm version.

One-time setup:

1. **In Cloudflare:**
   - Create a Pages project with **Direct Upload**, named `huxley-docs` (or any name; see step 3).
   - Under **Custom domains**, add `docs.usehuxley.io`.
2. **Create an API token** with the **Account → Cloudflare Pages → Edit** permission.
3. **In GitHub** (repository settings):
   - **Secrets:** `CLOUDFLARE_API_TOKEN` (the token) and `CLOUDFLARE_ACCOUNT_ID`.
   - **Variable (optional):** `CLOUDFLARE_PAGES_PROJECT`, if the project isn't called `huxley-docs`.
4. **Deploy:** run the **Docs** workflow (or push to `main`).

Until the secrets exist, the workflow only builds.

**The schema's `$id` is `https://usehuxley.io/schemas/hwf/v1.json`.** If usehuxley.io is a different site, make that URL serve the docs copy. Either:

- add a Cloudflare **redirect rule** from `usehuxley.io/schemas/*` to `https://docs.usehuxley.io/schemas/${1}`, or
- publish `schemas/` with the main site too.
