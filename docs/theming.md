# Themes and custom CSS

Huxley can wear your colours without a fork. There are two ways:

- **Themes** (recommended): colours, a font and corner rounding, set in the app. They're checked by the server and stay safe to change in any release.
- **A custom CSS file**: set by whoever runs the server, for anything a theme can't do. It's unsupported: see [Custom CSS](#custom-css).

There's deliberately no way to type CSS into the app. A stylesheet anyone with settings access could edit could fake parts of the page or leak what's on it.

## Themes

A theme changes the design tokens the whole interface is drawn with: the colours of surfaces, text, borders, the accent, statuses, the navigation rail and code, separately for light and dark mode. It can also pick one of the bundled fonts and a corner radius.

**Where to set them:** **Settings → Organizations → (organization) → Settings**.

| Setting | Where | What it themes |
|---|---|---|
| **Staff theme** (Platform branding) | The top organization only | The staff app, for everyone who signs in, including its sign-in page |
| **Portal theme** (Branding) | Any organization | The client portal for that organization and those below it |

**Which portal theme shows:** the contact's company's own, else the nearest one above it (usually your MSP's, which is the default for every client), else the built-in one. Before signing in, it's the theme of the organization whose portal domain the portal is opened at. A theme replaces the one above it whole: tokens it leaves unset use Huxley's own values, not the MSP's. Lock the MSP's portal theme to stop clients changing it.

Without any theme, the staff app looks exactly like Huxley, and the portal looks like Huxley with an indigo accent (`#4f46e5`).

You need **Change organization settings** (`org:settings:manage`) on the organization to change either.

### The editor

**Edit Theme** opens the editor:

- **Light** and **Dark** switch which mode's colours you're editing. A mode you don't change keeps Huxley's colours.
- Colours are grouped by role. Pick one, or type any value the server accepts (below). Leave a colour empty to keep the built-in one.
- Under **Accent**, set the accent alone and its hover, tint and text colours are worked out from it: hover is 15% darker, the tint is the accent at 14% over the surface, and text on it is white or near-black, whichever reads better.
- **Preview** shows the theme on a sample of the interface.
- The contrast check warns when text and its background fall below [WCAG AA](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html) (4.5:1). It warns but doesn't stop you saving.
- **Start From a Preset** loads one of a few ready-made themes to adjust.
- **Reset to Default** clears the editor back to Huxley's own; **Save Theme** saves it. **Inherit** removes the organization's own theme so it uses the one above it again.
- **Export JSON** and **Import JSON** move a theme between organizations or installations.

### The theme document

A theme is a JSON document, the same one Export JSON downloads and the settings API stores (`PUT /api/v1/orgs/{id}/settings/platform.theme` or `.../branding.portal_theme`, with the document as the `value` string):

```json
{
  "light": { "accent": "#0b7285", "rail": "#0b2530" },
  "dark": { "accent": "#3bc9db" },
  "font": "inter",
  "radius": "large"
}
```

Every part is optional. The server rejects the whole theme, with a message saying why, if anything in it is off:

- The only top-level keys are `light`, `dark`, `font` and `radius`.
- `light` and `dark` may only hold the tokens below.
- Each colour must be one of `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, or `rgb()`/`rgba()`, `hsl()`/`hsla()` or `oklch()` with plain numbers in range (`%` and `deg` allowed where CSS allows them). Names, `var()`, `url()`, `calc()`, comments, `;`, `}` and anything else are refused.
- `font` is one of `hanken-grotesk` (Huxley's), `inter`, `ibm-plex-sans`, `atkinson-hyperlegible-next` or `system`. All are bundled with Huxley; nothing loads from elsewhere.
- `radius` is one of `none`, `small`, `medium` (Huxley's), `large` or `extra-large`.
- The document is at most 16 KB.

Colours are stored in a normal form (`#ABC` becomes `#abc`, `rgb(1, 2, 3)` becomes `rgb(1 2 3)`), and the CSS is written by the server from the parsed values, never from the text you sent. The staff app serves it from its own address as `/theme.css`; the portal puts it in the page under the page's style nonce. The Content Security Policy doesn't change.

Themes are settings, not engine items, so packs and git sync don't carry them: use Export JSON and Import JSON.

### Tokens

These names are a supported interface: they won't be renamed or removed without a migration of saved themes. Each is the CSS variable `--hx-<name>` in `packages/ui/src/styles/theme.css`, where Huxley's own light and dark values are.

| Group | Tokens |
|---|---|
| Surfaces | `bg` (page background), `surface` (cards, inputs), `surface-raised` (menus, dialogs), `surface-sunken` (wells, hovers), `overlay` (dialog backdrop) |
| Text | `fg`, `fg-muted`, `fg-subtle` |
| Borders | `border`, `border-strong`, `ring` (focus outline) |
| Accent | `accent`, `accent-hover`, `accent-fg` (text on the accent), `accent-soft` (tinted backgrounds), `eye` (the robot's eye) |
| Status | `danger`, `danger-fg`, `danger-soft`, `warning`, `warning-soft`, `caution`, `success`, `success-soft`, `info`, `info-soft` |
| Navigation rail | `rail`, `rail-raised`, `rail-fg`, `rail-fg-active` |
| Code | `code-keyword`, `code-string`, `code-number`, `code-comment`, `code-variable`, `code-function`, `code-type`, `code-meta` |

Shadows and the categorical icon hues aren't themeable.

## Custom CSS

For changes a theme can't make, the server's operator can give each web app one extra stylesheet. It's set only in the server's configuration: nobody can change it from the app or the API.

::: warning Unsupported
Class names and page structure change between releases without notice, so a custom stylesheet can break on any upgrade. Prefer theme tokens; use this for small touches, and check it after upgrading.
:::

| Variable | `huxley.toml` | What it does |
|---|---|---|
| `HUXLEY_UI__STAFF_CUSTOM_CSS` | `[ui] staff_custom_css` | A CSS file the staff app loads after its theme |
| `HUXLEY_UI__PORTAL_CUSTOM_CSS` | `[ui] portal_custom_css` | A CSS file the client portal loads after its theme |

- The file is read by the API server (`huxley serve`) when it starts. Restart it to pick up a change.
- It must be UTF-8 and at most 256 KB. A missing, unreadable or larger file stops the server from starting, so a typo doesn't go unnoticed.
- The apps serve it from their own address at `/custom.css` and link it last in the page, after Huxley's styles and the theme, so its rules win at equal specificity.
- The Content Security Policy is unchanged: `@import`, fonts, images and `url()` from other addresses are blocked by the browser. Inline what you need, or use `data:` images.

A small example, `staff.css`:

```css
/* A thin brand stripe across the top of every page. */
body {
	border-top: 4px solid var(--hx-accent);
}
```

Use the `--hx-*` variables in your rules so they follow light and dark mode and the theme.

### Docker Compose

Mount the files into the `huxley` service and point the settings at them, in a `docker-compose.override.yml` next to the stack's `docker-compose.yml`:

```yaml
services:
  huxley:
    volumes:
      - ./branding/staff.css:/etc/huxley/staff.css:ro
      - ./branding/portal.css:/etc/huxley/portal.css:ro
    environment:
      HUXLEY_UI__STAFF_CUSTOM_CSS: /etc/huxley/staff.css
      HUXLEY_UI__PORTAL_CUSTOM_CSS: /etc/huxley/portal.css
```

Then `docker compose up -d huxley` to restart it.

### Helm

Put the stylesheets in the chart's values (`helm upgrade … -f values.yaml`, or `--set-file customCss.staff=staff.css`); the chart stores them in a ConfigMap:

```yaml
customCss:
  staff: |
    body { border-top: 4px solid var(--hx-accent); }
  portal: ""
```

The chart mounts them at `/etc/huxley/custom-css/` in the Huxley pods and sets `HUXLEY_UI__STAFF_CUSTOM_CSS` and `HUXLEY_UI__PORTAL_CUSTOM_CSS` to match. Changing them rolls the pods.
