import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import {
	contrast,
	contrastWarnings,
	effective,
	parseColor,
	PRESETS,
	previewStyle,
	readTheme,
	themeJson,
	toHex,
	TOKEN_NAMES,
	TOKENS
} from './theme.ts';

const css = readFileSync(
	new URL('../../../../../packages/ui/src/styles/theme.css', import.meta.url),
	'utf8'
);

function block(start: string, end: string): Record<string, string> {
	const text = css.slice(css.indexOf(start), css.indexOf(end, css.indexOf(start)));
	return Object.fromEntries(
		[...text.matchAll(/--hx-([a-z0-9-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2].trim()])
	);
}

describe('theme tokens', () => {
	it('carry theme.css’s own light and dark values', () => {
		const light = block(':root {', '@media');
		const dark = block(":root[data-theme='dark'] {", '@theme');
		for (const token of TOKEN_NAMES) {
			expect(TOKENS[token].light, token).toBe(light[token]);
			expect(TOKENS[token].dark, token).toBe(dark[token]);
		}
	});

	it('meet WCAG AA in Huxley’s own colours', () => {
		expect(contrastWarnings({}, 'light', 'staff')).toEqual([]);
		expect(contrastWarnings({}, 'dark', 'staff')).toEqual([]);
	});

	it('warn about a pair below AA', () => {
		const warnings = contrastWarnings(
			{ light: { surface: '#ffffff', 'fg-muted': '#dddddd' } },
			'light',
			'staff'
		);
		expect(warnings.map((w) => w.label)).toContain('Muted Text on Surface');
	});
});

describe('colours', () => {
	it('parse the forms the API accepts', () => {
		expect(parseColor('#fff')).toEqual([1, 1, 1, 1]);
		expect(toHex(parseColor('#0B7285')!)).toBe('#0b7285');
		expect(toHex(parseColor('rgb(11, 114, 133)')!)).toBe('#0b7285');
		expect(toHex(parseColor('hsl(240 100% 50%)')!)).toBe('#0000ff');
		expect(toHex(parseColor('oklch(1 0 0)')!)).toBe('#ffffff');
		expect(parseColor('rgb(0 0 0 / 50%)')![3]).toBe(0.5);
		for (const bad of [
			'red',
			'red; } body{display:none}',
			'url(https://x)',
			'var(--x)',
			'/* */ #fff',
			'rgb(256 0 0)',
			'rgb(1e3 0 0)',
			'calc(1px)'
		]) {
			expect(parseColor(bad), bad).toBeNull();
		}
	});

	it('measure contrast like WCAG', () => {
		expect(contrast(parseColor('#000')!, parseColor('#fff')!)).toBeCloseTo(21, 5);
		expect(contrast(parseColor('#777')!, parseColor('#fff')!)).toBeCloseTo(4.48, 2);
	});
});

describe('theme documents', () => {
	it('fill unset accent companions the way the API does', () => {
		const theme = { light: { accent: '#ffe066' } };
		expect(effective(theme, 'light', 'accent-fg', 'staff')).toBe('#111827');
		expect(effective(theme, 'light', 'accent-hover', 'staff')).toBe(
			'color-mix(in srgb, #ffe066 85%, black)'
		);
		expect(effective(theme, 'dark', 'accent', 'staff')).toBe(TOKENS.accent.dark);
		expect(effective({}, 'dark', 'accent', 'portal')).toBe('#4f46e5');
	});

	it('read loosely and write without empty parts', () => {
		expect(readTheme('{"light":{"accent":"#000"},"font":"inter"}')).toEqual({
			light: { accent: '#000' },
			font: 'inter'
		});
		expect(readTheme('{"light":{"shadow":"#000"}}')).toBeNull();
		expect(readTheme('{"css":"x"}')).toBeNull();
		expect(readTheme('nope')).toBeNull();
		expect(readTheme(null)).toEqual({});
		expect(themeJson({ light: {}, dark: { bg: '#000' }, radius: 'small' })).toBe(
			'{"dark":{"bg":"#000"},"radius":"small"}'
		);
	});

	it('presets are themes', () => {
		for (const preset of PRESETS) {
			expect(readTheme(themeJson(preset.theme)), preset.key).toEqual(
				JSON.parse(themeJson(preset.theme))
			);
		}
		expect(previewStyle({ font: 'system' }, 'dark', 'staff')).toContain(
			'--hx-font-sans: ui-sans-serif'
		);
	});
});
