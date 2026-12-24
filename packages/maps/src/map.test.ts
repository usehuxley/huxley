import { describe, expect, it } from 'vitest';
import { safeOrigin, withMapTiles } from './csp.ts';
import { directionsHref } from './map.ts';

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

describe('directions links', () => {
	it('fills in the place', () => {
		expect(
			directionsHref(
				{ directionsUrl: 'https://www.openstreetmap.org/directions?to={lat}%2C{lon}' },
				51.5,
				-0.12
			)
		).toBe('https://www.openstreetmap.org/directions?to=51.500000%2C-0.120000');
	});

	it('shows none without a template, or for anything but http(s)', () => {
		expect(directionsHref({ directionsUrl: null }, 1, 2)).toBeNull();
		expect(directionsHref({ directionsUrl: '' }, 1, 2)).toBeNull();
		expect(directionsHref({ directionsUrl: 'javascript:alert({lat},{lon})' }, 1, 2)).toBeNull();
	});
});
