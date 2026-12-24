import { describe, expect, it } from 'vitest';
import { safeOrigin, withMapTiles } from './map-tiles.ts';

describe('map tiles in the Content Security Policy', () => {
	const policy = "default-src 'self'; img-src 'self' data: blob:; connect-src 'self'";

	it('adds the tile origin to img-src only', () => {
		expect(withMapTiles(policy, 'https://tile.openstreetmap.org')).toBe(
			"default-src 'self'; img-src 'self' data: blob: https://tile.openstreetmap.org; connect-src 'self'"
		);
		expect(withMapTiles(policy, null)).toBe(policy);
	});

	it('takes only plain origins', () => {
		expect(safeOrigin('https://*.tile.example.com')).toBe('https://*.tile.example.com');
		expect(safeOrigin('http://tiles.lan:8080')).toBe('http://tiles.lan:8080');
		expect(safeOrigin("https://x.com; script-src 'unsafe-inline'")).toBeNull();
		expect(safeOrigin('https://x.com/path')).toBeNull();
		expect(safeOrigin('*')).toBeNull();
	});
});
