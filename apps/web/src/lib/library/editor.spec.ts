import { describe, expect, it } from 'vitest';
import { crumbsOf } from './editor.svelte.ts';

describe('crumbsOf', () => {
	it('walks up to the top, and stops on a loop', () => {
		const folders = [
			{ id: 'a', name: 'A', parentId: null },
			{ id: 'b', name: 'B', parentId: 'a' },
			{ id: 'x', name: 'X', parentId: 'y' },
			{ id: 'y', name: 'Y', parentId: 'x' }
		];
		expect(crumbsOf(folders, 'b').map((f) => f.name)).toEqual(['A', 'B']);
		expect(crumbsOf(folders, null)).toEqual([]);
		expect(crumbsOf(folders, 'x').map((f) => f.name)).toEqual(['Y', 'X']);
	});
});
