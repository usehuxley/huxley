import { describe, expect, it } from 'vitest';
import type { components } from '@usehuxley/api-client';
import {
	PLACEHOLDER_PACKS,
	PLACEHOLDER_SYSTEM,
	folderRank,
	isPacks,
	isPlaceholder,
	placeholders
} from './specialFolders.ts';

type Folder = components['schemas']['Folder'];

const folder = (id: string, name: string, extra: Partial<Folder> = {}): Folder => ({
	id,
	name,
	kind: 'workflow',
	orgId: 'o1',
	parentId: null,
	system: false,
	items: 0,
	createdAt: '2026-12-01T00:00:00Z',
	...extra
});

describe('placeholders', () => {
	it('stands in for System and Packs until the API has them', () => {
		const ids = (folders: Folder[]) => placeholders(folders, 'workflow').map((f) => f.id);
		expect(ids([])).toEqual([PLACEHOLDER_SYSTEM, PLACEHOLDER_PACKS]);
		expect(ids([folder('f1', 'Ops')])).toEqual([PLACEHOLDER_SYSTEM, PLACEHOLDER_PACKS]);
		expect(ids([folder('s', 'System', { system: true })])).toEqual([PLACEHOLDER_PACKS]);
		expect(ids([folder('p', 'packs')])).toEqual([PLACEHOLDER_SYSTEM]);
		// A pack's folder inside System, or a Packs folder further down, isn't one.
		expect(ids([folder('x', 'Packs', { parentId: 'f1' })])).toEqual([
			PLACEHOLDER_SYSTEM,
			PLACEHOLDER_PACKS
		]);
	});

	it('makes empty top-level folders of the kind', () => {
		const [system, packs] = placeholders([], 'script');
		expect(system).toMatchObject({ name: 'System', system: true, kind: 'script', parentId: null });
		expect(packs).toMatchObject({ name: 'Packs', system: false, kind: 'script', items: 0 });
		expect(isPlaceholder(system)).toBe(true);
		expect(isPlaceholder(folder('f1', 'Ops'))).toBe(false);
	});
});

describe('folderRank', () => {
	it('puts System, then Packs, before the rest', () => {
		const list = [
			folder('a', 'Alpha'),
			folder('p', 'Packs'),
			folder('s', 'System', { system: true })
		];
		expect(list.toSorted((a, b) => folderRank(a) - folderRank(b)).map((f) => f.id)).toEqual([
			's',
			'p',
			'a'
		]);
		expect(isPacks(folder('p', 'Packs', { system: true }))).toBe(false);
	});
});
