import type { components } from '@usehuxley/api-client';

/**
 * Organization themes (docs/theming.md): the tokens a theme may set, their
 * built-in values (packages/ui/src/styles/theme.css), presets, and the
 * colour maths for the editor's preview and contrast checks. The API is the
 * one that validates a theme and writes its CSS; this only helps edit one.
 */

export type ThemeToken = components['schemas']['ThemeToken'];
export type ThemeFont = components['schemas']['ThemeFont'];
export type ThemeRadius = components['schemas']['ThemeRadius'];
export type Mode = 'light' | 'dark';
export type Theme = {
	light?: Partial<Record<ThemeToken, string>>;
	dark?: Partial<Record<ThemeToken, string>>;
	font?: ThemeFont;
	radius?: ThemeRadius;
};
/** Where a theme is shown: the portal's built-in accent is indigo. */
export type ThemeTarget = 'staff' | 'portal';

type Group = 'surfaces' | 'text' | 'borders' | 'accent' | 'status' | 'rail' | 'code';
type TokenInfo = { label: string; group: Group; light: string; dark: string };

/** Every token, in the API's order, with Huxley's own values. */
export const TOKENS = {
	bg: { label: 'Background', group: 'surfaces', light: '#eef1f4', dark: '#0e1114' },
	surface: { label: 'Surface', group: 'surfaces', light: '#ffffff', dark: '#161a1f' },
	'surface-raised': {
		label: 'Raised Surface',
		group: 'surfaces',
		light: '#ffffff',
		dark: '#1c2127'
	},
	'surface-sunken': {
		label: 'Sunken Surface',
		group: 'surfaces',
		light: '#e6eaee',
		dark: '#111418'
	},
	overlay: {
		label: 'Dialog Backdrop',
		group: 'surfaces',
		light: 'rgb(10 14 18 / 0.4)',
		dark: 'rgb(0 0 0 / 0.6)'
	},
	fg: { label: 'Text', group: 'text', light: '#13171c', dark: '#e9edf1' },
	'fg-muted': { label: 'Muted Text', group: 'text', light: '#47505a', dark: '#aab3bd' },
	'fg-subtle': { label: 'Subtle Text', group: 'text', light: '#66707b', dark: '#8a949f' },
	border: { label: 'Border', group: 'borders', light: '#d8dee4', dark: '#2a3139' },
	'border-strong': { label: 'Strong Border', group: 'borders', light: '#b8c0c9', dark: '#3b444e' },
	ring: { label: 'Focus Ring', group: 'borders', light: '#1683f5', dark: '#4ba6ff' },
	accent: { label: 'Accent', group: 'accent', light: '#0f6fd8', dark: '#4ba6ff' },
	'accent-hover': { label: 'Accent Hover', group: 'accent', light: '#0a5fbf', dark: '#7cbcff' },
	'accent-fg': { label: 'Text on Accent', group: 'accent', light: '#ffffff', dark: '#04182c' },
	'accent-soft': { label: 'Accent Tint', group: 'accent', light: '#e2effe', dark: '#13253a' },
	eye: { label: 'Robot Eye', group: 'accent', light: '#1683f5', dark: '#4ba6ff' },
	danger: { label: 'Danger', group: 'status', light: '#c22d22', dark: '#ff7a6e' },
	'danger-fg': { label: 'Text on Danger', group: 'status', light: '#ffffff', dark: '#2a0805' },
	'danger-soft': { label: 'Danger Tint', group: 'status', light: '#fdebe9', dark: '#3a1a17' },
	warning: { label: 'Warning', group: 'status', light: '#9a6200', dark: '#f2a73b' },
	'warning-soft': { label: 'Warning Tint', group: 'status', light: '#fcf2dc', dark: '#33270f' },
	caution: { label: 'Caution', group: 'status', light: '#b8400a', dark: '#fb923c' },
	success: { label: 'Success', group: 'status', light: '#16703f', dark: '#47c181' },
	'success-soft': { label: 'Success Tint', group: 'status', light: '#e3f4ea', dark: '#12301f' },
	info: { label: 'Info', group: 'status', light: '#0a5fbf', dark: '#7cbcff' },
	'info-soft': { label: 'Info Tint', group: 'status', light: '#e2effe', dark: '#13253a' },
	rail: { label: 'Rail', group: 'rail', light: '#14181d', dark: '#090b0d' },
	'rail-raised': { label: 'Rail Highlight', group: 'rail', light: '#1f252c', dark: '#1a1f25' },
	'rail-fg': { label: 'Rail Text', group: 'rail', light: '#a9b2bc', dark: '#97a1ab' },
	'rail-fg-active': {
		label: 'Rail Active Text',
		group: 'rail',
		light: '#ffffff',
		dark: '#ffffff'
	},
	'code-keyword': { label: 'Keywords', group: 'code', light: '#7c3aed', dark: '#c4b5fd' },
	'code-string': { label: 'Strings', group: 'code', light: '#15803d', dark: '#86efac' },
	'code-number': { label: 'Numbers', group: 'code', light: '#b45309', dark: '#fcd34d' },
	'code-comment': { label: 'Comments', group: 'code', light: '#6b7280', dark: '#9ca3af' },
	'code-variable': { label: 'Variables', group: 'code', light: '#1d4ed8', dark: '#93c5fd' },
	'code-function': { label: 'Functions', group: 'code', light: '#0f766e', dark: '#5eead4' },
	'code-type': { label: 'Types', group: 'code', light: '#be185d', dark: '#f9a8d4' },
	'code-meta': { label: 'Meta', group: 'code', light: '#a16207', dark: '#fde68a' }
} as const satisfies Record<ThemeToken, TokenInfo>;

export const TOKEN_NAMES = Object.keys(TOKENS) as ThemeToken[];

export const GROUPS: { key: Group; label: string; hint?: string }[] = [
	{ key: 'surfaces', label: 'Surfaces' },
	{ key: 'text', label: 'Text' },
	{ key: 'borders', label: 'Borders' },
	{
		key: 'accent',
		label: 'Accent',
		hint: 'Leave hover, tint and text on accent unset to work them out from the accent.'
	},
	{ key: 'status', label: 'Status' },
	{ key: 'rail', label: 'Navigation Rail' },
	{ key: 'code', label: 'Code' }
];

const SYSTEM_STACK =
	"ui-sans-serif, system-ui, -apple-system, 'Segoe UI', Roboto, 'Helvetica Neue', Arial, sans-serif";

/** The bundled fonts (theme.css loads them; nothing remote). */
export const FONTS: { value: ThemeFont; label: string; stack: string }[] = [
	{
		value: 'hanken-grotesk',
		label: 'Hanken Grotesk (Huxley)',
		stack: `'Hanken Grotesk Variable', ${SYSTEM_STACK}`
	},
	{ value: 'inter', label: 'Inter', stack: `'Inter Variable', ${SYSTEM_STACK}` },
	{
		value: 'ibm-plex-sans',
		label: 'IBM Plex Sans',
		stack: `'IBM Plex Sans Variable', ${SYSTEM_STACK}`
	},
	{
		value: 'atkinson-hyperlegible-next',
		label: 'Atkinson Hyperlegible Next',
		stack: `'Atkinson Hyperlegible Next Variable', ${SYSTEM_STACK}`
	},
	{ value: 'system', label: 'System Font', stack: SYSTEM_STACK }
];

export const RADII: { value: ThemeRadius; label: string; control: string; card: string }[] = [
	{ value: 'none', label: 'Square', control: '0', card: '0' },
	{ value: 'small', label: 'Small', control: '0.25rem', card: '0.375rem' },
	{ value: 'medium', label: 'Medium (Huxley)', control: '0.375rem', card: '0.5rem' },
	{ value: 'large', label: 'Large', control: '0.5rem', card: '0.75rem' },
	{ value: 'extra-large', label: 'Extra Large', control: '0.75rem', card: '1rem' }
];

/** The portal's accent when no theme sets one (the old accent colour default). */
export const PORTAL_ACCENT = '#4f46e5';

/** Starting points for a theme. */
export const PRESETS: { key: string; label: string; theme: Theme }[] = [
	{ key: 'huxley', label: 'Huxley', theme: {} },
	{
		key: 'ocean',
		label: 'Ocean',
		theme: {
			light: { accent: '#0b7285', ring: '#1098ad', eye: '#1098ad', rail: '#0b2530' },
			dark: { accent: '#3bc9db', ring: '#3bc9db', eye: '#3bc9db', rail: '#071a21' }
		}
	},
	{
		key: 'forest',
		label: 'Forest',
		theme: {
			light: { accent: '#2b8a3e', ring: '#37b24d', eye: '#37b24d', rail: '#14261a' },
			dark: { accent: '#69db7c', ring: '#69db7c', eye: '#69db7c', rail: '#0b170f' }
		}
	},
	{
		key: 'grape',
		label: 'Grape',
		theme: {
			light: { accent: '#7048e8', ring: '#845ef7', eye: '#845ef7', rail: '#1f1538' },
			dark: { accent: '#b197fc', ring: '#b197fc', eye: '#b197fc', rail: '#130d24' },
			radius: 'large'
		}
	},
	{
		key: 'graphite',
		label: 'Graphite',
		theme: {
			light: { accent: '#343a40', 'accent-hover': '#212529', ring: '#495057', eye: '#868e96' },
			dark: { accent: '#dee2e6', 'accent-hover': '#f8f9fa', ring: '#adb5bd', eye: '#adb5bd' },
			radius: 'small'
		}
	},
	{
		key: 'high-contrast',
		label: 'High Contrast',
		theme: {
			light: {
				fg: '#000000',
				'fg-muted': '#1f2328',
				'fg-subtle': '#3d444d',
				border: '#59636e',
				'border-strong': '#24292f',
				accent: '#0349b4'
			},
			dark: {
				fg: '#ffffff',
				'fg-muted': '#e6edf3',
				'fg-subtle': '#c9d1d9',
				border: '#9ea7b3',
				'border-strong': '#e6edf3',
				accent: '#71b7ff',
				bg: '#010409',
				surface: '#0d1117'
			},
			font: 'atkinson-hyperlegible-next'
		}
	}
];

// --- Colours -------------------------------------------------------------

export type Rgba = [number, number, number, number];

const NUMBER = /^(\d{1,6}(\.\d{1,6})?|\.\d{1,6})(%|deg)?$/;

type Arg = { value: number; unit: '' | '%' | 'deg' };

function args(inner: string): { channels: Arg[]; alpha: Arg | null } | null {
	let parts: string[];
	if (inner.includes(',')) {
		if (inner.includes('/')) return null;
		parts = inner.split(',').map((p) => p.trim());
	} else {
		const [channels, alpha, extra] = inner.split('/');
		if (extra !== undefined) return null;
		parts = channels.trim().split(/\s+/);
		if (parts.length !== 3) return null;
		if (alpha !== undefined) {
			if (!alpha.trim() || /\s/.test(alpha.trim())) return null;
			parts.push(alpha.trim());
		}
	}
	if (parts.length < 3 || parts.length > 4) return null;
	const parsed: Arg[] = [];
	for (const part of parts) {
		const m = NUMBER.exec(part);
		if (!m) return null;
		parsed.push({ value: Number(m[1]), unit: (m[3] ?? '') as Arg['unit'] });
	}
	return { channels: parsed.slice(0, 3), alpha: parsed[3] ?? null };
}

function alphaOf(arg: Arg | null): number | null {
	if (!arg) return 1;
	if (arg.unit === '' && arg.value <= 1) return arg.value;
	if (arg.unit === '%' && arg.value <= 100) return arg.value / 100;
	return null;
}

function hueOf(arg: Arg): number | null {
	return arg.unit !== '%' && arg.value <= 360 ? arg.value : null;
}

const gamma = (c: number) => {
	const x = Math.min(1, Math.max(0, c));
	return x <= 0.0031308 ? 12.92 * x : 1.055 * x ** (1 / 2.4) - 0.055;
};

/**
 * A colour the API accepts, as sRGB (0 to 1) with alpha, or `null`. The
 * same rules as the server's `parse_color`: hex, or rgb()/hsl()/oklch() with
 * plain numbers in range.
 */
export function parseColor(raw: string): Rgba | null {
	const value = raw.trim().toLowerCase();
	if (value.length > 64) return null;
	const hex = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/.exec(value);
	if (hex) {
		const digits = hex[1].length <= 4 ? [...hex[1]].map((c) => c + c).join('') : hex[1];
		const byte = (i: number) => parseInt(digits.slice(i, i + 2), 16) / 255;
		return [byte(0), byte(2), byte(4), digits.length === 8 ? byte(6) : 1];
	}
	const fn = /^(rgba?|hsla?|oklch)\(([^()]*)\)$/.exec(value);
	if (!fn) return null;
	const parsed = args(fn[2]);
	if (!parsed) return null;
	const a = alphaOf(parsed.alpha);
	if (a === null) return null;
	const [x, y, z] = parsed.channels;
	if (fn[1].startsWith('rgb')) {
		const rgb: number[] = [];
		for (const c of [x, y, z]) {
			if (c.unit === '' && c.value <= 255) rgb.push(c.value / 255);
			else if (c.unit === '%' && c.value <= 100) rgb.push(c.value / 100);
			else return null;
		}
		return [rgb[0], rgb[1], rgb[2], a];
	}
	if (fn[1].startsWith('hsl')) {
		const h = hueOf(x);
		if (h === null || y.unit === 'deg' || z.unit === 'deg' || y.value > 100 || z.value > 100)
			return null;
		const [s, l] = [y.value / 100, z.value / 100];
		const k = (n: number) => (n + h / 30) % 12;
		const c = s * Math.min(l, 1 - l);
		const f = (n: number) => l - c * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1));
		return [f(0), f(8), f(4), a];
	}
	// oklch
	let l: number;
	if (x.unit === '' && x.value <= 1) l = x.value;
	else if (x.unit === '%' && x.value <= 100) l = x.value / 100;
	else return null;
	let c: number;
	if (y.unit === '' && y.value <= 0.5) c = y.value;
	else if (y.unit === '%' && y.value <= 100) c = (y.value / 100) * 0.4;
	else return null;
	const h = hueOf(z);
	if (h === null) return null;
	const rad = (h * Math.PI) / 180;
	const [okA, okB] = [c * Math.cos(rad), c * Math.sin(rad)];
	const l_ = (l + 0.3963377774 * okA + 0.2158037573 * okB) ** 3;
	const m_ = (l - 0.1055613458 * okA - 0.0638541728 * okB) ** 3;
	const s_ = (l - 0.0894841775 * okA - 1.291485548 * okB) ** 3;
	return [
		gamma(4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_),
		gamma(-1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_),
		gamma(-0.0041960863 * l_ - 0.7034186147 * m_ + 1.707614701 * s_),
		a
	];
}

/** WCAG relative luminance. */
export function luminance([r, g, b]: Rgba): number {
	const lin = (c: number) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
	return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** `top` laid over `bottom` (for translucent colours). */
function over(top: Rgba, bottom: Rgba): Rgba {
	const a = top[3];
	return [0, 1, 2].map((i) => top[i] * a + bottom[i] * (1 - a)).concat(1) as Rgba;
}

/** The WCAG contrast ratio of text over a background. */
export function contrast(fg: Rgba, bg: Rgba): number {
	const solidBg = bg[3] < 1 ? over(bg, [1, 1, 1, 1]) : bg;
	const solidFg = fg[3] < 1 ? over(fg, solidBg) : fg;
	const [a, b] = [luminance(solidFg), luminance(solidBg)];
	return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

/** `#rrggbb` for a colour picker. */
export function toHex([r, g, b]: Rgba): string {
	return `#${[r, g, b]
		.map((c) =>
			Math.round(Math.min(1, Math.max(0, c)) * 255)
				.toString(16)
				.padStart(2, '0')
		)
		.join('')}`;
}

// --- Effective values ----------------------------------------------------

/**
 * A token's value in a mode, as the theme's CSS would make it: set, worked
 * out from the accent (as the API does), the portal's indigo, or built in.
 */
export function effective(
	theme: Theme,
	mode: Mode,
	token: ThemeToken,
	target: ThemeTarget
): string {
	const set = theme[mode] ?? {};
	if (set[token]) return set[token];
	const accent = set.accent ?? (target === 'portal' ? PORTAL_ACCENT : undefined);
	if (accent && parseColor(accent)) {
		if (token === 'accent') return accent;
		if (token === 'accent-hover') return `color-mix(in srgb, ${accent} 85%, black)`;
		if (token === 'accent-soft') return `color-mix(in srgb, ${accent} 14%, transparent)`;
		if (token === 'accent-fg') return luminance(parseColor(accent)!) > 0.45 ? '#111827' : '#ffffff';
	}
	return TOKENS[token][mode];
}

/** Inline custom properties that show a theme in one mode (the preview). */
export function previewStyle(theme: Theme, mode: Mode, target: ThemeTarget): string {
	const vars = TOKEN_NAMES.map((t) => `--hx-${t}: ${effective(theme, mode, t, target)}`);
	const font = FONTS.find((f) => f.value === theme.font);
	if (font) vars.push(`--hx-font-sans: ${font.stack}`);
	const radius = RADII.find((r) => r.value === theme.radius);
	if (radius) {
		vars.push(`--hx-radius-control: ${radius.control}`, `--hx-radius-card: ${radius.card}`);
	}
	vars.push(`color-scheme: ${mode}`);
	return vars.join('; ');
}

// --- Contrast ------------------------------------------------------------

/** Text and background pairs the app relies on, with the WCAG AA minimum. */
export const PAIRS: { fg: ThemeToken; bg: ThemeToken; label: string; min: number }[] = [
	{ fg: 'fg', bg: 'bg', label: 'Text on Background', min: 4.5 },
	{ fg: 'fg', bg: 'surface', label: 'Text on Surface', min: 4.5 },
	{ fg: 'fg-muted', bg: 'surface', label: 'Muted Text on Surface', min: 4.5 },
	{ fg: 'fg-subtle', bg: 'surface', label: 'Subtle Text on Surface', min: 4.5 },
	{ fg: 'fg-muted', bg: 'surface-sunken', label: 'Muted Text on Sunken Surface', min: 4.5 },
	{ fg: 'accent', bg: 'surface', label: 'Links on Surface', min: 4.5 },
	{ fg: 'accent-fg', bg: 'accent', label: 'Text on Accent', min: 4.5 },
	{ fg: 'danger-fg', bg: 'danger', label: 'Text on Danger', min: 4.5 },
	{ fg: 'danger', bg: 'surface', label: 'Danger on Surface', min: 4.5 },
	{ fg: 'warning', bg: 'surface', label: 'Warning on Surface', min: 4.5 },
	{ fg: 'success', bg: 'surface', label: 'Success on Surface', min: 4.5 },
	{ fg: 'info', bg: 'surface', label: 'Info on Surface', min: 4.5 },
	{ fg: 'rail-fg', bg: 'rail', label: 'Rail Text on Rail', min: 4.5 },
	{ fg: 'rail-fg-active', bg: 'rail-raised', label: 'Active Rail Text', min: 4.5 }
];

export type ContrastWarning = { label: string; ratio: number; min: number };

/** Pairs below WCAG AA in a mode. Values that can't be measured are skipped. */
export function contrastWarnings(theme: Theme, mode: Mode, target: ThemeTarget): ContrastWarning[] {
	const warnings: ContrastWarning[] = [];
	for (const pair of PAIRS) {
		const fg = parseColor(effective(theme, mode, pair.fg, target));
		const bg = parseColor(effective(theme, mode, pair.bg, target));
		if (!fg || !bg) continue;
		const ratio = contrast(fg, bg);
		if (ratio < pair.min) warnings.push({ label: pair.label, ratio, min: pair.min });
	}
	return warnings;
}

// --- Documents -----------------------------------------------------------

/**
 * Reads a theme document (stored, or imported from a file) loosely: the
 * shape is checked here, every value by the API when it's saved.
 */
export function readTheme(text: string | null | undefined): Theme | null {
	if (!text) return {};
	let doc: unknown;
	try {
		doc = JSON.parse(text);
	} catch {
		return null;
	}
	if (!doc || typeof doc !== 'object' || Array.isArray(doc)) return null;
	const theme: Theme = {};
	for (const [key, value] of Object.entries(doc as Record<string, unknown>)) {
		if (key === 'light' || key === 'dark') {
			if (!value || typeof value !== 'object' || Array.isArray(value)) return null;
			const colours: Partial<Record<ThemeToken, string>> = {};
			for (const [token, colour] of Object.entries(value as Record<string, unknown>)) {
				if (!(token in TOKENS) || typeof colour !== 'string') return null;
				colours[token as ThemeToken] = colour;
			}
			theme[key] = colours;
		} else if (key === 'font') {
			if (!FONTS.some((f) => f.value === value)) return null;
			theme.font = value as ThemeFont;
		} else if (key === 'radius') {
			if (!RADII.some((r) => r.value === value)) return null;
			theme.radius = value as ThemeRadius;
		} else {
			return null;
		}
	}
	return theme;
}

/** The theme as JSON, without empty parts. */
export function themeJson(theme: Theme, space?: number): string {
	const out: Theme = {};
	for (const mode of ['light', 'dark'] as const) {
		const colours = Object.fromEntries(
			Object.entries(theme[mode] ?? {}).filter(([, v]) => typeof v === 'string' && v.trim())
		);
		if (Object.keys(colours).length) out[mode] = colours;
	}
	if (theme.font) out.font = theme.font;
	if (theme.radius) out.radius = theme.radius;
	return JSON.stringify(out, null, space);
}
