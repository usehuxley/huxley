import { describe, expect, it } from 'vitest';
import { ago, change, duration, parseRange, percent, runTime } from './format.ts';

describe('run formatting', () => {
	it('reads durations in the largest sensible unit', () => {
		expect(duration(null)).toBe('—');
		expect(duration(840)).toBe('840 ms');
		expect(duration(5200)).toBe('5.2 s');
		expect(duration(42_000)).toBe('42 s');
		expect(duration(192_000)).toBe('3m 12s');
		expect(duration(2 * 3_600_000 + 5 * 60_000)).toBe('2h 5m');
		expect(duration(3 * 86_400_000)).toBe('3d 0h');
	});

	it('shows rates and changes', () => {
		expect(percent(null)).toBe('—');
		expect(percent(1)).toBe('100%');
		expect(percent(0.9234)).toBe('92.3%');
		expect(change(10, 0)).toBeNull();
		expect(change(12, 10)).toEqual({ text: '+20%', up: true });
		expect(change(5, 10)).toEqual({ text: '-50%', up: false });
	});

	it('says how long ago and which day', () => {
		const now = new Date(2026, 11, 8, 17, 30);
		expect(ago(new Date(2026, 11, 8, 17, 11), now)).toBe('19m ago');
		expect(ago(new Date(2026, 11, 8, 14, 30), now)).toBe('3h ago');
		expect(ago(new Date(2026, 11, 5, 17, 30), now)).toBe('3d ago');
		expect(runTime(new Date(2026, 11, 8, 9, 5).toISOString(), now)).toMatch(/^Today /);
		expect(runTime(new Date(2026, 11, 7, 9, 5).toISOString(), now)).toMatch(/^Yesterday /);
	});

	it('defaults to a week', () => {
		expect(parseRange('24h')).toBe('24h');
		expect(parseRange('1y')).toBe('7d');
		expect(parseRange(null)).toBe('7d');
	});
});
