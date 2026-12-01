import { describe, expect, it } from 'vitest';
import { fromPack } from './origin.ts';

describe('fromPack', () => {
	it('names the pack and its version', () => {
		expect(fromPack({ key: 'contoso/widgets', name: 'Widgets', version: '1.3.0' })).toBe(
			'From Widgets 1.3.0'
		);
	});
	it('says when the draft was edited after install', () => {
		expect(
			fromPack({ key: 'contoso/widgets', name: 'Widgets', version: '1.3.0', edited: true })
		).toBe('From Widgets 1.3.0, edited here');
	});
	it('is empty without a pack', () => {
		expect(fromPack(null)).toBe('');
	});
});
