import { describe, expect, it } from 'vitest';
import { newInProject, wantsNew } from '#lib/lists/projects.ts';
import { countsLine, kindInfo } from './kinds.ts';

describe('engine project kinds', () => {
	it('says how many of each kind, leaving out none', () => {
		const none = { workflows: 0, forms: 0, scripts: 0, snippets: 0, datasets: 0 };
		expect(countsLine(none)).toBe('No items yet');
		expect(countsLine({ ...none, workflows: 2, forms: 1, datasets: 3 })).toBe(
			'2 workflows · 1 form · 3 datasets'
		);
	});

	it('knows each kind by name', () => {
		expect(kindInfo('script')?.write).toBe('script:manage');
		expect(kindInfo('project')).toBeUndefined();
	});

	it('opens a list’s New dialog for a project', () => {
		const href = newInProject('/workflows', 'p1');
		expect(href).toBe('/workflows?new=1&project=p1');
		expect(wantsNew(new URL(href, 'http://x'))).toBe(true);
		expect(wantsNew(new URL('/workflows?project=p1', 'http://x'))).toBe(false);
	});
});
