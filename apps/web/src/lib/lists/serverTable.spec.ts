import { describe, expect, it } from 'vitest';
import { tableQuery, toggleSort } from './serverTable.ts';

describe('tableQuery', () => {
	it('reads the address, and ignores nonsense', () => {
		expect(tableQuery(new URLSearchParams('sort=-name&page=3&size=100'))).toEqual({
			sort: '-name',
			page: 3,
			size: 100
		});
		expect(tableQuery(new URLSearchParams('page=-2&size=9999'))).toEqual({
			sort: '',
			page: 1,
			size: 50
		});
	});
});

it('sorts ascending, descending, then not at all', () => {
	expect(toggleSort('name', '')).toBe('name');
	expect(toggleSort('name', 'name')).toBe('-name');
	expect(toggleSort('name', '-name')).toBeUndefined();
	expect(toggleSort('email', '-name')).toBe('email');
});
