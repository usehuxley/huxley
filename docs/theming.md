# Themes and branding

This page shows you how to put your own name, logo and colours on Huxley: on the app your staff use, and on the portal your clients use. Most of it is done in the app, with no technical knowledge needed.

**Who this is for:** Huxley administrators. The last section, [Custom CSS](#custom-css), is for the people running the Huxley server.

**Before you start:**

- You need **Change organization settings** (`org:settings:manage`) on the organization you're branding. For the staff app, that's your top organization.
- Have your logo ready as a PNG, JPEG, WebP or SVG file of up to 200 KB, and a square favicon (the small icon in the browser tab) as a PNG, SVG or ICO file of up to 32 KB.

## What you can change

| What | Who sees it | Where |
|---|---|---|
| **Platform name**, **Staff sign-in logo**, **Favicon** | Your staff | **Platform branding**, on the top organization only |
| **Staff theme**: colours, font and corners | Your staff, on every page and the sign-in page | **Platform branding**, on the top organization only |
| **Brand name**, **Logo**, **Support email**, **Portal domain** | Your clients, in the portal and its emails | **Branding**, on any organization |
| **Portal theme** | Your clients, in the portal | **Branding**, on any organization |

All of them are in an organization's settings: **Settings → Organizations**, click the organization's name, then the **Organization Settings** card.

Without any branding, the staff app looks like Huxley, with the Huxley robot as its sign-in logo and tab icon, and the portal looks like Huxley with an indigo accent.

## Brand the staff app

The **Platform branding** settings change what your own team sees. Clients never see them.

1. Go to **Settings → Organizations** and click your top organization (your MSP).
2. In the **Organization Settings** card, find the **Platform branding** group.
3. Set any of these, clicking **Save** beside each one:
   - **Platform name**: replaces "Huxley" in browser tab titles and on the staff sign-in page. For example, "Acme Service Hub".
   - **Staff sign-in logo**: choose an image file. It's shown on the staff sign-in pages instead of the Huxley robot.
   - **Favicon**: choose a square image file. It becomes the browser tab icon instead of the Huxley robot.
   - **Staff theme**: click **Edit Theme** (see [Edit a theme](#edit-a-theme)).
4. Sign out, or open the sign-in page in a private window, to see the result.

To go back to Huxley's own name, logo or icon, click **Inherit** beside the setting.

The Platform branding group only appears on the top organization, because it applies to everyone who signs in to the staff app.

<Screenshot alt="The top organization's Organization settings card, Platform branding group: the Platform name field with 'Acme Service Hub' typed in, the Staff sign-in logo and Favicon with an uploaded image preview and file chooser, and the Staff theme row with its colour swatches and Edit Theme button" />

<Screenshot alt="The staff sign-in page after branding: a custom logo in place of the Huxley robot, 'Acme Service Hub' in the browser tab title with a custom favicon, and the accent colour from the staff theme on the Sign In button" />

## Brand the client portal

The **Branding** settings change what your clients see in the [client portal](portal.md) and in the emails it sends: **Brand name**, **Logo**, **Support email**, **Portal theme** and **Portal domain**.

1. Go to **Settings → Organizations** and click your top organization, to set the branding every client gets.
2. In the **Organization Settings** card, set the fields in the **Branding** group, clicking **Save** beside each one. For the **Portal theme**, click **Edit Theme**.
3. To stop clients changing a setting, tick **Lock** before you click **Save**.

To give one client its own branding, open that client's organization and set the same fields there. Its values replace yours for that client and the organizations below it. See [Branding and domains](portal.md#branding-and-domains) for what each field does and how portal domains work.

## Themes

A **theme** sets the colours Huxley is drawn with: backgrounds, text, borders, the accent colour used for buttons and links, status colours, the navigation rail and code, separately for light and dark mode. It can also choose a font and how rounded the corners are.

There are two:

- The **Staff theme** (Platform branding, top organization only) themes the staff app for everyone who signs in, including its sign-in page.
- The **Portal theme** (Branding, any organization) themes the client portal for that organization and those below it.

**Which portal theme a client sees:** their own company's, if it has one; otherwise the nearest one above it (usually your MSP's); otherwise Huxley's. Before signing in, it's the theme of the organization whose portal domain the portal is opened at. A theme replaces the one above it whole: colours it leaves empty use Huxley's own, not your MSP's. Lock your MSP's portal theme to stop clients changing it.

### Edit a theme

1. Open the organization's settings, as above, and click **Edit Theme** beside **Staff theme** or **Portal theme**.
2. To start from something ready-made, pick one from **Start From a Preset**.
3. Choose **Light** or **Dark** to pick which mode's colours you're editing. A mode you don't change keeps Huxley's colours.
4. Change the colours you want. Pick one with the colour picker, or type a value such as `#0b7285`. Leave a colour empty to keep Huxley's.
   - Under **Accent**, setting just the accent is usually enough: its hover, tint and text colours are worked out from it.
5. Choose a **Font** and **Corners** if you like.
6. Check **Preview**, which shows the theme on a sample of the interface, and the contrast check below it.
7. Click **Save Theme**.

<Screenshot alt="The theme editor open under Staff theme: the Light/Dark switch, Start From a Preset, Reset to Default, Export JSON and Import JSON buttons, colour pickers grouped under Surfaces, Text, Borders and Accent, the Font and Corners pickers, the Preview sample and the contrast message" />

<Video title="Branding Huxley for your MSP" summary="1–2 minutes: open the top organization's settings, set the Platform name, upload a sign-in logo and favicon, edit the staff theme from a preset and change the accent, save, then show the branded sign-in page and app" />

Good to know:

- **The contrast check** warns when text and its background are too close in colour to read easily (below the [WCAG AA](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html) level of 4.5:1). It warns but doesn't stop you saving.
- **Reset to Default** clears the editor back to Huxley's own colours. **Inherit** (beside the setting) removes this organization's own theme so it uses the one above it again.
- **Export JSON** and **Import JSON** copy a theme to another organization or another Huxley installation. Themes aren't carried by packs or git sync, so this is how you move them.
- An accent's hover colour is 15% darker, its tint is the accent at 14% over the surface, and text on it is white or near-black, whichever reads better.

## Technical details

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

**For server operators.** For changes a theme can't make, whoever runs the Huxley server can give each web app one extra stylesheet. It's set only in the server's configuration: nobody can change it from the app or the API. There's deliberately no way to type CSS into the app, because a stylesheet anyone with settings access could edit could fake parts of the page or leak what's on it.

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
