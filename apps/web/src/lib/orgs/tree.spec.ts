import { describe, expect, it } from 'vitest';
import { buildTree, highlight, visibleRows, walk } from './tree.ts';

const org = (id: string, name: string, parentId: string | null = null, status = 'active') => ({
	id,
	name,
	parentId,
	status
});

// root ─┬ beta ── b1
//       ├ alpha ─┬ a2
//       │        └ a1 (archived)
//       └ gamma
const orgs = [
	org('root', 'MSP'),
	org('beta', 'Beta', 'root'),
	org('alpha', 'Alpha', 'root'),
	org('a2', 'Alpha Two', 'alpha'),
	org('a1', 'Alpha One', 'alpha', 'archived'),
	org('b1', 'Beta One', 'beta'),
	org('gamma', 'Gamma', 'root')
];
const names = (rows: { node: { org: { name: string } } }[]) => rows.map((r) => r.node.org.name);
const all = () => true;

describe('buildTree', () => {
	it('sorts siblings by name and counts descendants', () => {
		const roots = buildTree(orgs);
		expect([...walk(roots)].map((n) => `${n.level}:${n.org.name}`)).toEqual([
			'1:MSP',
			'2:Alpha',
			'3:Alpha One',
			'3:Alpha Two',
			'2:Beta',
			'3:Beta One',
			'2:Gamma'
		]);
		expect(roots[0].descendants).toBe(6);
	});

	it('leaves archived orgs out when asked', () => {
		const roots = buildTree(orgs, false);
		expect([...walk(roots)].map((n) => n.org.name)).not.toContain('Alpha One');
		expect(roots[0].descendants).toBe(5);
	});

	it('makes an org whose parent is out of sight a root', () => {
		const roots = buildTree(orgs.filter((o) => o.id !== 'root'));
		expect(roots.map((r) => r.org.name)).toEqual(['Alpha', 'Beta', 'Gamma']);
	});
});

describe('visibleRows', () => {
	const roots = buildTree(orgs);

	it('shows the children of expanded nodes only', () => {
		const rows = visibleRows(roots, (id) => id === 'root');
		expect(names(rows)).toEqual(['MSP', 'Alpha', 'Beta', 'Gamma']);
		expect(rows[1]).toMatchObject({ hasChildren: true, expanded: false, posinset: 1, setsize: 3 });
		expect(rows[3]).toMatchObject({ hasChildren: false, last: true });
	});

	it('draws guide lines past siblings still to come', () => {
		const rows = visibleRows(roots, all);
		const alphaTwo = rows.find((r) => r.node.org.id === 'a2')!;
		// Alpha's line runs on past it, down to Beta and Gamma.
		expect(alphaTwo.guides).toEqual([true]);
		expect(rows.find((r) => r.node.org.id === 'b1')!.guides).toEqual([true]);
		expect(rows.find((r) => r.node.org.id === 'beta')!.guides).toEqual([]);
		expect(alphaTwo.last).toBe(true);
	});

	it('keeps the ancestors of matches, opened, and marks the matches', () => {
		const rows = visibleRows(roots, () => false, 'one');
		expect(names(rows)).toEqual(['MSP', 'Alpha', 'Alpha One', 'Beta', 'Beta One']);
		expect(rows.filter((r) => r.match).map((r) => r.node.org.id)).toEqual(['a1', 'b1']);
		expect(rows[0].expanded).toBe(true);
	});

	it('filters to the matches while searching, whatever is expanded', () => {
		// Alpha and both its children match.
		expect(names(visibleRows(roots, () => false, 'alpha'))).toEqual([
			'MSP',
			'Alpha',
			'Alpha One',
			'Alpha Two'
		]);
		// Beta One matches too, so Beta opens; Gamma, expanded or not, is left out.
		expect(names(visibleRows(roots, all, 'beta'))).toEqual(['MSP', 'Beta', 'Beta One']);
		// A match whose children don't match shows without them.
		const rows = visibleRows(roots, all, 'two');
		expect(names(rows)).toEqual(['MSP', 'Alpha', 'Alpha Two']);
		expect(rows[2]).toMatchObject({ hasChildren: false, match: true, last: true });
	});

	it('shows nothing when nothing matches', () => {
		expect(visibleRows(roots, all, 'zzz')).toEqual([]);
	});
});

describe('highlight', () => {
	it('splits a name into its matching parts', () => {
		expect(highlight('Alpha Two', ['al', 'two'])).toEqual([
			{ text: 'Al', hit: true },
			{ text: 'pha ', hit: false },
			{ text: 'Two', hit: true }
		]);
	});
});
