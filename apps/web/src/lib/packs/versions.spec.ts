import { describe, expect, it } from 'vitest';
import { compareVersions, newest } from './versions.ts';

describe('compareVersions', () => {
	it('orders numerically, a pre-release before its release', () => {
		expect(compareVersions('1.10.0', '1.9.3')).toBeGreaterThan(0);
		expect(compareVersions('1.2.0', '1.2.0')).toBe(0);
		expect(compareVersions('2.0.0-beta', '2.0.0')).toBeLessThan(0);
		expect(compareVersions('1.0.0', '1.0.1')).toBeLessThan(0);
	});

	it('finds the newest', () => {
		expect(newest(['1.2.0', undefined, '1.10.0', '1.9.0'])).toBe('1.10.0');
		expect(newest([])).toBeUndefined();
	});
});
